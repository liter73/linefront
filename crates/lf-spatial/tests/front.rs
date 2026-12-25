//! Линия, площади и контроль объектов.

mod common;

use common::{Plain, W, cell, grid, place, profile};
use lf_core::date::SimDate;
use lf_core::geo::{CellId, MapPoint, Side};
use lf_core::id::{Id, StateId};
use lf_spatial::{
    ControlField, Grid, Ground, Line, SiteChange, SiteControl, StateArea, areas, contour,
};

fn front(world: &Plain, level: f64) -> Vec<Line> {
    contour(
        &world.grid,
        |id| world.ground.is_open(id).then(|| world.field.at(id)),
        level,
    )
}

/// Столбец и ряд точки карты.
fn column_row(grid: &Grid, point: MapPoint) -> (f64, f64) {
    let origin = grid.cell_center(cell(grid, 0, 0));
    ((point.x - origin.x) / 1000.0, (point.y - origin.y) / 1000.0)
}

/// Слева по ходу каждого отрезка поле больше, чем справа.
fn plus_on_the_left(world: &Plain, line: &Line) {
    for pair in line.points.windows(2) {
        let (dx, dy) = (pair[1].x - pair[0].x, pair[1].y - pair[0].y);
        let length = (dx * dx + dy * dy).sqrt();
        assert!(length > 0.0, "отрезок нулевой длины");
        let middle = MapPoint {
            x: (pair[0].x + pair[1].x) / 2.0,
            y: (pair[0].y + pair[1].y) / 2.0,
        };
        let beside = |meters: f64| {
            let point = MapPoint {
                x: middle.x - dy / length * meters,
                y: middle.y + dx / length * meters,
            };
            world.field.at(world.grid.cell_at(point).unwrap())
        };
        assert!(
            beside(2000.0) > beside(-2000.0),
            "«плюс» не слева у {middle:?}"
        );
    }
}

#[test]
fn circle_contour() {
    let world = Plain::new(2, 2, |x, y| {
        let (dx, dy) = (x - 63.5, y - 63.5);
        20.0 - (dx * dx + dy * dy).sqrt()
    });
    let lines = front(&world, 0.0);
    assert_eq!(lines.len(), 1);
    assert!(lines[0].closed);
    let length = lines[0].length_km();
    assert!((length / 125.66 - 1.0).abs() < 0.01, "длина {length} км");
    for point in &lines[0].points {
        let (x, y) = column_row(&world.grid, *point);
        let radius = ((x - 63.5) * (x - 63.5) + (y - 63.5) * (y - 63.5)).sqrt();
        assert!((radius - 20.0).abs() <= 0.05, "точка на {radius} км");
    }
    // Граница спорной зоны проходит там, где |C| = 0,5.
    let inner = front(&world, 0.5)[0].length_km() / (2.0 * std::f64::consts::PI);
    let expected = 20.0 - W * libm::atanh(0.5);
    assert!((inner - expected).abs() < 0.2, "{inner} против {expected}");
}

#[test]
fn line_ends_at_shore() {
    // Суша севернее ряда 20, на минусовой стороне окружён участок радиусом 10 км.
    let world = Plain::with_ground(
        2,
        1,
        |_, y| y >= 20.0,
        |x, y| {
            let (dx, dy) = (x - 100.0, y - 42.0);
            (50.0 - x).max(10.0 - (dx * dx + dy * dy).sqrt())
        },
    );
    let lines = front(&world, 0.0);
    assert_eq!(lines.len(), 2);
    let (open, ring) = (&lines[0], &lines[1]);
    assert!(!open.closed && ring.closed);
    let ends = [open.points[0], *open.points.last().unwrap()].map(|p| column_row(&world.grid, p));
    assert_eq!(ends.map(|(x, _)| x.round()), [50.0, 50.0]);
    let mut rows = ends.map(|(_, y)| y.round());
    rows.sort_by(f64::total_cmp);
    assert_eq!(rows, [20.0, 63.0]);
    for point in lines.iter().flat_map(|line| &line.points) {
        let id = world.grid.cell_at(*point).unwrap();
        assert!(world.ground.is_open(id), "линия прошла по морю");
    }
}

#[test]
fn plus_is_on_the_left() {
    let strip = Plain::new(2, 1, |x, _| 50.25 - x);
    let turned = Plain::new(2, 1, |x, _| x - 50.25);
    let circle = Plain::new(2, 2, |x, y| {
        let (dx, dy) = (x - 60.3, y - 63.8);
        20.0 - (dx * dx + dy * dy).sqrt()
    });
    for world in [&strip, &turned, &circle] {
        for level in [-0.5, 0.0, 0.5] {
            let lines = front(world, level);
            assert_eq!(lines.len(), 1);
            plus_on_the_left(world, &lines[0]);
        }
    }
}

