//! Картина поля контроля для истории и показа: один байт на клетку.
//!
//! Мир считается по точному полю. Картина нужна, чтобы хранить каждый день и рисовать линию: рядом
//! с линией один шаг байта равен примерно 24 метрам.

use crate::geo::{CellId, TILE_CELLS, Theatre};
use crate::id::Id;

/// Сюда линия не заходит: море, крупное озеро, закрытая страна.
const CLOSED: u8 = 0;
/// Байт клетки, где силы сторон равны. Стороне «минус» отвечают байты от 1, стороне «плюс» до 255.
const EVEN: f64 = 128.0;
const FULL: f64 = 127.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    theatre: Theatre,
    bytes: Vec<u8>,
}

/// Чем одна картина отличается от другой: разность байтов в изменившихся блоках.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Frame {
    pub tiles: Vec<(u32, Vec<u8>)>,
}

impl Picture {
    /// Картина, где закрыто всё.
    pub fn blank(theatre: Theatre) -> Self {
        Self {
            theatre,
            bytes: vec![CLOSED; theatre.cells()],
        }
    }

    /// Картина из байтов всех клеток по порядку, см. [`Picture::byte`].
    pub fn new(theatre: Theatre, bytes: Vec<u8>) -> Self {
        assert_eq!(
            bytes.len(),
            theatre.cells(),
            "байт должно быть по числу клеток"
        );
        Self { theatre, bytes }
    }

    /// Байт клетки по значению поля.
    pub fn byte(value: Option<f64>) -> u8 {
        value.map_or(CLOSED, |c| (EVEN + (c * FULL).round()) as u8)
    }

    pub fn theatre(&self) -> Theatre {
        self.theatre
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Значение поля в клетке. У закрытой клетки его нет.
    pub fn at(&self, cell: CellId) -> Option<f64> {
        let byte = self.bytes[cell.index()];
        (byte != CLOSED).then(|| (f64::from(byte) - EVEN) / FULL)
    }

    /// Что надо изменить, чтобы из этой картины получилась `next`.
    pub fn changes(&self, next: &Self) -> Frame {
        let tiles = |picture: &'_ Self| picture.bytes.len() / TILE_CELLS;
        assert_eq!(tiles(self), tiles(next), "картины разного размера");
        let pairs = self
            .bytes
            .chunks(TILE_CELLS)
            .zip(next.bytes.chunks(TILE_CELLS));
        let changed = (0..).zip(pairs).filter(|(_, (old, new))| old != new);
        Frame {
            tiles: changed
                .map(|(tile, (old, new))| {
                    let difference = new.iter().zip(old).map(|(n, o)| n.wrapping_sub(*o));
                    (tile, difference.collect())
                })
                .collect(),
        }
    }

    /// Применяет изменения. `false`, если они не от этой карты.
    #[must_use]
    pub fn apply(&mut self, frame: &Frame) -> bool {
        let count = self.bytes.len() / TILE_CELLS;
        let fits =
            |(tile, bytes): &(u32, Vec<u8>)| (*tile as usize) < count && bytes.len() == TILE_CELLS;
        if !frame.tiles.iter().all(fits) {
            return false;
        }
        for (tile, difference) in &frame.tiles {
            let from = *tile as usize * TILE_CELLS;
            let bytes = &mut self.bytes[from..from + TILE_CELLS];
            for (byte, change) in bytes.iter_mut().zip(difference) {
                *byte = byte.wrapping_add(*change);
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geo::GeoPoint;

    fn theatre() -> Theatre {
        Theatre {
            center: GeoPoint::from_degrees(0.0, 0.0).unwrap(),
            tiles_x: 2,
            tiles_y: 2,
        }
    }

    fn drawn(value: impl Fn(usize) -> Option<f64>) -> Picture {
        let bytes = (0..theatre().cells()).map(|index| Picture::byte(value(index)));
        Picture::new(theatre(), bytes.collect())
    }

    #[test]
    fn a_picture_keeps_the_field_within_half_a_step() {
        let value = |index: usize| (!index.is_multiple_of(3)).then(|| index as f64 / 8192.0 - 1.0);
        let picture = drawn(value);
        for index in 0..theatre().cells() {
            let found = picture.at(CellId::from_index(index));
            assert_eq!(found.is_some(), value(index).is_some());
            let gap = found.unwrap_or(0.0) - value(index).unwrap_or(0.0);
            assert!(gap.abs() <= 0.5 / 127.0, "клетка {index}: ошибка {gap}");
        }
        assert_eq!(drawn(|_| Some(-1.0)).at(CellId(0)), Some(-1.0));
    }

    #[test]
    fn changes_hold_only_what_changed() {
        let old = drawn(|index| (index >= 100).then_some(1.0));
        let new = drawn(|index| (index >= 100).then_some(if index == 9000 { -1.0 } else { 1.0 }));
        let frame = old.changes(&new);
        let tiles: Vec<u32> = frame.tiles.iter().map(|(tile, _)| *tile).collect();
        assert_eq!(tiles, [2]);
        assert_eq!(old.changes(&old), Frame::default());

        let mut picture = old.clone();
        assert!(picture.apply(&frame));
        assert_eq!(picture, new);
        let mut picture = Picture::blank(theatre());
        assert!(picture.apply(&Picture::blank(theatre()).changes(&new)));
        assert_eq!(picture, new);
    }

    #[test]
    fn changes_of_another_map_are_refused() {
        let mut picture = Picture::blank(theatre());
        for tile in [(4, vec![1; TILE_CELLS]), (0, vec![1; 5])] {
            assert!(!picture.apply(&Frame { tiles: vec![tile] }));
        }
        assert_eq!(picture, Picture::blank(theatre()));
    }
}
