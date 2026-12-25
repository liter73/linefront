//! Цена дня поля на карте размером с настоящий театр.
//!
//! cargo run --release -p lf-spatial --example field_cost
//! Число потоков задаёт переменная RAYON_NUM_THREADS.
#![allow(
    clippy::disallowed_methods,
    reason = "замер времени идёт вне симуляции"
)]

use lf_core::geo::{CellId, GeoPoint, TILE, Theatre};
use lf_core::id::{Id, StateId};
use lf_spatial::{ControlField, Grid, Ground, Line, SpeedMap, areas, contour};
use std::time::Instant;

fn main() {
    let grid = Grid::new(Theatre {
        center: GeoPoint::from_degrees(48.75, 33.5).expect("точка верна"),
        tiles_x: 28,
        tiles_y: 22,
    });
    let place = |id: CellId| {
        let center = grid.cell_center(id);
        (
            center.x / 1000.0 + (14 * TILE) as f64,
            center.y / 1000.0 + (11 * TILE) as f64,
        )
    };
    let bend = |y: f64| 900.0 + 150.0 * libm::sin(y / 120.0);
    for fastest in [0.0, 0.2, 2.0, 10.0, 40.0] {
        let mut ground = Ground::closed(grid.cells());
        let mut speed = SpeedMap::new(&grid);
        for id in (0..grid.cells()).map(CellId::from_index) {
            let (x, y) = place(id);
            let lake = (x - 900.0).abs() < 200.0 && (y - 1300.0).abs() < 40.0;
            if y > 60.0 + 0.05 * x && !lake {
                ground.open(id, Some(StateId(u32::from(x > 1000.0))));
            }
            for area in 0..8 {
                let y0 = 90.0 + 180.0 * f64::from(area);
                let (dx, dy) = (x - bend(y0), y - y0);
                let inside = 1.0 - (dx * dx + dy * dy) / (70.0 * 70.0);
                if inside > 0.0 {
                    let part = match area {
                        3 => 1.0,
                        _ if area % 2 == 0 => 0.3,
                        _ => -0.2,
                    };
                    speed.add(id, fastest * part * inside * inside);
                }
            }
        }
        let mut field = ControlField::new(&grid, &ground, |id| {
            let (x, y) = place(id);
            libm::tanh((bend(y) - x) * 0.7 / 3.0)
        });
        let days = if fastest > 5.0 { 5 } else { 20 };
        let clock = Instant::now();
        let mut substeps = 0;
        for _ in 0..days {
            substeps = field.day(&ground, &speed).expect("день считается").substeps;
        }
        let per_day = clock.elapsed().as_secs_f64() * 1000.0 / f64::from(days);
        let clock = Instant::now();
        let state = field.encode();
        blake3::hash(&state);
        let save = clock.elapsed().as_secs_f64() * 1000.0;
        let bytes = state.len() as f64 / 1e6;
        let clock = Instant::now();
        let found = areas(&ground, &field, 2);
        let measure = clock.elapsed().as_secs_f64() * 1000.0;
        let clock = Instant::now();
        let lines = contour(&grid, |id| ground.is_open(id).then(|| field.at(id)), 0.0);
        let draw = clock.elapsed().as_secs_f64() * 1000.0;
        let length: f64 = lines.iter().map(Line::length_km).sum();
        println!(
            "до {fastest:>4} км/день: подшагов {substeps:>3}, {per_day:>7.1} мс/день, \
             состояние {bytes:.1} МБ с хешем за {save:.1} мс; площади {:.0} км² за {measure:.1} мс, \
             линия {length:.0} км за {draw:.1} мс",
            found.weighted_plus
        );
    }
}
