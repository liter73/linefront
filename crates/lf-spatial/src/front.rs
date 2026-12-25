//! Линия фронта: изолиния поля контроля. Она строится по полю и нигде не хранится.

use crate::Grid;
use lf_core::geo::{CellId, MapPoint};
use std::collections::{BTreeMap, BTreeSet};

/// Линия, у которой сторона «плюс» всегда слева по ходу.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub points: Vec<MapPoint>,
    /// Последняя точка соединена с первой.
    pub closed: bool,
}

impl Line {
    pub fn length_km(&self) -> f64 {
        let step = |a: MapPoint, b: MapPoint| {
            let (dx, dy) = (b.x - a.x, b.y - a.y);
            (dx * dx + dy * dy).sqrt()
        };
        let along: f64 = self.points.windows(2).map(|p| step(p[0], p[1])).sum();
        let last = match (self.closed, self.points.as_slice()) {
            (true, [first, .., last]) => step(*last, *first),
            _ => 0.0,
        };
        (along + last) / 1000.0
    }
}

/// Отрезок между центрами соседних клеток: столбец и ряд первой и направление ко второй.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Edge {
    y: usize,
    x: usize,
    north: bool,
}

/// Линии, на которых значение равно `level`.
///
/// Квадрат между центрами четырёх клеток пропускается, если хотя бы у одной нет значения,
/// поэтому линия обрывается у моря и закрытых стран. Порядок линий и точек зависит только от поля.
pub fn contour(grid: &Grid, value: impl Fn(CellId) -> Option<f64>, level: f64) -> Vec<Line> {
    let mut next = BTreeMap::new();
    let theatre = grid.theatre();
    let (width, height) = (theatre.width(), theatre.height());
    let row = |y: usize| -> Vec<Option<f64>> {
        (0..width)
            .map(|x| value(theatre.cell(x, y)).map(|c| c - level))
            .collect()
    };
    let mut below = row(0);
    for y in 1..height {
        let above = row(y);
        for x in 1..width {
            let corners = (below[x - 1], below[x], above[x], above[x - 1]);
            if let (Some(sw), Some(se), Some(ne), Some(nw)) = corners {
                square(x - 1, y - 1, [sw, se, ne, nw], &mut next);
            }
        }
        below = above;
    }
    let point = |edge: Edge| {
        let (x, y) = (edge.x, edge.y);
        let other = if edge.north { (x, y + 1) } else { (x + 1, y) };
        let cells = [theatre.cell(x, y), theatre.cell(other.0, other.1)];
        let [a, b] = cells.map(|cell| value(cell).unwrap_or(level) - level);
        let [from, to] = cells.map(|cell| grid.cell_center(cell));
        let share = a / (a - b);
        MapPoint {
            x: from.x + share * (to.x - from.x),
            y: from.y + share * (to.y - from.y),
        }
    };
    join(next, point)
}

/// Отрезки линии внутри квадрата; углы идут против часовой стрелки от юго-западного.
fn square(x: usize, y: usize, corners: [f64; 4], next: &mut BTreeMap<Edge, Edge>) {
    let plus = corners.map(|c| c >= 0.0);
    if plus.iter().all(|p| *p == plus[0]) {
        return;
    }
    // Стороны квадрата: `i` соединяет углы `i` и `i + 1`.
    let sides = [
        (x, y, false),
        (x + 1, y, true),
        (x, y + 1, false),
        (x, y, true),
    ]
    .map(|(x, y, north)| Edge { y, x, north });
    // При обходе против часовой стрелки линия входит в квадрат там, где «плюс» сменяется
    // «минусом», и выходит там, где «минус» сменяется «плюсом»: тогда «плюс» остаётся слева.
    let changes =
        |from: bool| (0..4).filter(move |i| plus[*i] == from && plus[(i + 1) % 4] != from);
    let exits: Vec<usize> = changes(false).collect();
    // Если пересечений четыре, центр квадрата решает, какие углы соединены.
    let joined = corners.iter().sum::<f64>() >= 0.0;
    for enter in changes(true) {
        let nearest = |step: usize| {
            (0..4)
                .map(|n| (enter + n * step) % 4)
                .find(|i| exits.contains(i))
        };
        let exit = if joined { nearest(1) } else { nearest(3) };
        next.insert(sides[enter], sides[exit.expect("выход есть всегда")]);
    }
}

/// Соединяет отрезки: сначала линии с концами, затем кольца.
fn join(mut next: BTreeMap<Edge, Edge>, point: impl Fn(Edge) -> MapPoint) -> Vec<Line> {
    let entered: BTreeSet<Edge> = next.values().copied().collect();
    let starts: Vec<Edge> = next
        .keys()
        .filter(|edge| !entered.contains(edge))
        .copied()
        .collect();
    let mut lines = Vec::new();
    let mut follow = |start: Edge, next: &mut BTreeMap<Edge, Edge>| {
        let mut points: Vec<MapPoint> = vec![point(start)];
        let mut edge = start;
        let mut closed = false;
        while let Some(following) = next.remove(&edge) {
            edge = following;
            if edge == start {
                closed = true;
                break;
            }
            let place = point(edge);
            if points.last() != Some(&place) {
                points.push(place);
            }
        }
        if points.len() > 1 {
            lines.push(Line { points, closed });
        }
    };
    for start in starts {
        follow(start, &mut next);
    }
    while let Some((start, _)) = next.first_key_value() {
        follow(*start, &mut next);
    }
    lines
}
