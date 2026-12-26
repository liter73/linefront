//! Упаковка рядов.
//!
//! Ряды собраны в группы по 256, дни — в блоки по 30. Внутри блока первый день хранится целиком,
//! следующие — разностями, затем всё сжимается zstd. Неизменный ряд почти не занимает места.
//!
//! Ряды, которые появились посреди счёта, занимают новые группы. Первый день такой группы может
//! быть позже начала блока, уже записанные блоки не меняются.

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
    /// Последний принятый день.
    pub end: i32,
    groups: Vec<Group>,
}

/// До 256 рядов, которые начались в один день.
#[derive(Debug, Clone)]
struct Group {
    first: i32,
    last: Vec<i64>,
    bytes: Vec<u8>,
}

/// Группа в том виде, в каком она лежит в файле.
pub struct PackedGroup {
    pub first: i32,
    pub days: i32,
    pub data: Vec<u8>,
}

impl OpenBlock {
    /// Блок без рядов, первым принятым днём будет `day`.
    pub fn new(day: i32) -> Self {
        Self {
            start: block_start(day),
            end: day - 1,
            groups: Vec::new(),
        }
    }

    /// Продолжает блок, который в файле закончился днём `end`.
    pub fn resume(end: i32, packed: &[PackedGroup]) -> Result<Self, StoreError> {
        let start = block_start(end);
        let resume = |group: &PackedGroup| {
            let bytes = unpack(&group.data)?;
            let last = decode(&bytes, group.days)?.pop().ok_or_else(damaged)?;
            let first = group.first;
            let fits = first >= start && first + group.days - 1 == end && last.len() <= GROUP;
            fits.then_some(Group { first, last, bytes })
                .ok_or_else(damaged)
        };
        let groups = packed.iter().map(resume).collect::<Result<_, _>>()?;
        Ok(Self { start, end, groups })
    }

    /// Следующий блок с теми же рядами.
    pub fn next(&self) -> Self {
        let first = self.end + 1;
        let empty = |group: &Group| Group {
            first,
            last: vec![0; group.last.len()],
            bytes: Vec::new(),
        };
        Self {
            start: block_start(first),
            end: self.end,
            groups: self.groups.iter().map(empty).collect(),
        }
    }

    /// Число рядов.
    pub fn len(&self) -> usize {
        self.groups.iter().map(|group| group.last.len()).sum()
    }

    /// Добавляет ряды, которые начнутся со следующего дня. Возвращает номер первого из них,
    /// остальные идут подряд.
    pub fn grow(&mut self, count: usize) -> usize {
        let id = self.groups.len() * GROUP;
        let first = self.end + 1;
        for done in (0..count).step_by(GROUP) {
            self.groups.push(Group {
                first,
                last: vec![0; GROUP.min(count - done)],
                bytes: Vec::new(),
            });
        }
        id
    }

    pub fn push(&mut self, row: &[i64]) {
        assert_eq!(row.len(), self.len(), "в строке дня по числу на каждый ряд");
        let mut rest = row;
        for group in &mut self.groups {
            let (values, others) = rest.split_at(group.last.len());
            rest = others;
            for (value, last) in values.iter().zip(&mut group.last) {
                write_number(&mut group.bytes, value.wrapping_sub(*last));
                *last = *value;
            }
        }
        self.end += 1;
    }

    /// Сжатые группы. Контрольная сумма внутри каждой не даёт принять искажённые числа за верные.
    pub fn packed(&self) -> Result<Vec<PackedGroup>, StoreError> {
        let compressor = || {
            let mut compressor = zstd::bulk::Compressor::new(LEVEL)?;
            compressor.include_checksum(true)?;
            Ok::<_, std::io::Error>(compressor)
        };
        let pack = |compressor: &mut Result<zstd::bulk::Compressor<'_>, std::io::Error>,
                    group: &Group| {
            match compressor {
                Ok(compressor) => Ok(PackedGroup {
                    first: group.first,
                    days: self.end - group.first + 1,
                    data: compressor.compress(&group.bytes)?,
                }),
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
        let mut block = OpenBlock::new(7);
        block.grow(4);
        for row in &rows {
            block.push(row);
        }
        let packed = block.packed().unwrap();
        for offset in 0..4 {
            let expected: Vec<i64> = rows.iter().map(|row| row[offset]).collect();
            assert_eq!(read_series(&packed[0].data, 3, offset).unwrap(), expected);
        }
        assert!(read_series(&packed[0].data, 3, 4).is_err());
        assert!(read_series(b"garbage", 3, 0).is_err());
    }

    #[test]
    fn dates_before_1970_have_blocks_too() {
        assert_eq!(block_start(-1), -30);
        assert_eq!(block_start(0), 0);
        assert_eq!(block_start(29), 0);
    }
}
