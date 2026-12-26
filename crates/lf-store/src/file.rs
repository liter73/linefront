use crate::frames::{self, DayFrame};
use crate::series::{
    BLOCK_DAYS, GROUP, OpenBlock, PackedGroup, block_start, read_day, read_series,
};
use crate::{Migrations, StoreError};
use lf_core::date::SimDate;
use lf_core::geo::Theatre;
use lf_core::history::{DayRecord, Hash, Section, SeriesKey};
use lf_core::id::{EpisodeId, EventId};
use lf_core::journal::{Episode, Event, Subject};
use lf_core::picture::Picture;
use rusqlite::{Connection, OpenFlags, OptionalExtension, Transaction, params};
use serde::de::DeserializeOwned;
use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::path::{Path, PathBuf};

/// «LINF»: отличает сохранение от других баз SQLite.
const APPLICATION_ID: i32 = 0x4C49_4E46;
const LEVEL: i32 = 3;

/// Переходы формата: элемент `i` переводит версию `i + 1` в `i + 2`. Новый файл проходит их все.
/// Третья версия хранит ряды, которые начались посреди счёта: таблицы те же, но прежняя программа
/// приняла бы такой файл за испорченный.
const UPGRADES: [&str; 2] = [frames::TABLE, ""];
const FORMAT: u32 = UPGRADES.len() as u32 + 1;

const SCHEMA: &str = "
CREATE TABLE meta (key TEXT PRIMARY KEY, value) WITHOUT ROWID;
CREATE TABLE scenario (version INTEGER NOT NULL, data BLOB NOT NULL, hash BLOB NOT NULL);
CREATE TABLE snapshot (
    day INTEGER NOT NULL, section TEXT NOT NULL, version INTEGER NOT NULL,
    data BLOB NOT NULL, hash BLOB NOT NULL,
    PRIMARY KEY (day, section)
) WITHOUT ROWID;
CREATE TABLE day_hash (
    day INTEGER NOT NULL, section TEXT NOT NULL, hash BLOB NOT NULL,
    PRIMARY KEY (day, section)
) WITHOUT ROWID;
CREATE TABLE event (
    id INTEGER PRIMARY KEY, day INTEGER NOT NULL, subject BLOB NOT NULL, data BLOB NOT NULL
);
CREATE INDEX event_subject ON event (subject, day);
CREATE TABLE episode (
    id INTEGER PRIMARY KEY, opened INTEGER NOT NULL, closed INTEGER,
    subject BLOB NOT NULL, data BLOB NOT NULL
);
CREATE INDEX episode_subject ON episode (subject, opened);
CREATE TABLE series (key BLOB PRIMARY KEY, id INTEGER NOT NULL) WITHOUT ROWID;
CREATE TABLE series_block (
    grp INTEGER NOT NULL, start INTEGER NOT NULL, first INTEGER NOT NULL,
    days INTEGER NOT NULL, data BLOB NOT NULL,
    PRIMARY KEY (grp, start)
) WITHOUT ROWID;
";

/// Всё, что нужно для создания файла.
pub struct NewSave<'a> {
    pub scenario: &'a Section,
    pub seed: u64,
    pub snapshot: Snapshot<'a>,
    pub series: &'a [SeriesKey],
    pub row: &'a [i64],
    pub hashes: &'a [(String, Hash)],
    /// Картина поля контроля на начало. Нет у мира без карты.
    pub picture: Option<&'a Picture>,
}

/// Контрольное состояние мира.
pub struct Snapshot<'a> {
    pub date: SimDate,
    pub sections: &'a [Section],
    pub open_episodes: Vec<&'a Episode>,
}

pub struct SaveFile {
    db: Connection,
    date: SimDate,
    block: OpenBlock,
    /// Картина последнего принятого дня. Нет у мира без карты.
    picture: Option<Picture>,
    pending: Pending,
}

