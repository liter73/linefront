//! Кто контролирует объект: город, узел, порт.

use lf_core::date::SimDate;
use lf_core::geo::Side;
use serde::{Deserialize, Serialize};

/// Сторона получает объект, когда контроль в её пользу больше.
const TAKEN: f64 = 0.6;
/// Владелец теряет уверенный контроль, когда поле в его пользу меньше.
const LOST: f64 = 0.2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiteControl {
    /// Владелец, а у спорного объекта последний владелец.
    pub holder: Side,
    pub contested: bool,
    /// Дата последней перемены.
    pub since: SimDate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SiteChange {
    Contested,
    Taken(Side),
}

impl SiteControl {
    pub fn new(holder: Side, since: SimDate) -> Self {
        Self {
            holder,
            contested: false,
            since,
        }
    }

    /// Обновляет статус по значению поля в клетке объекта.
    ///
    /// Между порогами ничего не меняется, поэтому небольшие колебания линии не переключают
    /// владельца каждый день.
    pub fn update(&mut self, c: f64, date: SimDate) -> Option<SiteChange> {
        let side = if c > 0.0 { Side::Plus } else { Side::Minus };
        let change = if c.abs() > TAKEN && (self.contested || side != self.holder) {
            SiteChange::Taken(side)
        } else if !self.contested && c * self.holder.sign() < LOST {
            SiteChange::Contested
        } else {
            return None;
        };
        self.contested = change == SiteChange::Contested;
        if let SiteChange::Taken(side) = change {
            self.holder = side;
        }
        self.since = date;
        Some(change)
    }
}
