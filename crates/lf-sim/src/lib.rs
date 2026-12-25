//! Состав мира и дневной шаг.
//!
//! На этапе 1 мир состоит из счетов и потоков между ними. Географии, войск и предприятий ещё нет.

pub mod flow;
pub mod scenario;
mod sim;
mod system;

pub use sim::{InputAction, PlayerInput, SECTIONS, SimError, Simulation};