#[derive(Default)]
struct Pending {
    /// Новые ряды и их номера.
    series: Vec<(SeriesKey, usize)>,
    blocks: Vec<OpenBlock>,
    events: Vec<Event>,
    closed: Vec<Episode>,
    hashes: Vec<(SimDate, Vec<(String, Hash)>)>,
    /// Изменения картины и сама картина, если день начинает новый блок истории.
    frames: Vec<DayFrame>,
}

impl SaveFile {
    /// Создаёт файл. Существующий заменяется только при `replace` и только если это сохранение.
    ///
    /// Файл собирается рядом под временным именем, поэтому неудача не портит старый.
    pub fn create(path: &Path, new: &NewSave<'_>, replace: bool) -> Result<Self, StoreError> {
        if path.exists() {
            if !replace {
                return Err(StoreError::Exists(path.display().to_string()));
            }
            check_identity(&connect(path)?, path)?;
        }
        let draft = draft_path(path);
        let built = Self::build(&draft, new).and_then(|()| Ok(std::fs::rename(&draft, path)?));
        if let Err(error) = built {
            // Черновик создан этой функцией, удаление не затрагивает чужие данные.
            let _ = std::fs::remove_file(&draft);
            return Err(error);
        }
        Self::open(path)
    }

    fn build(path: &Path, new: &NewSave<'_>) -> Result<(), StoreError> {
        std::fs::File::create(path)?;
        let mut db = connect(path)?;
        db.pragma_update(None, "application_id", APPLICATION_ID)?;
        db.pragma_update(None, "user_version", 1)?;
        let date = new.snapshot.date;
        let tx = db.transaction()?;
        tx.execute_batch(SCHEMA)?;
        upgrade(&tx)?;
        for (key, value) in [
            ("start", i64::from(date.days())),
            ("date", i64::from(date.days())),
            // SQLite хранит только знаковые числа, биты seed сохраняются.
            ("seed", new.seed as i64),
            ("series", new.series.len() as i64),
        ] {
            tx.execute("INSERT INTO meta VALUES (?1, ?2)", params![key, value])?;
        }
        tx.execute(
            "INSERT INTO meta VALUES ('program', ?1)",
            [env!("CARGO_PKG_VERSION")],
        )?;
        let scenario = new.scenario;
        tx.execute(
            "INSERT INTO scenario VALUES (?1, ?2, ?3)",
            params![
                scenario.version,
                zstd::bulk::compress(&scenario.bytes, LEVEL)?,
                &blake3::hash(&scenario.bytes).as_bytes()[..],
            ],
        )?;
        let mut block = OpenBlock::new(date.days());
        let first = block.grow(new.series.len());
        block.push(new.row);
        write_series(&tx, new.series.iter().copied().zip(first..))?;
        write_block(&tx, &block)?;
        write_snapshot(&tx, &new.snapshot)?;
        write_hashes(&tx, date, new.hashes)?;
        if let Some(picture) = new.picture {
            let theatre = encode(&picture.theatre());
            tx.execute("INSERT INTO meta VALUES ('theatre', ?1)", [theatre])?;
            DayFrame::whole(date, picture)?.write(&tx)?;
        }
        tx.commit()?;
        db.close().map_err(|(_, error)| error.into())
    }

    pub fn open(path: &Path) -> Result<Self, StoreError> {
        if !path.is_file() {
            return Err(StoreError::NotFound(path.display().to_string()));
        }
        let db = connect(path)?;
        check_identity(&db, path)?;
        let format: u32 = db.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if format == 0 {
            return Err(StoreError::Corrupt("не указана версия формата".to_owned()));
        }
        if format > FORMAT {
            return Err(StoreError::TooNew {
                what: "формат файла".to_owned(),
                found: format,
                supported: FORMAT,
            });
        }
        let date = SimDate::from_days(meta(&db, "date")?);
        let count = usize::try_from(meta::<i64>(&db, "series")?)
            .map_err(|_| StoreError::Corrupt("число рядов отрицательное".to_owned()))?;
        let block = read_open_block(&db, date, count)?;
        let picture = theatre(&db)?.map(|theatre| frames::read(&db, theatre, date));
        Ok(Self {
            block,
            picture: picture.transpose()?,
            db,
            date,
            pending: Pending::default(),
        })
    }