#[test]
fn saddle_is_stable() {
    let grid = grid(1, 1);
    let two = [cell(&grid, 10, 10), cell(&grid, 11, 11)];
    let lines = |plus: f64| {
        contour(
            &grid,
            |id| Some(if two.contains(&id) { plus } else { -0.9 }),
            0.0,
        )
    };
    // Среднее квадрата отрицательно: каждая клетка окружена своим кольцом.
    assert_eq!(lines(0.8).len(), 2);
    // Среднее положительно или равно уровню: клетки соединены.
    assert_eq!(lines(1.0).len(), 1);
    assert_eq!(lines(0.9).len(), 1);
    assert_eq!(lines(1.0), lines(1.0));
}

#[test]
fn nothing_to_draw() {
    let calm = Plain::new(1, 1, |_, _| 50.0);
    assert!(front(&calm, 0.0).is_empty());
    let sea = Plain::with_ground(1, 1, |_, _| false, |x, _| 30.0 - x);
    assert!(front(&sea, 0.0).is_empty());
}

#[test]
fn areas_match_shapes() {
    let grid = grid(2, 2);
    let (left, right) = (StateId(0), StateId(1));
    let mut ground = Ground::closed(grid.cells());
    for index in 0..grid.cells() {
        let id = CellId::from_index(index);
        ground.open(
            id,
            Some(if place(&grid, id).0 < 64.0 {
                left
            } else {
                right
            }),
        );
    }
    let field = ControlField::new(&grid, &ground, |id| profile(63.5 - place(&grid, id).0));
    let found = areas(&ground, &field, 2);
    let close = |value: f64, expected: f64| {
        assert!((value - expected).abs() < 1e-6, "{value} против {expected}");
    };
    close(found.weighted_plus, 8192.0);
    // Линия совпадает с границей стран, поэтому ни одна не держит чужой земли.
    let both = |state: &StateArea| (state.plus, state.minus);
    let expected = [(8192.0, 0.0), (0.0, 8192.0)];
    for (state, (plus, minus)) in found.by_state.iter().zip(expected) {
        close(both(state).0, plus);
        close(both(state).1, minus);
    }
    // |C| < 0,5 на расстоянии до 1,65 км: по две клетки в обе стороны от линии.
    close(found.contested, 4.0 * 128.0);

    // Закрытые клетки в площадь не входят.
    for y in 0..128 {
        for x in 0..32 {
            ground.close(cell(&grid, x, y));
        }
    }
    close(areas(&ground, &field, 2).weighted_plus, 4096.0);
}

#[test]
fn a_slanted_line_divides_the_area_evenly() {
    let grid = grid(2, 2);
    let mut ground = Ground::closed(grid.cells());
    for index in 0..grid.cells() {
        ground.open(CellId::from_index(index), Some(StateId(0)));
    }
    // Линия под углом через точку (60, 63,5): слева 60,5 км из 128 в каждом ряду в среднем.
    let field = ControlField::new(&grid, &ground, |id| {
        let (x, y) = place(&grid, id);
        profile((60.0 - x) * 0.8 + (y - 63.5) * 0.6)
    });
    let found = areas(&ground, &field, 1).by_state[0];
    assert!((found.plus - 60.5 * 128.0).abs() < 1.0, "{found:?}");
    assert!((found.plus + found.minus - 16_384.0).abs() < 1e-6);
}

#[test]
fn site_needs_clear_change() {
    let day = |number: i32| SimDate::from_ymd(2022, 2, 24).unwrap().add_days(number);
    let mut site = SiteControl::new(Side::Plus, day(0));
    let changes: Vec<_> = [0.9, 0.3, 0.19, -0.5, -0.61]
        .into_iter()
        .enumerate()
        .map(|(number, c)| site.update(c, day(number as i32 + 1)))
        .collect();
    assert_eq!(
        changes,
        [
            None,
            None,
            Some(SiteChange::Contested),
            None,
            Some(SiteChange::Taken(Side::Minus)),
        ]
    );
    assert_eq!(
        (site.holder, site.contested, site.since),
        (Side::Minus, false, day(5))
    );

    // Спорный объект может вернуться прежнему владельцу.
    assert_eq!(site.update(-0.1, day(6)), Some(SiteChange::Contested));
    assert_eq!(
        site.update(-0.7, day(7)),
        Some(SiteChange::Taken(Side::Minus))
    );
    // Линия прошла объект за один день: владелец меняется сразу.
    assert_eq!(
        site.update(0.8, day(8)),
        Some(SiteChange::Taken(Side::Plus))
    );
    assert_eq!(site.update(0.8, day(9)), None);
}
