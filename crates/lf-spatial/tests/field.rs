//! Обязательные тесты поля из docs/TESTING.md, раздел 2, и свойства, на которые опирается день.

mod common;

use common::{Plain, cell, grid};
use lf_core::geo::Side;
use lf_spatial::{ControlField, FieldError, SpeedMap};

/// Линия поперёк полосы: сторона «плюс» слева от столбца `x`.
fn strip(tiles_x: u16, x: f64) -> Plain {
    Plain::new(tiles_x, 1, move |column, _| x - column)
}

fn circle(tiles: u16, x: f64, y: f64, radius: f64) -> Plain {
    Plain::new(tiles, tiles, move |column, row| {
        radius - distance(column - x, row - y)
    })
}

fn distance(dx: f64, dy: f64) -> f64 {
    (dx * dx + dy * dy).sqrt()
}

/// Прирост площади совпадает с суммой вкладов.
fn adds_up(world: &Plain, area_before: f64) {
    let gap = world.area() - area_before - world.gained;
    assert!(
        gap.abs() < 1e-6,
        "площадь расходится с вкладами на {gap} км²"
    );
}

#[test]
fn straight_front_speed() {
    for (speed, limit) in [(0.02, 0.03), (0.5, 0.03), (2.0, 0.03), (10.0, 0.03)] {
        let mut world = strip(6, 60.0).push(|_, _| speed);
        world.run((10.0 / speed) as usize);
        let before = world.line(20, 0);
        let days = (200.0 / speed) as usize;
        world.run(days);
        let error = (world.line(20, 0) - before) / (speed * days as f64) - 1.0;
        assert!(error.abs() <= limit, "V = {speed}: ошибка скорости {error}");
    }
}

#[test]
fn still_circle_keeps_area() {
    // Давление в дальнем углу включает расчёт вокруг круга, но до него не достаёт.
    let corner = |x, y| if x < 10.0 && y < 10.0 { 0.08 } else { 0.0 };
    let mut world = circle(3, 95.5, 95.5, 15.0).push(corner);
    let (sum, radius) = (world.sum(), world.ray(95.5, 95.5, 0.0));
    world.run(365);
    assert!(((world.sum() - sum) / sum).abs() < 1e-9);
    assert!((world.ray(95.5, 95.5, 0.0) - radius).abs() <= 0.1);
}

#[test]
fn growing_circle_is_round() {
    for speed in [0.2, 2.0] {
        let mut world = circle(4, 127.5, 127.5, 20.0).push(|_, _| speed);
        world.run((5.0 / speed) as usize);
        let rays = |world: &Plain| [0.0, 27.0, 45.0].map(|a| world.ray(127.5, 127.5, a));
        let before = rays(&world);
        world.run((60.0 / speed) as usize);
        let after = rays(&world);
        let errors: Vec<f64> = (0..3)
            .map(|i| (after[i] - before[i]) / 60.0 - 1.0)
            .collect();
        let (low, high) = errors
            .iter()
            .fold((f64::MAX, f64::MIN), |(l, h), e| (l.min(*e), h.max(*e)));
        assert!(
            high - low <= 0.02,
            "V = {speed}: ошибки по направлениям {errors:?}"
        );
        assert!(low.abs() <= 0.03, "V = {speed}: {errors:?}");
    }
}

#[test]
fn barrier_holds() {
    // Последний проходимый столбец 99, его восточный край на 99,5.
    let mut world = strip(4, 60.0).push(|x, _| if x < 100.0 { 1.0 } else { 0.0 });
    for days in [60, 120, 185] {
        world.run(days);
        let past = world.line(20, 0) - 99.5;
        assert!(
            (-1.5..=0.0).contains(&past),
            "линия на {past} км от преграды"
        );
    }
}

#[test]
fn river_delays() {
    let mut world = strip(4, 60.0).push(|x, _| if x == 100.0 { 0.05 } else { 1.0 });
    let mut days = 0;
    while world.line(20, 0) < 120.0 {
        world.run(1);
        days += 1;
    }
    // 60 дней пути и 19 лишних дней на реке.
    assert!((78..=80).contains(&days), "{days} дней");
}

#[test]
fn shore_is_clean() {
    let land = |x: f64, y: f64| y >= 100.0 + 0.3 * x;
    let mut world = Plain::with_ground(4, 4, land, |x, _| 60.0 - x).push(|_, _| 1.0);
    let before = world.area();
    world.run(100);
    adds_up(&world, before);
    assert!((world.line(240, 0) - 158.0).abs() < 1.0);
    let behind = world.values().filter(|(id, value)| {
        let (x, _) = common::place(&world.grid, *id);
        x < 130.0 && *value < 0.9
    });
    assert_eq!(behind.count(), 0, "у берега остались спорные клетки");
}

#[test]
fn merging_adds_up() {
    let mut world = Plain::new(4, 4, |x, y| {
        (18.0 - distance(x - 100.0, y - 127.5)).max(18.0 - distance(x - 155.0, y - 127.5))
    })
    .push(|_, _| 0.5);
    let before = world.area();
    world.run(80);
    adds_up(&world, before);
    assert!(world.at(127, 127) > 0.999);

    // Окружённый участок радиусом 20 км закрывается за 40 дней при 0,5 км/день.
    let mut ring = Plain::new(4, 4, |x, y| {
        let r = distance(x - 127.5, y - 127.5);
        (60.0 - r).min(r - 20.0)
    })
    .push(|_, _| 0.5);
    let before = ring.area();
    ring.run(35);
    assert!(ring.at(127, 127) < 0.0, "закрылся раньше времени");
    ring.run(10);
    assert!(ring.at(127, 127) > 0.0, "не закрылся вовремя");
    ring.run(20);
    adds_up(&ring, before);
    assert!(ring.at(127, 127) > 0.999);
}

