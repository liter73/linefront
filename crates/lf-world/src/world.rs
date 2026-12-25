use crate::shapes::{Shape, ShapeKind};
use lf_core::date::SimDate;
use lf_core::geo::{GeoPoint, MAX_LINE_SPEED, Side, Theatre};
use lf_core::id::{Id, LinkId, SiteId, SpeedId, StateId, Table};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Радиус участка давления в километрах.
const MAX_RADIUS: f64 = 1000.0;

/// Как страна связана с полем контроля.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Role {
    /// Территория принадлежит стороне.
    Side(Side),
    /// Страна пустила войска стороны: линия может проходить по её границе.
    Access(Side),
    /// Линия сюда не заходит.
    Closed,
}

impl Role {
    /// За какую сторону считается земля страны.
    pub fn side(self) -> Option<Side> {
        match self {
            Self::Side(side) | Self::Access(side) => Some(side),
            Self::Closed => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    pub key: String,
    pub name: String,
    pub role: Role,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SiteKind {
    Settlement,
    Junction,
    Port,
    PowerPlant,
    Industry,
}

/// Объект на карте: город, узел дорог, порт, электростанция, предприятие.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Site {
    pub key: String,
    pub name: String,
    pub kind: SiteKind,
    pub state: StateId,
    pub place: GeoPoint,
    pub people: Option<u32>,
    pub power_mw: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LinkKind {
    Rail,
    Road,
}

/// Участок сети между двумя объектами.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Link {
    pub key: String,
    pub kind: LinkKind,
    pub from: SiteId,
    pub to: SiteId,
    /// Настоящая длина. Линия на карте упрощена и короче.
    pub length_km: f64,
    pub path: Vec<GeoPoint>,
}

/// Участок давления: внутри круга линия движется с заданной скоростью, к краю она плавно
/// падает до нуля. Временный поставщик скорости до расчёта противостояния на этапе 4.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpeedPatch {
    pub key: String,
    pub name: String,
    /// Первый и последний день действия.
    pub from: SimDate,
    pub until: SimDate,
    pub place: GeoPoint,
    pub radius_km: f64,
    /// Положительная скорость двигает линию в пользу стороны «плюс».
    pub km_per_day: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct World {
    pub theatre: Theatre,
    /// Какую долю скорости оставляет линии обычная река.
    pub river_ease: f64,
    pub states: Table<StateId, State>,
    pub sites: Table<SiteId, Site>,
    pub links: Table<LinkId, Link>,
    pub shapes: Vec<Shape>,
    pub speeds: Table<SpeedId, SpeedPatch>,
    /// Средняя высота клетки в метрах, по номеру клетки.
    pub relief: Option<Vec<i16>>,
}

impl World {
    /// Название стороны: имя первой страны, которая её представляет.
    pub fn side_name(&self, side: Side) -> &str {
        let mut states = self.states.iter();
        states
            .find(|(_, state)| state.role == Role::Side(side))
            .map_or("", |(_, state)| &state.name)
    }

    /// Проверяет правила, на которые опирается расчёт. После неё ссылки внутри мира верны.
    pub fn validate(&self) -> Result<(), String> {
        let Theatre {
            tiles_x, tiles_y, ..
        } = self.theatre;
        if !self.theatre.fits() {
            return Err(format!(
                "карта {tiles_x}×{tiles_y} блоков, а нужно от 1 до {} блоков всего",
                Theatre::MAX_TILES
            ));
        }
        if !(self.river_ease > 0.0 && self.river_ease <= 1.0) {
            return Err("river_ease должна быть больше 0 и не больше 1".to_owned());
        }
        for (side, name) in [(Side::Plus, "plus"), (Side::Minus, "minus")] {
            if self.side_name(side).is_empty() {
                return Err(format!("нет страны с ролью {name}"));
            }
        }
        unique("страна", self.states.iter().map(|(_, row)| &row.key))?;
        unique("объект", self.sites.iter().map(|(_, row)| &row.key))?;
        unique("участок сети", self.links.iter().map(|(_, row)| &row.key))?;
        unique(
            "участок давления",
            self.speeds.iter().map(|(_, row)| &row.key),
        )?;

        let state = |id: StateId| id.index() < self.states.len();
        let site = |id: SiteId| id.index() < self.sites.len();
        let known = self.sites.iter().all(|(_, row)| state(row.state))
            && self
                .links
                .iter()
                .all(|(_, row)| site(row.from) && site(row.to))
            && self.shapes.iter().all(|shape| match shape.kind {
                ShapeKind::State(id) | ShapeKind::Region(id) => state(id),
                ShapeKind::Held(_) | ShapeKind::Lake | ShapeKind::River => true,
            });
        if !known {
            return Err("есть ссылка на неизвестную страну или объект".to_owned());
        }
        for (_, patch) in self.speeds.iter() {
            patch
                .check()
                .map_err(|text| format!("«{}»: {text}", patch.key))?;
        }
        let cells = self.theatre.cells();
        if self
            .relief
            .as_ref()
            .is_some_and(|relief| relief.len() != cells)
        {
            return Err("рельеф не совпадает с размером карты".to_owned());
        }
        Ok(())
    }
}

impl SpeedPatch {
    pub(crate) fn check(&self) -> Result<(), String> {
        if self.until < self.from {
            return Err(format!(
                "последний день {} раньше первого {}",
                self.until, self.from
            ));
        }
        if !(self.radius_km > 0.0 && self.radius_km <= MAX_RADIUS) {
            return Err(format!(
                "радиус {} км, а нужен больше 0 и не больше {MAX_RADIUS} км",
                self.radius_km
            ));
        }
        if self.km_per_day.is_nan() || self.km_per_day.abs() > MAX_LINE_SPEED {
            return Err(format!(
                "скорость {} км/день, а должна быть не больше {MAX_LINE_SPEED} км/день",
                self.km_per_day
            ));
        }
        Ok(())
    }
}

fn unique<'a>(what: &str, keys: impl Iterator<Item = &'a String>) -> Result<(), String> {
    let mut seen = BTreeSet::new();
    for key in keys {
        if !seen.insert(key) {
            return Err(format!("{what} «{key}» описан дважды"));
        }
    }
    Ok(())
}