    /// Дата последнего контрольного состояния.
    pub fn date(&self) -> SimDate {
        self.date
    }

    pub fn start(&self) -> Result<SimDate, StoreError> {
        meta(&self.db, "start").map(SimDate::from_days)
    }

    pub fn seed(&self) -> Result<u64, StoreError> {
        meta::<i64>(&self.db, "seed").map(|bits| bits as u64)
    }

    pub fn scenario(&self, migrations: &Migrations) -> Result<Section, StoreError> {
        let (version, data, hash): (u32, Vec<u8>, Vec<u8>) =
            self.db
                .query_row("SELECT version, data, hash FROM scenario", [], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                })?;
        let bytes = unpack_section("scenario", &data, &hash)?;
        migrations.apply(Section {
            name: "scenario".to_owned(),
            version,
            bytes,
        })
    }

    /// Разделы последнего контрольного состояния, приведённые к текущим версиям.
    pub fn sections(&self, migrations: &Migrations) -> Result<Vec<Section>, StoreError> {
        self.raw_sections(self.date)?
            .into_iter()
            .map(|section| migrations.apply(section))
            .collect()
    }

    fn raw_sections(&self, date: SimDate) -> Result<Vec<Section>, StoreError> {
        let mut query = self
            .db
            .prepare("SELECT section, version, data, hash FROM snapshot WHERE day = ?1")?;
        let rows = query.query_map([date.days()], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, u32>(1)?,
                row.get::<_, Vec<u8>>(2)?,
                row.get::<_, Vec<u8>>(3)?,
            ))
        })?;
        rows.map(|row| {
            let (name, version, data, hash) = row?;
            let bytes = unpack_section(&name, &data, &hash)?;
            Ok(Section {
                name,
                version,
                bytes,
            })
        })
        .collect()
    }

    /// Принимает посчитанный день. До `checkpoint` он хранится только в памяти.
    pub fn push_day(&mut self, record: &DayRecord) -> Result<(), StoreError> {
        let day = record.date.days();
        if let Some(picture) = &mut self.picture {
            let frame = record.frame.as_ref().filter(|frame| picture.apply(frame));
            let frame = frame.ok_or(StoreError::WrongMap(record.date))?;
            let frame = DayFrame::next(record.date, frame, picture)?;
            self.pending.frames.push(frame);
        }
        assert_eq!(day, self.block.end + 1, "дни идут подряд");
        if self.block.start != block_start(day) {
            let next = self.block.next();
            let full = std::mem::replace(&mut self.block, next);
            // Блок, который уже лежит в файле целиком, второй раз не пишем.
            if full.end > self.date.days() {
                self.pending.blocks.push(full);
            }
        }
        let first = self.block.grow(record.added.len());
        let added = record.added.iter().copied().zip(first..);
        self.pending.series.extend(added);
        self.block.push(&record.row);
        self.pending.events.extend(record.events.iter().cloned());
        self.pending.closed.extend(record.closed.iter().cloned());
        self.pending
            .hashes
            .push((record.date, record.hashes.clone()));
        Ok(())
    }

    /// Записывает накопленные дни и состояние одной транзакцией.
    pub fn checkpoint(&mut self, snapshot: &Snapshot<'_>) -> Result<(), StoreError> {
        let tx = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let found = SimDate::from_days(meta(&tx, "date")?);
        if found != self.date {
            return Err(StoreError::ChangedOutside {
                found,
                expected: self.date,
            });
        }
        upgrade(&tx)?;
        write_series(&tx, self.pending.series.iter().copied())?;
        for block in self.pending.blocks.iter().chain([&self.block]) {
            write_block(&tx, block)?;
        }
        {
            let mut insert = tx.prepare("INSERT INTO event VALUES (?1, ?2, ?3, ?4)")?;
            for event in &self.pending.events {
                insert.execute(params![
                    event.id.0,
                    event.date.days(),
                    encode(&event.subject),
                    encode(event)
                ])?;
            }
        }
        for episode in &self.pending.closed {
            write_episode(&tx, episode)?;
        }
        for (date, hashes) in &self.pending.hashes {
            write_hashes(&tx, *date, hashes)?;
        }
        for frame in &self.pending.frames {
            frame.write(&tx)?;
        }
        // Состояние посреди блока истории нужно, только пока оно последнее. Иначе размер файла
        // зависел бы от того, по сколько дней его считали.
        let previous = self.date.days();
        let ends_block = block_start(previous + 1) > previous;
        if !ends_block && previous != meta::<i32>(&tx, "start")? {
            tx.execute("DELETE FROM snapshot WHERE day = ?1", [previous])?;
        }
        write_snapshot(&tx, snapshot)?;
        let count = self.block.len() as i64;
        for (key, value) in [("date", snapshot.date.days().into()), ("series", count)] {
            tx.execute(
                "UPDATE meta SET value = ?2 WHERE key = ?1",
                params![key, value],
            )?;
        }
        tx.commit()?;
        self.date = snapshot.date;
        self.pending = Pending::default();
        Ok(())
    }

    /// Значения ряда за дни [from, to]. Пусто, если такого ряда нет.
    pub fn series(
        &self,
        key: SeriesKey,
        from: SimDate,
        to: SimDate,
    ) -> Result<Vec<(SimDate, i64)>, StoreError> {
        let Some(id) = self.series_id(key)? else {
            return Ok(Vec::new());
        };
        let mut query = self.db.prepare_cached(
            "SELECT first, days, data FROM series_block
             WHERE grp = ?1 AND start > ?2 AND start <= ?3 ORDER BY start",
        )?;
        let mut rows = query.query(params![
            (id / GROUP) as i64,
            from.days().saturating_sub(BLOCK_DAYS),
            to.days()
        ])?;
        let mut values = Vec::new();
        while let Some(row) = rows.next()? {
            let (first, days): (i32, i32) = (row.get(0)?, row.get(1)?);
            let data: Vec<u8> = row.get(2)?;
            let block = read_series(&data, days, id % GROUP)?;
            values.extend(
                block
                    .into_iter()
                    .zip(first..)
                    .map(|(value, day)| (SimDate::from_days(day), value))
                    .filter(|(date, _)| (from..=to).contains(date)),
            );
        }
        Ok(values)
    }

    /// Значения нескольких рядов за один день. У ряда, которого нет в файле, нет и значения.
    pub fn values(
        &self,
        keys: impl IntoIterator<Item = SeriesKey>,
        date: SimDate,
    ) -> Result<Vec<Option<i64>>, StoreError> {
        let mut query = self.db.prepare_cached(
            "SELECT first, days, data FROM series_block WHERE grp = ?1 AND start = ?2",
        )?;
        let mut read = |group: usize| -> Result<Vec<i64>, StoreError> {
            let start = block_start(date.days());
            let row = query.query_row(params![group as i64, start], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            });
            let Some((first, days, data)): Option<(i32, i32, Vec<u8>)> = row.optional()? else {
                return Ok(Vec::new());
            };
            let day = date.days() - first;
            if (0..days).contains(&day) {
                read_day(&data, days, day)
            } else {
                Ok(Vec::new())
            }
        };
        let mut groups = BTreeMap::new();
        let mut values = Vec::new();
        for key in keys {
            let Some(id) = self.series_id(key)? else {
                values.push(None);
                continue;
            };
            let group = match groups.entry(id / GROUP) {
                Entry::Occupied(found) => found.into_mut(),
                Entry::Vacant(empty) => empty.insert(read(id / GROUP)?),
            };
            values.push(group.get(id % GROUP).copied());
        }
        Ok(values)
    }

    fn series_id(&self, key: SeriesKey) -> Result<Option<usize>, StoreError> {
        let id: Option<i64> = self
            .db
            .prepare_cached("SELECT id FROM series WHERE key = ?1")?
            .query_row([encode(&key)], |row| row.get(0))
            .optional()?;
        Ok(id.and_then(|id| usize::try_from(id).ok()))
    }

    /// Картина поля контроля на конец дня. Нет у мира без карты и у дня, которого нет в файле.
    pub fn picture(&self, date: SimDate) -> Result<Option<Picture>, StoreError> {
        let Some(picture) = &self.picture else {
            return Ok(None);
        };
        if !(self.start()?..=self.date).contains(&date) {
            return Ok(None);
        }
        frames::read(&self.db, picture.theatre(), date).map(Some)
    }

    pub fn event(&self, id: EventId) -> Result<Option<Event>, StoreError> {
        self.one("SELECT data FROM event WHERE id = ?1", id.0)
    }

    pub fn episode(&self, id: EpisodeId) -> Result<Option<Episode>, StoreError> {
        self.one("SELECT data FROM episode WHERE id = ?1", id.0)
    }

    fn one<T: DeserializeOwned>(&self, sql: &str, id: u32) -> Result<Option<T>, StoreError> {
        let data: Option<Vec<u8>> = self
            .db
            .prepare_cached(sql)?
            .query_row([id], |row| row.get(0))
            .optional()?;
        data.map(|bytes| decode(&bytes)).transpose()
    }

    /// События сущности за дни [from, to].
    pub fn events_of(
        &self,
        subject: Subject,
        from: SimDate,
        to: SimDate,
    ) -> Result<Vec<Event>, StoreError> {
        self.many(
            "SELECT data FROM event WHERE subject = ?1 AND day >= ?2 AND day <= ?3 ORDER BY id",
            params![encode(&subject), from.days(), to.days()],
        )
    }

    /// Все события за дни [from, to].
    pub fn events(&self, from: SimDate, to: SimDate) -> Result<Vec<Event>, StoreError> {
        self.many(
            "SELECT data FROM event WHERE day >= ?1 AND day <= ?2 ORDER BY id",
            params![from.days(), to.days()],
        )
    }

    /// Эпизоды сущности, которые длились хотя бы один день из [from, to].
    pub fn episodes_of(
        &self,
        subject: Subject,
        from: SimDate,
        to: SimDate,
    ) -> Result<Vec<Episode>, StoreError> {
        self.many(
            "SELECT data FROM episode WHERE subject = ?1 AND opened <= ?3
             AND (closed IS NULL OR closed > ?2) ORDER BY id",
            params![encode(&subject), from.days(), to.days()],
        )
    }

    /// Эпизоды, которые ещё не закончились.
    pub fn open_episodes(&self) -> Result<Vec<Episode>, StoreError> {
        self.many(
            "SELECT data FROM episode WHERE closed IS NULL ORDER BY id",
            [],
        )
    }

    fn many<T: DeserializeOwned>(
        &self,
        sql: &str,
        params: impl rusqlite::Params,
    ) -> Result<Vec<T>, StoreError> {
        let mut query = self.db.prepare_cached(sql)?;
        let rows = query.query_map(params, |row| row.get::<_, Vec<u8>>(0))?;
        rows.map(|bytes| decode(&bytes?)).collect()
    }

    /// Хеши разделов за один день.
    pub fn day_hashes(&self, date: SimDate) -> Result<Vec<(String, Hash)>, StoreError> {
        let mut query = self
            .db
            .prepare_cached("SELECT section, hash FROM day_hash WHERE day = ?1")?;
        let rows = query.query_map([date.days()], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Hash>(1)?))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Проверяет базу, каждый снимок и всю историю. Возвращает число проверенных снимков.
    pub fn check(&self) -> Result<usize, StoreError> {
        let verdict: String = self
            .db
            .query_row("PRAGMA integrity_check(1)", [], |row| row.get(0))?;
        if verdict != "ok" {
            return Err(StoreError::Corrupt(verdict));
        }
        let mut query = self
            .db
            .prepare("SELECT DISTINCT day FROM snapshot ORDER BY day")?;
        let days: Vec<i32> = query
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        for day in &days {
            let date = SimDate::from_days(*day);
            let hashes = self.day_hashes(date)?;
            for section in self.raw_sections(date)? {
                // Разделы без хеша дня уже сверены с собственным хешем при чтении.
                let expected = hashes.iter().find(|(name, _)| *name == section.name);
                if expected
                    .is_some_and(|(_, hash)| *hash != *blake3::hash(&section.bytes).as_bytes())
                {
                    return Err(StoreError::Corrupt(format!(
                        "снимок {date}, раздел «{}» не совпадает с хешем дня",
                        section.name
                    )));
                }
            }
        }
        let mut query = self.db.prepare("SELECT days, data FROM series_block")?;
        let mut blocks = query.query([])?;
        while let Some(row) = blocks.next()? {
            read_series(&row.get::<_, Vec<u8>>(1)?, row.get(0)?, 0)?;
        }
        if let Some(picture) = &self.picture {
            frames::check(&self.db, picture.theatre(), self.start()?, self.date)?;
        }
        self.scan::<Event>("SELECT data FROM event")?;
        self.scan::<Episode>("SELECT data FROM episode")?;
        Ok(days.len())
    }

    /// Читает каждую запись и ничего не хранит в памяти.
    fn scan<T: DeserializeOwned>(&self, sql: &str) -> Result<(), StoreError> {
        let mut query = self.db.prepare(sql)?;
        let mut rows = query.query([])?;
        while let Some(row) = rows.next()? {
            decode::<T>(&row.get::<_, Vec<u8>>(0)?)?;
        }
        Ok(())
    }
}