#[test]
fn opposite_speeds_part_cleanly() {
    let mut world =
        Plain::new(4, 4, |x, _| 127.5 - x).push(|_, y| if y < 128.0 { 0.5 } else { -0.5 });
    let before = world.area();
    world.run(100);
    adds_up(&world, before);
    assert!((world.line(60, 0) - 176.6).abs() < 1.0);
    assert!((world.line(200, 0) - 78.4).abs() < 1.0);
}

/// Линия стоит на краю страны, где скорость нулевая, и уходит от него.
#[test]
fn line_leaves_zero_speed_zone() {
    for start in [99.5, 99.7, 100.0] {
        let mut world = strip(4, start).push(|x, _| if x < 100.0 { -1.0 } else { 0.0 });
        world.run(30);
        let moved = start - world.line(20, 0);
        assert!(
            (29.0..=30.0).contains(&moved),
            "от {start} ушла на {moved} км"
        );
    }
}

/// Извилистая граница движется там, где на неё давят, а вдали от давления не меняется ни в одной
/// клетке. Соседние блоки при этом считаются с разной силой выравнивания, площадь сходится.
#[test]
fn quiet_line_does_not_move() {
    let coast = |x: f64, y: f64| 32.0 + 3.0 * libm::sin(x / 2.0) - y;
    let mut world = Plain::new(9, 1, coast).push(|x, _| match x {
        x if x < 40.0 => 1.0,
        x if (200.0..240.0).contains(&x) => 0.1,
        _ => 0.0,
    });
    let (start, area) = (world.field.clone(), world.area());
    world.run(20);
    adds_up(&world, area);
    assert!(world.gained > 700.0, "{}", world.gained);
    // Последний блок с давлением четвёртый, его сосед пятый. Дальше тихо.
    for (cell, value) in world.values() {
        let (x, y) = common::place(&world.grid, cell);
        if x > 320.0 {
            assert_eq!(value, start.at(cell), "клетка {x}, {y}");
        }
    }
}

#[test]
fn shares_split_between_sources() {
    let first = |x: f64, _: f64| if x < 128.0 { 0.6 } else { 0.0 };
    let second = |x: f64, y: f64| if y < 32.0 { 0.4 } else { -0.1 } * (x / 256.0);
    let mut world = strip(4, 60.0).push(|x, y| first(x, y) + second(x, y));
    let before = world.area();
    let mut parts = [0.0; 2];
    for _ in 0..60 {
        let day = world.day();
        let part = |speed: &dyn Fn(f64, f64) -> f64| {
            day.used.share(|id| {
                let (x, y) = common::place(&world.grid, id);
                speed(x, y)
            })
        };
        parts[0] += part(&first);
        parts[1] += part(&second);
    }
    adds_up(&world, before);
    assert!((parts[0] + parts[1] - world.gained).abs() < 1e-6);
    assert!(parts[0] > 1000.0 && parts[1] > 100.0, "{parts:?}");
}

#[test]
fn state_survives_encoding() {
    let start = || circle(3, 90.0, 100.0, 30.0).push(|x, y| 1.5 * (x / 192.0) - 0.7 * (y / 192.0));
    let mut whole = start();
    whole.run(20);
    let mut parts = start();
    parts.run(10);
    parts.field = ControlField::decode(&parts.grid, &parts.field.encode()).unwrap();
    parts.run(10);
    assert_eq!(whole.field.encode(), parts.field.encode());
}

#[test]
fn damaged_state_is_refused() {
    let world = strip(2, 60.0);
    let bytes = world.field.encode();
    for wrong in [&bytes[..bytes.len() - 1], &[][..]] {
        assert!(ControlField::decode(&world.grid, wrong).is_err());
    }
    assert!(ControlField::decode(&grid(3, 1), &bytes).is_err());
}

#[test]
fn edge_is_reported() {
    let mut world = circle(2, 63.5, 63.5, 20.0).push(|_, _| 2.0);
    assert!(!world.day().at_edge);
    let mut days = 1;
    while !world.day().at_edge {
        days += 1;
        assert!(days < 40, "край карты не замечен");
    }
    assert!((20..=24).contains(&days), "{days} дней");
}

#[test]
fn impossible_speed_stops_the_day() {
    let mut world = strip(4, 100.0).push(|_, _| 61.0);
    let error = world.field.day(&world.ground, &world.speed).unwrap_err();
    assert_eq!(error, FieldError::TooFast { km_per_day: 61.0 });
    let mut speed = SpeedMap::new(&world.grid);
    speed.add(cell(&world.grid, 100, 5), f64::NAN);
    assert!(world.field.day(&world.ground, &speed).is_err());
}

#[test]
fn sides_have_signs() {
    let world = strip(4, 100.0);
    assert!(world.at(10, 5) * Side::Plus.sign() > 0.99);
    assert!(world.at(250, 5) * Side::Minus.sign() > 0.99);
}
