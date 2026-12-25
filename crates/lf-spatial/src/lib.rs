//! Пространство: сетка театра и поле контроля.
//!
//! Крейт не знает, чьи силы двигают линию и какие страны лежат на карте. Он получает
//! скорость и местность по клеткам и возвращает поле.

mod field;
mod grid;
mod ground;
mod speed;

pub use field::{ControlField, FieldDay, FieldError};
pub use grid::Grid;
pub use ground::Ground;
pub use speed::{SpeedMap, UsedSpeed};
