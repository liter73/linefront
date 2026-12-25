//! Перенос фигур карты на клетки.

mod common;

use common::{cell, grid, place};
use lf_core::geo::{CELL_M, CellId, MapPoint, Side, TILE};
use lf_core::id::Id;
use lf_spatial::{ControlField, Grid, Ground, distance, fill, opening, trace};
use std::collections::BTreeSet;

/// Точка в километрах от юго-западного угла карты.
fn at(grid: &Grid, x: f64, y: f64) -> MapPoint {
    let theatre = grid.theatre();
    let meters = |km: f64, cells: usize| (km - cells as f64 / 2.0) * CELL_M;
    MapPoint {
        x: meters(x, theatre.width()),
        y: meters(y, theatre.height()),
    }
}

fn ring(grid: &Grid, corners: &[(f64, f64)]) -> Vec<MapPoint> {
    let points = corners.iter().chain(corners.first());
    points.map(|(x, y)| at(grid, *x, *y)).collect()
}

#[test]
fn a_square_covers_its_cells() {
    let grid = grid(1, 1);
    let cells = fill(
        &grid,
        &[ring(
            &grid,
            &[(10.0, 20.0), (15.0, 20.0), (15.0, 22.0), (10.0, 22.0)],
        )],
    );
    let expected: Vec<CellId> = (20..22)
        .flat_map(|y| (10..15).map(move |x| (x, y)))
        .map(|(x, y)| cell(&grid, x, y))
        .collect();
    assert_eq!(cells, expected);
}

#[test]
fn shared_border_has_no_gap_or_overlap() {
    let grid = grid(2, 2);
    // Общая граница наклонная, а страны обходят её в разные стороны.
    let border = [(40.3, 0.0), (55.7, 31.7), (47.1, 60.5), (80.0, 128.0)];
    let mut west = vec![(80.0, 128.0), (0.0, 128.0), (0.0, 0.0)];
    west.extend(&border[..3]);
    let mut east = vec![(128.0, 0.0), (128.0, 128.0)];
    east.extend(border.iter().rev());
    let mut count = vec![0; grid.cells()];
    for shape in [west, east] {
        for id in fill(&grid, &[ring(&grid, &shape)]) {
            count[id.index()] += 1;
        }
    }
    assert!(count.iter().all(|times| *times == 1));
}

#[test]
fn a_hole_stays_empty_and_the_outside_is_cut_off() {
    let grid = grid(1, 1);
    let outer = ring(
        &grid,
        &[(-50.0, -50.0), (40.0, -50.0), (40.0, 40.0), (-50.0, 40.0)],
    );
    let hole = ring(
        &grid,
        &[(10.0, 10.0), (20.0, 10.0), (20.0, 20.0), (10.0, 20.0)],
    );
    let cells = fill(&grid, &[outer, hole]);
    assert_eq!(cells.len(), 40 * 40 - 10 * 10);
    assert!(!cells.contains(&cell(&grid, 15, 15)));
    let far = ring(&grid, &[(100.0, 100.0), (120.0, 100.0), (110.0, 120.0)]);
    assert!(fill(&grid, &[far]).is_empty());
}

#[test]
fn a_traced_line_has_no_diagonal_gaps() {
    let grid = grid(1, 1);
    let line = [
        (2.2, 3.7),
        (30.9, 41.3),
        (30.9, 12.1),
        (5.5, 5.5),
        (60.0, 60.0),
    ];
    let cells = trace(&grid, &line.map(|(x, y)| at(&grid, x, y)));
    assert_eq!(cells.first(), Some(&cell(&grid, 2, 3)));
    assert_eq!(cells.last(), Some(&cell(&grid, 60, 60)));
    for pair in cells.windows(2) {
        let ((x0, y0), (x1, y1)) = (place(&grid, pair[0]), place(&grid, pair[1]));
        assert_eq!((x1 - x0).abs() + (y1 - y0).abs(), 1.0, "щель у {x0}, {y0}");
    }
    // Часть линии за краем карты пропускается.
    let cells = trace(&grid, &[at(&grid, -30.0, 10.5), at(&grid, 200.0, 10.5)]);
    assert_eq!(cells.len(), TILE);
    assert_eq!(cells.iter().collect::<BTreeSet<_>>().len(), TILE);
}

#[test]
fn distance_is_measured_to_the_nearest_piece() {
    let grid = grid(1, 1);
    let pieces = [
        [at(&grid, 10.0, 10.0), at(&grid, 10.0, 40.0)],
        [at(&grid, 10.0, 40.0), at(&grid, 40.0, 40.0)],
    ];
    let far = distance(&grid, &pieces, 12.0);
    let from = |x: usize, y: usize| far[cell(&grid, x, y).index()];
    // Центр клетки (12, 20) лежит в 2,5 км от вертикального отрезка.
    assert!((from(12, 20) - 2.5).abs() < 1e-9);
    assert!((from(20, 36) - 3.5).abs() < 1e-9);
    // До конца отрезка: 3-4-5.
    assert!((from(5, 3) - (4.5f64 * 4.5 + 6.5 * 6.5).sqrt()).abs() < 1e-9);
    assert!(from(40, 20).is_infinite());
}

#[test]
fn opening_field_measures_to_the_outline() {
    let grid = grid(1, 1);
    let mut ground = Ground::closed(grid.cells());
    let mut sides = vec![None; grid.cells()];
    for (index, side) in sides.iter_mut().enumerate() {
        let id = CellId::from_index(index);
        let (x, y) = place(&grid, id);
        // Восьмой ряд закрыт, западнее 30-го столбца сторона «плюс».
        if y != 8.0 {
            ground.open(id, None);
            *side = Some(if x < 30.0 { Side::Plus } else { Side::Minus });
        }
    }
    let value = |field: &ControlField, x: usize| field.at(cell(&grid, x, 20));
    let near = |found: f64, expected: f64| {
        assert!((found - expected).abs() < 1e-9, "{found}, а не {expected}");
    };
    // Контур проходит чуть восточнее края клеток, второй контур лежит внутри одной стороны.
    let border = vec![at(&grid, 30.3, -5.0), at(&grid, 30.3, 70.0)];
    let inside = vec![at(&grid, 12.0, 0.0), at(&grid, 12.0, 64.0)];
    let field = opening(&grid, &ground, &sides, &[border, inside.clone()]);
    near(value(&field, 28), libm::tanh(1.8 / 3.0));
    near(value(&field, 30), -libm::tanh(0.2 / 3.0));
    assert_eq!((value(&field, 5), value(&field, 60)), (1.0, -1.0));

    // Без подходящего контура граница идёт по краям клеток.
    let field = opening(&grid, &ground, &sides, &[inside]);
    near(value(&field, 29), libm::tanh(0.5 / 3.0));
    near(value(&field, 32), -libm::tanh(2.5 / 3.0));
}
