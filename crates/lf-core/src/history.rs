//! Что шаг симуляции отдаёт хранилищу. Хранилище не знает содержания разделов.

use crate::date::SimDate;
use crate::journal::{Episode, Event, Subject};
use serde::{Deserialize, Serialize};

pub type Hash = [u8; 32];

/// Состояние одного модуля в двоичном виде.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    pub name: String,
    pub version: u32,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Metric {
    /// Остаток на конец дня.
    Balance,
    /// Сколько поток передал за день.
    Done,
    /// Сколько поток должен был передать.
    Planned,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SeriesKey {
    pub subject: Subject,
    pub metric: Metric,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DayRecord {
    pub date: SimDate,
    /// Хеш состояния каждого модуля на конец дня.
    pub hashes: Vec<(String, Hash)>,
    pub events: Vec<Event>,
    pub closed: Vec<Episode>,
    /// Значения рядов в порядке, который симуляция объявила при создании.
    pub row: Vec<i64>,
}
