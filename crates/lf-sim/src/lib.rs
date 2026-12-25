//! Состав мира и дневной шаг.
//!
//! Мир состоит из счетов с потоками между ними и карты с линией фронта. Войск и предприятий
//! ещё нет.

pub mod flow;
pub mod scenario;
mod sim;
mod space;
mod system;

pub use sim::{DayError, InputAction, PlayerInput, SECTIONS, SimError, Simulation};
pub use space::{Coverage, Space, SpaceError};