fn connect(path: &Path) -> Result<Connection, StoreError> {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    Ok(Connection::open_with_flags(path, flags)?)
}

fn check_identity(db: &Connection, path: &Path) -> Result<(), StoreError> {
    let id = db.pragma_query_value(None, "application_id", |row| row.get::<_, i32>(0));
    match id {
        Ok(APPLICATION_ID) => Ok(()),
        Err(error) if error.sqlite_error_code() != Some(rusqlite::ErrorCode::NotADatabase) => {
            Err(error.into())
        }
        _ => Err(StoreError::NotASave(path.display().to_string())),
    }
}

fn draft_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(format!(".{}.new", std::process::id()));
    path.with_file_name(name)
}

fn meta<T: rusqlite::types::FromSql>(db: &Connection, key: &str) -> Result<T, StoreError> {
    db.query_row("SELECT value FROM meta WHERE key = ?1", [key], |row| {
        row.get(0)
    })
    .map_err(|error| match error {
        rusqlite::Error::QueryReturnedNoRows => StoreError::Corrupt(format!("нет записи «{key}»")),
        other => other.into(),
    })
}

fn theatre(db: &Connection) -> Result<Option<Theatre>, StoreError> {
    let data: Option<Vec<u8>> = db
        .query_row("SELECT value FROM meta WHERE key = 'theatre'", [], |row| {
            row.get(0)
        })
        .optional()?;
    let theatre: Option<Theatre> = data.map(|bytes| decode(&bytes)).transpose()?;
    if theatre.is_some_and(|theatre| !theatre.fits()) {
        return Err(StoreError::Corrupt("размер карты невозможен".to_owned()));
    }
    Ok(theatre)
}

