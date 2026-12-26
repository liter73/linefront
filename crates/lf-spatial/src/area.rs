//! Площади под контролем сторон.

use crate::field::W;
use crate::ground::Shared;
use crate::threads::map;
use crate::{ControlField, Grid, Ground, opening};
use lf_core::geo::{CellId, MapPoint, Side};
use lf_core::id::Id;

/// Территория считается спорной, пока |C| меньше.
pub const CONTESTED: f64 = 0.5;

/// Площадь одной страны по обе стороны линии фронта, км².
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct StateArea {
    pub plus: f64,
    pub minus: f64,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Areas {
    /// По линии C = 0. Для этих чисел ширина спорной зоны не важна: граница, у которой никто не
    /// воюет, не отнимает у страны ни километра.
    pub by_state: Vec<StateArea>,
    /// Площадь, где |C| < 0,5.
    pub contested: f64,
    /// Площадь стороны «плюс» с весом (1 + C) / 2. Её изменение равно сумме вкладов скорости.
    pub weighted_plus: f64,
}

/// Площади открытых клеток. Клетка без страны не учитывается.
pub fn areas(ground: &Ground, field: &ControlField, states: usize) -> Areas {
    let empty = || Areas {
        by_state: vec![StateArea::default(); states],
        contested: 0.0,
        weighted_plus: 0.0,
    };
    let by_tile = map(field.tiles(), |tile| {
        let mut found = empty();
        for (state, c) in ground.open_states(tile).zip(field.tile(tile)) {
            if let Some(state) = state {
                let plus = share(*c);
                found.by_state[state].plus += plus;
                found.by_state[state].minus += 1.0 - plus;
                found.contested += f64::from(u8::from(c.abs() < CONTESTED));
                found.weighted_plus += (1.0 + c) / 2.0;
            }
        }
        found
    });
    let mut total = empty();
    for tile in by_tile {
        for (sum, part) in total.by_state.iter_mut().zip(tile.by_state) {
            sum.plus += part.plus;
            sum.minus += part.minus;
        }
        total.contested += tile.contested;
        total.weighted_plus += tile.weighted_plus;
    }
    // Клетка на границе посчитана за одну страну. Теперь она делится: каждая сторона сначала
    // держит землю своей страны и только потом чужую.
    for shared in &ground.shared {
        let plus = share(field.at(shared.cell));
        if let Some(state) = ground.state(shared.cell) {
            let whole = &mut total.by_state[state.index()];
            whole.plus -= plus;
            whole.minus -= 1.0 - plus;
        }
        let [ours, theirs] = shared.states.map(Id::index);
        total.by_state[ours].plus += plus.min(shared.plus);
        total.by_state[ours].minus += (shared.plus - plus).max(0.0);
        total.by_state[theirs].plus += (plus - shared.plus).max(0.0);
        total.by_state[theirs].minus += 1.0 - plus.max(shared.plus);
    }
    total
}

/// Делит клетки на границе стран разных сторон так, как их режет сама граница.
///
/// Без этого клетка целиком числилась бы за одной страной, и вдоль мирной границы каждая сторона
/// «держала» бы узкую полосу чужой земли. `sides` и `outlines` описывают страны без занятых
/// территорий.
pub fn split_border(
    grid: &Grid,
    ground: &mut Ground,
    sides: &[Option<Side>],
    outlines: &[Vec<MapPoint>],
) {
    let home = opening(grid, ground, sides, outlines);
    let theatre = grid.theatre();
    let mut shared = Vec::new();
    for cell in (0..grid.cells()).map(CellId::from_index) {
        let plus = share(home.at(cell));
        let whole = plus == 0.0 || plus == 1.0;
        let (Some(side), Some(state), false) = (sides[cell.index()], ground.state(cell), whole)
        else {
            continue;
        };
        // Ближайшая клетка другой стороны лежит рядом: граница проходит ближе полукилометра.
        let (x, y) = theatre.place(cell);
        let neighbours = (-1..=1).flat_map(|dy| (-1..=1).map(move |dx| (dx, dy)));
        let across = neighbours.filter_map(|(dx, dy): (isize, isize)| {
            let (x, y) = (x.checked_add_signed(dx)?, y.checked_add_signed(dy)?);
            if x >= theatre.width() || y >= theatre.height() {
                return None;
            }
            let next = theatre.cell(x, y);
            let other = sides[next.index()].is_some_and(|other| other != side);
            Some((dx.abs() + dy.abs(), ground.state(next).filter(|_| other)?))
        });
        if let Some((_, other)) = across.min_by_key(|(far, _)| *far) {
            let states = match side {
                Side::Plus => [state, other],
                Side::Minus => [other, state],
            };
            shared.push(Shared { cell, plus, states });
        }
    }
    ground.shared = shared;
}

/// Какая часть клетки лежит на стороне «плюс» от линии. Расстояние от центра клетки до линии
/// известно по значению поля.
fn share(c: f64) -> f64 {
    // Дальше полукилометра от линии клетка целиком на одной стороне: tanh(0,5 / 3) = 0,165.
    if c.abs() > 0.17 {
        return if c > 0.0 { 1.0 } else { 0.0 };
    }
    (0.5 + W * libm::atanh(c)).clamp(0.0, 1.0)
}
