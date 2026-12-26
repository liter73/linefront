//! Местность: где поле считается и насколько легко там двигаться.

use lf_core::geo::{CellId, TILE_CELLS};
use lf_core::id::{Id, StateId};

const NO_STATE: u16 = u16::MAX;

/// Клетка, которую граница делит между странами разных сторон.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Shared {
    pub cell: CellId,
    /// Какая доля клетки принадлежит стране стороны «плюс».
    pub plus: f64,
    /// Страна стороны «плюс» и страна стороны «минус».
    pub states: [StateId; 2],
}

#[derive(Debug, Clone, PartialEq)]
pub struct Ground {
    open: Vec<bool>,
    state: Vec<u16>,
    ease: Vec<f32>,
    pub(crate) shared: Vec<Shared>,
}

impl Ground {
    /// Местность, где все клетки закрыты.
    pub fn closed(cells: usize) -> Self {
        Self {
            open: vec![false; cells],
            state: vec![NO_STATE; cells],
            ease: vec![1.0; cells],
            shared: Vec::new(),
        }
    }

    pub fn open(&mut self, cell: CellId, state: Option<StateId>) {
        self.open[cell.index()] = true;
        self.state[cell.index()] = state.map_or(NO_STATE, |id| {
            u16::try_from(id.0).expect("стран меньше 65 535")
        });
    }

    /// Закрывает клетку для поля. Страна, которой она принадлежит, остаётся известной.
    pub fn close(&mut self, cell: CellId) {
        self.open[cell.index()] = false;
    }

    /// Проходимость: доля скорости, которую клетка оставляет линии, от 0 до 1.
    pub fn set_ease(&mut self, cell: CellId, ease: f64) {
        self.ease[cell.index()] = ease as f32;
    }

    pub fn is_open(&self, cell: CellId) -> bool {
        self.open[cell.index()]
    }

    pub fn state(&self, cell: CellId) -> Option<StateId> {
        let state = self.state[cell.index()];
        (state != NO_STATE).then_some(StateId(u32::from(state)))
    }

    pub fn ease(&self, cell: CellId) -> f64 {
        f64::from(self.ease[cell.index()])
    }

    /// Открытость клеток одного блока.
    pub(crate) fn open_tile(&self, tile: usize) -> &[bool] {
        &self.open[tile * TILE_CELLS..(tile + 1) * TILE_CELLS]
    }

    /// Номера стран в открытых клетках блока. У закрытой клетки и клетки без страны номера нет.
    pub(crate) fn open_states(&self, tile: usize) -> impl Iterator<Item = Option<usize>> {
        let states = &self.state[tile * TILE_CELLS..(tile + 1) * TILE_CELLS];
        self.open_tile(tile)
            .iter()
            .zip(states)
            .map(|(open, state)| (*open && *state != NO_STATE).then_some(usize::from(*state)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_are_closed_until_opened() {
        let mut ground = Ground::closed(3);
        let (first, second, third) = (CellId(0), CellId(1), CellId(2));
        assert!(!ground.is_open(first));
        assert_eq!((ground.state(first), ground.ease(first)), (None, 1.0));

        ground.open(second, Some(StateId(7)));
        ground.set_ease(second, 0.25);
        ground.open(third, None);
        assert!(ground.is_open(second) && ground.is_open(third) && !ground.is_open(first));
        assert_eq!(
            (ground.state(second), ground.ease(second)),
            (Some(StateId(7)), 0.25)
        );
        assert_eq!(ground.state(third), None);

        // Озеро закрывает клетку, но страна у неё остаётся.
        ground.close(second);
        assert!(!ground.is_open(second));
        assert_eq!(ground.state(second), Some(StateId(7)));
    }
}
