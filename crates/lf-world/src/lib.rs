//! Описание мира: страны, объекты, сеть дорог, фигуры карты и участки давления.
//!
//! Здесь только то, что задано сценарием. Кто контролирует объект и как движется линия, крейт
//! не знает. Чтение таблиц сценария живёт здесь же, потому что им пользуются все его части.

mod read;
mod relief;
mod shapes;
pub mod table;
mod world;

pub use read::{StateEntry, TheatreEntry};
pub use shapes::{Shape, ShapeKind};
pub use world::{Link, LinkKind, Role, Site, SiteKind, SpeedPatch, State, World};