/// Доводит формат файла до текущего. Старый файл меняется только при первой записи в него, чтобы
/// просмотр оставлял его прежним.
fn upgrade(tx: &Transaction<'_>) -> Result<(), StoreError> {
    let format: u32 = tx.pragma_query_value(None, "user_version", |row| row.get(0))?;
    for step in UPGRADES.iter().skip(format as usize - 1) {
        tx.execute_batch(step)?;
    }
    if format < FORMAT {
        tx.pragma_update(None, "user_version", FORMAT)?;
    }
    Ok(())
}

fn encode<T: serde::Serialize>(value: &T) -> Vec<u8> {
    postcard::to_allocvec(value).expect("запись истории всегда можно закодировать")
}

fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, StoreError> {
    postcard::from_bytes(bytes)
        .map_err(|error| StoreError::Corrupt(format!("запись истории не читается: {error}")))
}

fn unpack_section(name: &str, data: &[u8], hash: &[u8]) -> Result<Vec<u8>, StoreError> {
    zstd::stream::decode_all(data)
        .ok()
        .filter(|bytes| blake3::hash(bytes).as_bytes()[..] == *hash)
        .ok_or_else(|| StoreError::Corrupt(format!("раздел «{name}» не совпадает со своим хешем")))
}

fn write_snapshot(tx: &Transaction<'_>, snapshot: &Snapshot<'_>) -> Result<(), StoreError> {
    let mut insert = tx.prepare("INSERT OR REPLACE INTO snapshot VALUES (?1, ?2, ?3, ?4, ?5)")?;
    for section in snapshot.sections {
        insert.execute(params![
            snapshot.date.days(),
            section.name,
            section.version,
            zstd::bulk::compress(&section.bytes, LEVEL)?,
            &blake3::hash(&section.bytes).as_bytes()[..],
        ])?;
    }
    for episode in &snapshot.open_episodes {
        write_episode(tx, episode)?;
    }
    Ok(())
}

