//! Картины поля контроля по дням.
//!
//! В начале каждого блока истории записана полная картина, в остальные дни только изменения. Рядом
//! лежит хеш картины, которая должна получиться, поэтому потерянный или испорченный день не
//! превращается в неверную линию.

use crate::StoreError;
use crate::series::block_start;
use lf_core::date::SimDate;
use lf_core::geo::{TILE_CELLS, Theatre};
use lf_core::history::Hash;
use lf_core::picture::{Frame, Picture};
use rusqlite::{Connection, Transaction, params};

const LEVEL: i32 = 3;
/// Номер блока и его клетки.
const TILE_BYTES: usize = 4 + TILE_CELLS;

pub const TABLE: &str = "
CREATE TABLE frame (
    day INTEGER PRIMARY KEY, full INTEGER NOT NULL, data BLOB NOT NULL, hash BLOB NOT NULL
);
";

/// Картина одного дня, готовая к записи.
pub struct DayFrame {
    day: i32,
    full: bool,
    data: Vec<u8>,
    hash: Hash,
}

impl DayFrame {
    /// Полная картина.
    pub fn whole(date: SimDate, picture: &Picture) -> Result<Self, StoreError> {
        let frame = Picture::blank(picture.theatre()).changes(picture);
        Self::pack(date, true, &frame, picture)
    }

    /// День с изменениями `frame`, после которых получилась `picture`.
    pub fn next(date: SimDate, frame: &Frame, picture: &Picture) -> Result<Self, StoreError> {
        if block_start(date.days()) == date.days() {
            return Self::whole(date, picture);
        }
        Self::pack(date, false, frame, picture)
    }

    fn pack(
        date: SimDate,
        full: bool,
        frame: &Frame,
        picture: &Picture,
    ) -> Result<Self, StoreError> {
        let mut bytes = Vec::with_capacity(frame.tiles.len() * TILE_BYTES);
        for (tile, difference) in &frame.tiles {
            bytes.extend(tile.to_le_bytes());
            bytes.extend(difference);
        }
        Ok(Self {
            day: date.days(),
            full,
            data: zstd::bulk::compress(&bytes, LEVEL)?,
            hash: *blake3::hash(picture.bytes()).as_bytes(),
        })
    }

    pub fn write(&self, tx: &Transaction<'_>) -> Result<(), StoreError> {
        tx.prepare_cached("INSERT INTO frame VALUES (?1, ?2, ?3, ?4)")?
            .execute(params![self.day, self.full, self.data, &self.hash[..]])?;
        Ok(())
    }
}

/// Картина на дату. Дни от последней полной картины применяются по порядку.
pub fn read(db: &Connection, theatre: Theatre, date: SimDate) -> Result<Picture, StoreError> {
    let from = "SELECT MAX(day) FROM frame WHERE full = 1 AND day <= ?1";
    let from: Option<i32> = db
        .prepare_cached(from)?
        .query_row([date.days()], |row| row.get(0))?;
    let from = from.ok_or_else(|| missing(date))?;
    walk(db, theatre, SimDate::from_days(from), date, false)
}

/// Проверяет картину каждого дня мира.
pub fn check(
    db: &Connection,
    theatre: Theatre,
    from: SimDate,
    to: SimDate,
) -> Result<(), StoreError> {
    walk(db, theatre, from, to, true).map(|_| ())
}

fn walk(
    db: &Connection,
    theatre: Theatre,
    from: SimDate,
    to: SimDate,
    check_each: bool,
) -> Result<Picture, StoreError> {
    let mut query = db.prepare_cached(
        "SELECT day, full, data, hash FROM frame WHERE day >= ?1 AND day <= ?2 ORDER BY day",
    )?;
    let mut rows = query.query([from.days(), to.days()])?;
    let mut picture = Picture::blank(theatre);
    for date in (from.days()..=to.days()).map(SimDate::from_days) {
        let row = rows.next()?.ok_or_else(|| missing(date))?;
        if row.get::<_, i32>(0)? != date.days() {
            return Err(missing(date));
        }
        if row.get(1)? {
            picture = Picture::blank(theatre);
        }
        let damaged = || StoreError::Corrupt(format!("карта за {date} не читается"));
        let frame = unpack(&row.get::<_, Vec<u8>>(2)?, theatre).ok_or_else(damaged)?;
        if !picture.apply(&frame) {
            return Err(damaged());
        }
        if (check_each || date == to)
            && row.get::<_, Vec<u8>>(3)? != blake3::hash(picture.bytes()).as_bytes()
        {
            return Err(damaged());
        }
    }
    Ok(picture)
}

fn missing(date: SimDate) -> StoreError {
    StoreError::Corrupt(format!("нет карты за {date}"))
}

fn unpack(data: &[u8], theatre: Theatre) -> Option<Frame> {
    let bytes = zstd::bulk::decompress(data, theatre.tiles() * TILE_BYTES).ok()?;
    let (tiles, rest) = bytes.as_chunks::<TILE_BYTES>();
    let tile = |bytes: &[u8; TILE_BYTES]| {
        let (tile, difference) = bytes.split_first_chunk::<4>()?;
        Some((u32::from_le_bytes(*tile), difference.to_vec()))
    };
    let tiles = tiles.iter().map(tile).collect::<Option<_>>()?;
    rest.is_empty().then_some(Frame { tiles })
}
