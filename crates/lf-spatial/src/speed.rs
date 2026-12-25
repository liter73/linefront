//! Скорость линии по клеткам и учёт того, какую площадь она дала.

use crate::Grid;
use lf_core::geo::{CellId, TILE_CELLS};
use lf_core::id::Id;

/// Скорость линии в км/день. Положительная двигает её в пользу стороны «плюс».
///
/// Место занимают только блоки, где скорость не нулевая.
#[derive(Debug, Clone)]
pub struct SpeedMap {
    tiles: Vec<Option<Box<[f64]>>>,
}

impl SpeedMap {
    pub fn new(grid: &Grid) -> Self {
        Self {
            tiles: vec![None; grid.theatre().tiles()],
        }
    }

    /// Прибавляет скорость ещё одного источника.
    pub fn add(&mut self, cell: CellId, km_per_day: f64) {
        if km_per_day != 0.0 {
            add(&mut self.tiles, cell, km_per_day);
        }
    }

    /// Прибавляет скорости другой карты.
    pub fn add_map(&mut self, other: &Self) {
        for (tile, more) in self.tiles.iter_mut().zip(&other.tiles) {
            match (tile, more) {
                (Some(tile), Some(more)) => tile.iter_mut().zip(more).for_each(|(a, b)| *a += b),
                (tile @ None, Some(more)) => *tile = Some(more.clone()),
                (_, None) => {}
            }
        }
    }

    pub fn get(&self, cell: CellId) -> f64 {
        self.tile(cell.index() / TILE_CELLS)
            .map_or(0.0, |tile| tile[cell.index() % TILE_CELLS])
    }

    pub(crate) fn tile(&self, tile: usize) -> Option<&[f64]> {
        self.tiles[tile].as_deref()
    }
}

/// Сколько км² за день дала бы скорость 1 км/день в каждой клетке.
///
/// Скорость линии складывается из источников, поэтому площадь делится между ними точно, сколько
/// бы их ни было.
#[derive(Debug, Clone)]
pub struct UsedSpeed {
    tiles: Vec<Option<Box<[f64]>>>,
}

impl UsedSpeed {
    pub(crate) fn new(tiles: usize) -> Self {
        Self {
            tiles: vec![None; tiles],
        }
    }

    pub(crate) fn add(&mut self, cell: CellId, area: f64) {
        add(&mut self.tiles, cell, area);
    }

    /// Прирост площади стороны «плюс» в км², который дал источник с такой скоростью.
    pub fn share(&self, speed: impl Fn(CellId) -> f64) -> f64 {
        let mut total = 0.0;
        for (index, tile) in self.tiles.iter().enumerate() {
            for (inner, area) in tile.iter().flat_map(|tile| tile.iter().enumerate()) {
                if *area != 0.0 {
                    total += area * speed(CellId::from_index(index * TILE_CELLS + inner));
                }
            }
        }
        total
    }
}

fn add(tiles: &mut [Option<Box<[f64]>>], cell: CellId, value: f64) {
    let tile = tiles[cell.index() / TILE_CELLS]
        .get_or_insert_with(|| vec![0.0; TILE_CELLS].into_boxed_slice());
    tile[cell.index() % TILE_CELLS] += value;
}
