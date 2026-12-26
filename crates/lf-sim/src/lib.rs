//! Состав мира и дневной шаг.
//!
//! Мир состоит из счетов с потоками между ними, карты с линией фронта и войск. Предприятий ещё нет.

pub mod flow;
pub mod scenario;
mod sim;
mod space;
mod system;

pub use sim::{DayError, InputAction, PlayerInput, SECTIONS, SimError, Simulation};
pub use space::{Coverage, Space, SpaceError};
