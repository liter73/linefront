//! Площади под контролем сторон.

use crate::field::W;
use crate::threads::map;
use crate::{ControlField, Ground};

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
    total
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