fn write_episode(tx: &Transaction<'_>, episode: &Episode) -> Result<(), StoreError> {
    tx.prepare_cached("INSERT OR REPLACE INTO episode VALUES (?1, ?2, ?3, ?4, ?5)")?
        .execute(params![
            episode.id.0,
            episode.opened.days(),
            episode.closed.map(SimDate::days),
            encode(&episode.subject),
            encode(episode)
        ])?;
    Ok(())
}

fn write_hashes(
    tx: &Transaction<'_>,
    date: SimDate,
    hashes: &[(String, Hash)],
) -> Result<(), StoreError> {
    let mut insert = tx.prepare_cached("INSERT INTO day_hash VALUES (?1, ?2, ?3)")?;
    for (section, hash) in hashes {
        insert.execute(params![date.days(), section, &hash[..]])?;
    }
    Ok(())
}

fn write_series(
    tx: &Transaction<'_>,
    series: impl Iterator<Item = (SeriesKey, usize)>,
) -> Result<(), StoreError> {
    let mut insert = tx.prepare("INSERT INTO series VALUES (?1, ?2)")?;
    for (key, id) in series {
        insert.execute(params![encode(&key), id as i64])?;
    }
    Ok(())
}

fn write_block(tx: &Transaction<'_>, block: &OpenBlock) -> Result<(), StoreError> {
    let mut insert =
        tx.prepare_cached("INSERT OR REPLACE INTO series_block VALUES (?1, ?2, ?3, ?4, ?5)")?;
    for (number, group) in block.packed()?.into_iter().enumerate() {
        let PackedGroup { first, days, data } = group;
        insert.execute(params![number as i64, block.start, first, days, data])?;
    }
    Ok(())
}

/// Читает блок, в котором остановилась запись, чтобы продолжить его.
fn read_open_block(db: &Connection, date: SimDate, count: usize) -> Result<OpenBlock, StoreError> {
    let mut query = db
        .prepare("SELECT grp, first, days, data FROM series_block WHERE start = ?1 ORDER BY grp")?;
    let mut rows = query.query([block_start(date.days())])?;
    let mut groups = Vec::new();
    let mut in_order = true;
    while let Some(row) = rows.next()? {
        in_order &= row.get::<_, i64>(0)? == groups.len() as i64;
        groups.push(PackedGroup {
            first: row.get(1)?,
            days: row.get(2)?,
            data: row.get(3)?,
        });
    }
    let block = OpenBlock::resume(date.days(), &groups)?;
    if in_order && block.len() == count {
        Ok(block)
    } else {
        let text = "последний блок рядов неполон";
        Err(StoreError::Corrupt(text.to_owned()))
    }
}
