//! Начальное поле: сторона каждой клетки известна, значение зависит от расстояния до линии.

use crate::field::W;
use crate::{ControlField, Grid, Ground, distance};
use lf_core::geo::{CELL_M, MapPoint, Side};
use lf_core::id::Id;

/// Дальше стольких км от линии поле равно ±1.
const REACH_KM: f64 = 18.0;
/// Контур делится на куски не длиннее, чтобы у каждого была одна клетка с каждой стороны.
const PIECE_KM: f64 = 1.0;
/// На таком расстоянии от куска контура смотрим, чьи клетки лежат по обе стороны.
const ASIDE_KM: f64 = 0.75;

/// Строит поле `C = ±tanh(d / w)`, где `d` — расстояние до границы между сторонами.
///
/// `outlines` — контуры стран и занятых территорий. Границей служат те их куски, по обе стороны
/// которых лежат клетки разных сторон. Там, где контура нет, граница идёт по краям клеток.
pub fn opening(
    grid: &Grid,
    ground: &Ground,
    sides: &[Option<Side>],
    outlines: &[Vec<MapPoint>],
) -> ControlField {
    let side_at = |point: MapPoint| grid.cell_at(point).and_then(|cell| sides[cell.index()]);
    let mut pieces = Vec::new();
    for pair in outlines.iter().flat_map(|outline| outline.windows(2)) {
        let (dx, dy) = (pair[1].x - pair[0].x, pair[1].y - pair[0].y);
        let length = (dx * dx + dy * dy).sqrt();
        if length == 0.0 {
            continue;
        }
        let count = (length / (PIECE_KM * CELL_M)).ceil();
        let along = |share: f64| MapPoint {
            x: pair[0].x + share * dx,
            y: pair[0].y + share * dy,
        };
        let aside = ASIDE_KM * CELL_M / length;
        let mut number = 0.0;
        while number < count {
            let middle = along((number + 0.5) / count);
            let beside = |sign: f64| {
                side_at(MapPoint {
                    x: middle.x - sign * aside * dy,
                    y: middle.y + sign * aside * dx,
                })
            };
            if let (Some(left), Some(right)) = (beside(1.0), beside(-1.0))
                && left != right
            {
                pieces.push([along(number / count), along((number + 1.0) / count)]);
            }
            number += 1.0;
        }
    }
    let mut far = distance(grid, &pieces, REACH_KM);
    let missed = bare_edges(grid, sides, &far);
    if !missed.is_empty() {
        pieces.extend(missed);
        far = distance(grid, &pieces, REACH_KM);
    }
    ControlField::new(grid, ground, |cell| {
        let sign = sides[cell.index()].map_or(0.0, Side::sign);
        let far = far[cell.index()];
        sign * if far.is_finite() {
            libm::tanh(far / W)
        } else {
            1.0
        }
    })
}

/// Края между клетками разных сторон, рядом с которыми нет ни одного куска контура.
fn bare_edges(grid: &Grid, sides: &[Option<Side>], far: &[f64]) -> Vec<[MapPoint; 2]> {
    let theatre = grid.theatre();
    let mut edges = Vec::new();
    for y in 0..theatre.height() {
        for x in 0..theatre.width() {
            let cell = theatre.cell(x, y);
            let Some(side) = sides[cell.index()] else {
                continue;
            };
            for (dx, dy) in [(1, 0), (0, 1)] {
                if x + dx == theatre.width() || y + dy == theatre.height() {
                    continue;
                }
                let next = theatre.cell(x + dx, y + dy);
                let near = far[cell.index()].min(far[next.index()]);
                if sides[next.index()].is_some_and(|other| other != side) && near > PIECE_KM {
                    let (a, b) = (grid.cell_center(cell), grid.cell_center(next));
                    let middle = ((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);
                    let (half_x, half_y) = ((b.y - a.y) / 2.0, (b.x - a.x) / 2.0);
                    edges.push([
                        MapPoint {
                            x: middle.0 - half_x,
                            y: middle.1 - half_y,
                        },
                        MapPoint {
                            x: middle.0 + half_x,
                            y: middle.1 + half_y,
                        },
                    ]);
                }
            }
        }
    }
    edges
}
