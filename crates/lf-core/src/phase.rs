//! Фазы дня и модули, которые вправе менять книги.
//!
//! Здесь перечислены только реализованные фазы. Полный порядок дня описан в
//! docs/SIMULATION_RULES.md, коды фаз совпадают с ним.

use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Phase {
    Open,
    Logistics,
    Consumption,
    Close,
    // Новые фазы дописываются в конец: номер варианта хранится в файлах. Порядок дня задаёт код.
    Control,
    Reports,
    Decisions,
    Effect,
    Planning,
    State,
}

impl Phase {
    pub fn code(self) -> u8 {
        match self {
            Self::Open => 0,
            Self::Reports => 5,
            Self::Decisions => 10,
            Self::Effect => 15,
            Self::Planning => 25,
            Self::Logistics => 30,
            Self::Consumption => 40,
            Self::State => 45,
            Self::Control => 55,
            Self::Close => 90,
        }
    }
}

impl fmt::Display for Phase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "P{:02}", self.code())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Module {
    Core,
    /// Войска и штабы.
    Military,
}
