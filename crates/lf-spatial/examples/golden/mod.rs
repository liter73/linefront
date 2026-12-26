//! Небольшой мир, хеш которого обязан совпадать на всех платформах и при любом числе потоков.

use lf_core::geo::{CellId, GeoPoint, TILE, Theatre};
use lf_core::id::Id;
use lf_spatial::{ControlField, Grid, Ground, SpeedMap};

/// Меняется только вместе с правилом поля, см. docs/TESTING.md, раздел 4.
pub const HASH: &str = "95fa9352e47482e5a1cd11c36ab48c22338ce641dd6bdfe87fc6a40de884c61d";

pub fn hash() -> String {
    let grid = Grid::new(Theatre {
        center: GeoPoint::from_degrees(48.75, 33.5).expect("точка верна"),
        tiles_x: 3,
        tiles_y: 3,
    });
    let width = (3 * TILE) as f64;
    let place = |id: CellId| {
        let center = grid.cell_center(id);
        (
            center.x / 1000.0 + width / 2.0 - 0.5,
            center.y / 1000.0 + width / 2.0 - 0.5,
        )
    };
    let bend = |y: f64| 90.0 + 25.0 * libm::sin(y / 25.0);
    let mut ground = Ground::closed(grid.cells());
    let mut speed = SpeedMap::new(&grid);
    for id in (0..grid.cells()).map(CellId::from_index) {
        let (x, y) = place(id);
        let lake = (x - 120.0) * (x - 120.0) + (y - 60.0) * (y - 60.0) < 150.0;
        if y > 20.0 + 0.2 * x && !lake {
            ground.open(id, None);
        }
        let river = (x - y * 0.5 - 60.0).abs() < 1.0;
        let hill = 1.0 / (1.0 + (x - 100.0) * (x - 100.0) / 900.0);
        let slope = 1.5 * hill - 0.8 * (y / width);
        speed.add(id, if river { slope * 0.1 } else { slope });
    }
    let mut field = ControlField::new(&grid, &ground, |id| {
        let (x, y) = place(id);
        libm::tanh((bend(y) - x) / 3.0)
    });
    let mut gained = 0.0;
    for _ in 0..100 {
        let day = field.day(&ground, &speed).expect("день считается");
        gained += day.used.share(|id| speed.get(id));
    }
    let mut hasher = blake3::Hasher::new();
    hasher.update(&field.encode());
    hasher.update(&gained.to_le_bytes());
    hasher.finalize().to_hex().to_string()
}
