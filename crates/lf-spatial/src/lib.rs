//! Пространство: сетка театра и поле контроля.
//!
//! Крейт не знает, чьи силы двигают линию и какие страны лежат на карте. Он получает
//! скорость и местность по клеткам и возвращает поле.

mod area;
mod field;
mod front;
mod grid;
mod ground;
mod opening;
mod raster;
mod sites;
mod speed;
mod threads;

pub use area::{Areas, StateArea, areas, split_border};
pub use field::{ControlField, FieldDay, FieldError};
pub use front::{Line, contour};
pub use grid::Grid;
pub use ground::Ground;
pub use opening::opening;
pub use raster::{distance, fill, trace};
pub use sites::{SiteChange, SiteControl};
pub use speed::{SpeedMap, UsedSpeed};
