//! Упаковка рядов.
//!
//! Ряды собраны в группы по 256, дни — в блоки по 30. Внутри блока первый день хранится целиком,
//! следующие — разностями, затем всё сжимается zstd. Неизменный ряд почти не занимает места.

use crate::StoreError;
use rayon::prelude::*;

pub const BLOCK_DAYS: i32 = 30;
pub const GROUP: usize = 256;
/// Больше стольки байт распакованная группа занять не может: 10 байт на число.
const MAX_UNPACKED: usize = GROUP * BLOCK_DAYS as usize * 10;
const LEVEL: i32 = 3;

/// Начало блока, в который попадает день.
pub fn block_start(day: i32) -> i32 {
    day.div_euclid(BLOCK_DAYS) * BLOCK_DAYS
}

/// Блок дней, который ещё наполняется.
#[derive(Debug, Clone)]
pub struct OpenBlock {
    pub start: i32,
    pub first: i32,
    pub days: i32,
    last: Vec<i64>,
    groups: Vec<Vec<u8>>,
}

impl OpenBlock {
    pub fn new(day: i32, count: usize) -> Self {
        Self {
            start: block_start(day),
            first: day,
            days: 0,
            last: vec![0; count],
            groups: vec![Vec::new(); count.div_ceil(GROUP)],
        }
    }

    /// Продолжает блок, прочитанный из файла.
    pub fn resume(
        start: i32,
        first: i32,
        days: i32,
        packed: &[Vec<u8>],
    ) -> Result<Self, StoreError> {
        let mut last = Vec::new();
        let mut groups = Vec::with_capacity(packed.len());
        for group in packed {
            let bytes = unpack(group)?;
            let rows = decode(&bytes, days)?;
            last.extend(rows.last().into_iter().flatten().copied());
            groups.push(bytes);
        }
        Ok(Self {
            start,
            first,
            days,
            last,
            groups,
        })
    }

    pub fn push(&mut self, row: &[i64]) {
        assert_eq!(row.len(), self.last.len(), "число рядов не меняется");
        for (index, (value, last)) in row.iter().zip(&mut self.last).enumerate() {
            write_number(&mut self.groups[index / GROUP], value.wrapping_sub(*last));
            *last = *value;
        }
        self.days += 1;
    }

    /// Сжатые группы. Контрольная сумма внутри каждой не даёт принять искажённые числа за верные.
    pub fn packed(&self) -> Result<Vec<Vec<u8>>, StoreError> {
        let compressor = || {
            let mut compressor = zstd::bulk::Compressor::new(LEVEL)?;
            compressor.include_checksum(true)?;
            Ok::<_, std::io::Error>(compressor)
        };
        let pack = |compressor: &mut Result<zstd::bulk::Compressor<'_>, std::io::Error>,
                    bytes: &Vec<u8>| {
            match compressor {
                Ok(compressor) => Ok(compressor.compress(bytes)?),
                Err(error) => Err(StoreError::Io(error.kind().into())),
            }
        };
        self.groups.par_iter().map_init(compressor, pack).collect()
    }
}

/// Значения всех рядов группы за один день блока, считая с нуля.
pub fn read_day(packed: &[u8], days: i32, day: i32) -> Result<Vec<i64>, StoreError> {
    let day = usize::try_from(day).map_err(|_| damaged())?;
    let mut rows = decode(&unpack(packed)?, days)?.into_iter();
    rows.nth(day).ok_or_else(damaged)
}

/// Значения одного ряда по дням блока.
pub fn read_series(packed: &[u8], days: i32, offset: usize) -> Result<Vec<i64>, StoreError> {
    decode(&unpack(packed)?, days)?
        .into_iter()
        .map(|row| row.get(offset).copied().ok_or_else(damaged))
        .collect()
}

fn damaged() -> StoreError {
    StoreError::Corrupt("блок рядов не читается".to_owned())
}

fn unpack(packed: &[u8]) -> Result<Vec<u8>, StoreError> {
    zstd::bulk::decompress(packed, MAX_UNPACKED).map_err(|_| damaged())
}

fn decode(bytes: &[u8], days: i32) -> Result<Vec<Vec<i64>>, StoreError> {
    let mut numbers = Vec::new();
    let mut rest = bytes;
    while !rest.is_empty() {
        numbers.push(read_number(&mut rest).ok_or_else(damaged)?);
    }
    let days = usize::try_from(days).map_err(|_| damaged())?;
    if days == 0 || !numbers.len().is_multiple_of(days) {
        return Err(damaged());
    }
    let width = numbers.len() / days;
    if width == 0 {
        return Err(damaged());
    }
    let mut last = vec![0i64; width];
    Ok(numbers
        .chunks(width)
        .map(|deltas| {
            for (value, delta) in last.iter_mut().zip(deltas) {
                *value = value.wrapping_add(*delta);
            }
            last.clone()
        })
        .collect())
}

fn write_number(out: &mut Vec<u8>, value: i64) {
    let mut bits = ((value << 1) ^ (value >> 63)) as u64;
    while bits >= 0x80 {
        out.push(bits as u8 | 0x80);
        bits >>= 7;
    }
    out.push(bits as u8);
}

fn read_number(bytes: &mut &[u8]) -> Option<i64> {
    let mut bits = 0u64;
    for shift in (0..64).step_by(7) {
        let (byte, rest) = bytes.split_first()?;
        *bytes = rest;
        bits |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some((bits >> 1) as i64 ^ -((bits & 1) as i64));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extreme_values_survive() {
        let rows = [
            vec![i64::MIN, i64::MAX, 0, -1],
            vec![i64::MAX, i64::MIN, 1, -1],
            vec![0, 0, i64::MIN, 5],
        ];
        let mut block = OpenBlock::new(7, 4);
        for row in &rows {
            block.push(row);
        }
        let packed = block.packed().unwrap();
        for offset in 0..4 {
            let expected: Vec<i64> = rows.iter().map(|row| row[offset]).collect();
            assert_eq!(read_series(&packed[0], 3, offset).unwrap(), expected);
        }
        assert!(read_series(&packed[0], 3, 4).is_err());
        assert!(read_series(b"garbage", 3, 0).is_err());
    }

    #[test]
    fn dates_before_1970_have_blocks_too() {
        assert_eq!(block_start(-1), -30);
        assert_eq!(block_start(0), 0);
        assert_eq!(block_start(29), 0);
    }
}
