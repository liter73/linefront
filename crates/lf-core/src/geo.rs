//! Координаты и разметка театра. Здесь только данные, расчёты живут в `lf-spatial`.

use crate::id::Id;
use serde::{Deserialize, Serialize};

/// Клеток на стороне блока. Блок является единицей хранения и расчёта, а не провинцией.
pub const TILE: usize = 64;
pub const TILE_CELLS: usize = TILE * TILE;
/// Сторона клетки в метрах.
pub const CELL_M: f64 = 1000.0;
/// Предел скорости линии, км/день: быстрее она вышла бы за сутки из блоков, выбранных утром.
pub const MAX_LINE_SPEED: f64 = 60.0;

/// Сторона, за которую считается контроль.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Side {
    Plus,
    Minus,
}

impl Side {
    /// Знак поля контроля, при котором территория принадлежит стороне.
    pub fn sign(self) -> f64 {
        match self {
            Self::Plus => 1.0,
            Self::Minus => -1.0,
        }
    }

    pub fn other(self) -> Self {
        match self {
            Self::Plus => Self::Minus,
            Self::Minus => Self::Plus,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GeoError {
    #[error("«{0}» не является числом градусов")]
    NotANumber(String),
    #[error("{what} {value}° вне диапазона ±{limit}°")]
    OutOfRange {
        what: &'static str,
        value: String,
        limit: u8,
    },
}

/// Точка на эллипсоиде WGS 84 в десятимиллионных долях градуса.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct GeoPoint {
    pub lat_e7: i32,
    pub lon_e7: i32,
}

impl GeoPoint {
    pub fn from_degrees(lat: f64, lon: f64) -> Result<Self, GeoError> {
        let whole = |what: &'static str, value: f64, limit: u8| {
            if value.is_nan() {
                Err(GeoError::NotANumber(value.to_string()))
            } else if value.abs() > f64::from(limit) {
                Err(GeoError::OutOfRange {
                    what,
                    value: value.to_string(),
                    limit,
                })
            } else {
                Ok((value * 1e7).round() as i32)
            }
        };
        Ok(Self {
            lat_e7: whole("широта", lat, 90)?,
            lon_e7: whole("долгота", lon, 180)?,
        })
    }

    pub fn parse(lat: &str, lon: &str) -> Result<Self, GeoError> {
        let number = |text: &str| {
            let text = text.trim();
            text.parse::<f64>()
                .ok()
                .filter(|value| value.is_finite())
                .ok_or_else(|| GeoError::NotANumber(text.to_owned()))
        };
        Self::from_degrees(number(lat)?, number(lon)?)
    }

    pub fn lat(self) -> f64 {
        f64::from(self.lat_e7) / 1e7
    }

    pub fn lon(self) -> f64 {
        f64::from(self.lon_e7) / 1e7
    }
}

/// Точка плоской карты театра: метры от его центра на восток и на север.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MapPoint {
    pub x: f64,
    pub y: f64,
}

/// Прямоугольник карты, внутри которого считается поле контроля.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Theatre {
    pub center: GeoPoint,
    /// Блоков с запада на восток.
    pub tiles_x: u16,
    /// Блоков с юга на север.
    pub tiles_y: u16,
}

impl Theatre {
    /// Больше блоков не нужно ни одному театру, а память на поле растёт вместе с ними.
    pub const MAX_TILES: usize = 4096;

    /// Карта не пустая и не больше допустимой.
    pub fn fits(self) -> bool {
        (1..=Self::MAX_TILES).contains(&self.tiles())
    }

    pub fn tiles(self) -> usize {
        usize::from(self.tiles_x) * usize::from(self.tiles_y)
    }

    pub fn cells(self) -> usize {
        self.tiles() * TILE_CELLS
    }

    /// Клеток с запада на восток.
    pub fn width(self) -> usize {
        usize::from(self.tiles_x) * TILE
    }

    /// Клеток с юга на север.
    pub fn height(self) -> usize {
        usize::from(self.tiles_y) * TILE
    }

    /// Клетка по столбцу и ряду, считая с юго-западного угла карты.
    pub fn cell(self, x: usize, y: usize) -> CellId {
        let tile = y / TILE * usize::from(self.tiles_x) + x / TILE;
        CellId::from_index(tile * TILE_CELLS + y % TILE * TILE + x % TILE)
    }

    /// Столбец и ряд клетки.
    pub fn place(self, cell: CellId) -> (usize, usize) {
        let (tile, inner) = (cell.index() / TILE_CELLS, cell.index() % TILE_CELLS);
        let tiles_x = usize::from(self.tiles_x);
        (
            tile % tiles_x * TILE + inner % TILE,
            tile / tiles_x * TILE + inner / TILE,
        )
    }
}

/// Клетка поля: номер блока, умноженный на 4096, плюс номер внутри блока.
///
/// Блоки и клетки внутри них идут рядами с запада на восток, ряды с юга на север.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CellId(pub u32);

impl Id for CellId {
    fn from_index(index: usize) -> Self {
        Self(u32::try_from(index).expect("номер клетки не помещается в u32"))
    }

    fn index(self) -> usize {
        self.0 as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn degrees_become_whole_numbers() {
        let point = GeoPoint::parse("48.75", " -33.5000001 ").unwrap();
        assert_eq!((point.lat_e7, point.lon_e7), (487_500_000, -335_000_001));
        assert_eq!((point.lat(), point.lon()), (48.75, -33.500_000_1));
        assert_eq!(
            GeoPoint::from_degrees(90.0, 180.0).unwrap().lat_e7,
            900_000_000
        );
    }

    #[test]
    fn wrong_degrees_are_refused() {
        let error = |lat: &str, lon: &str| GeoPoint::parse(lat, lon).unwrap_err().to_string();
        assert_eq!(
            error("48,75", "33.5"),
            "«48,75» не является числом градусов"
        );
        assert_eq!(error("nan", "33.5"), "«nan» не является числом градусов");
        assert_eq!(error("91", "33.5"), "широта 91° вне диапазона ±90°");
        assert_eq!(error("48", "-180.5"), "долгота -180.5° вне диапазона ±180°");
    }

    #[test]
    fn sides_are_opposite() {
        assert_eq!((Side::Plus.sign(), Side::Minus.sign()), (1.0, -1.0));
        assert_eq!(Side::Plus.other(), Side::Minus);
        assert_eq!(Side::Minus.other(), Side::Plus);
    }
}
