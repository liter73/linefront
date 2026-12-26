//! Сценарии, вложенные в программу.

use lf_core::date::SimDate;
use lf_sim::scenario::Files;
use serde::Serialize;

type Embedded = (&'static str, &'static [(&'static str, &'static [u8])]);

/// Ключ сценария и его файлы. Список составляет `build.rs`.
const ALL: &[Embedded] = include!(concat!(env!("OUT_DIR"), "/scenarios.rs"));

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ScenarioInfo {
    pub key: &'static str,
    pub name: String,
    pub start: SimDate,
}

/// Главное о каждом сценарии, без чтения всей карты.
pub fn list() -> Vec<ScenarioInfo> {
    let info = |(key, files): &Embedded| {
        let (_, main) = files.iter().find(|(name, _)| *name == "scenario.toml")?;
        let main: toml::Table = std::str::from_utf8(main).ok()?.parse().ok()?;
        let text = |key: &str| main.get(key)?.as_str();
        Some(ScenarioInfo {
            key,
            name: text("name")?.to_owned(),
            start: SimDate::parse(text("start")?).ok()?,
        })
    };
    ALL.iter().filter_map(info).collect()
}

pub fn files(key: &str) -> Option<Files> {
    let (_, files) = ALL.iter().find(|(known, _)| *known == key)?;
    let files = files.iter();
    Some(
        files
            .map(|(name, bytes)| ((*name).to_owned(), bytes.to_vec()))
            .collect(),
    )
}
