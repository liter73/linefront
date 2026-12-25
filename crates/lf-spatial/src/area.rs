//! Площади под контролем сторон.

use crate::threads::map;
use crate::{ControlField, Ground};

/// Территория считается спорной, пока |C| меньше.
pub const CONTESTED: f64 = 0.5;

/// Площадь одной страны, км².
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct StateArea {
    pub plus: f64,
    pub minus: f64,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Areas {
    pub by_state: Vec<StateArea>,
    /// Площадь, где |C| < 0,5. Она входит и в площади стран.
    pub contested: f64,
}

impl Areas {
    pub fn plus(&self) -> f64 {
        self.by_state.iter().map(|state| state.plus).sum()
    }

    pub fn minus(&self) -> f64 {
        self.by_state.iter().map(|state| state.minus).sum()
    }
}

/// Площади открытых клеток по странам. Клетка без страны не учитывается.
pub fn areas(ground: &Ground, field: &ControlField, states: usize) -> Areas {
    let by_tile = map(field.tiles(), |tile| {
        let mut found = Areas {
            by_state: vec![StateArea::default(); states],
            contested: 0.0,
        };
        for (state, c) in ground.open_states(tile).zip(field.tile(tile)) {
            if let Some(state) = state {
                let area = &mut found.by_state[state];
                area.plus += (1.0 + c) / 2.0;
                area.minus += (1.0 - c) / 2.0;
                found.contested += f64::from(u8::from(c.abs() < CONTESTED));
            }
        }
        found
    });
    let mut total = Areas {
        by_state: vec![StateArea::default(); states],
        contested: 0.0,
    };
    for tile in by_tile {
        for (sum, part) in total.by_state.iter_mut().zip(tile.by_state) {
            sum.plus += part.plus;
            sum.minus += part.minus;
        }
        total.contested += tile.contested;
    }
    total
}
