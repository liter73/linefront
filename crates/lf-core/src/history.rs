//! Что шаг симуляции отдаёт хранилищу. Хранилище не знает содержания разделов.

use crate::condition::{Factor, Term};
use crate::date::SimDate;
use crate::journal::{Episode, Event, Subject};
use crate::picture::Frame;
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
    /// Сколько поток недодал против плана. Обычно ноль, поэтому хранится дешевле самого плана.
    Short,
    /// Площадь страны под контролем стороны «плюс», тысячные км².
    AreaPlus,
    /// Площадь страны под контролем стороны «минус», тысячные км².
    AreaMinus,
    /// Площадь спорной зоны, тысячные км².
    Contested,
    /// Прирост площади стороны «плюс» за день от одного источника, тысячные км².
    Gain,
    /// Кто контролирует объект: 2 и −2 — сторона «плюс» и «минус», 1 и −1 — объект спорный, а
    /// последним его держала сторона «плюс» или «минус».
    Control,
    /// Способность подразделения, миллионные доли от полностью готового.
    Ability,
    /// Множитель способности, миллионные доли.
    Factor(Factor),
    /// На сколько множитель изменило за день одно слагаемое, миллионные доли.
    Term(Term),
    /// Участие подразделения в боевых действиях, миллионные доли.
    Activity,
    /// Главное дело подразделения: номер в `Focus::ALL`.
    Focus,
    /// Сколько людей пришло в подразделение за день.
    Arrived,
    /// Сколько товара подразделение получило за день от того, кто его снабжает.
    Received,
    /// Сколько товара подразделение израсходовало за день.
    Used,
    /// Чем подразделение занято: номер в `lf_military::org::Status`.
    Status,
    /// Какую часть дневной работы штаб не сделал, миллионные доли.
    Overload,
    /// Сколько дней самой старой сводке, по которой штаб судит о подчинённых.
    ReportAge,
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
    /// Значения рядов в порядке, который симуляция объявила при создании. Ряды, которые
    /// появились позже, стоят за ними в порядке появления.
    pub row: Vec<i64>,
    /// Ряды, которые начинаются в этот день. Их значения стоят в конце `row`.
    pub added: Vec<SeriesKey>,
    /// Как за день изменилась картина поля. Нет у мира без карты.
    pub frame: Option<Frame>,
}

/// Один хеш мира из хешей всех разделов.
pub fn combined_hash(hashes: &[(String, Hash)]) -> Hash {
    let mut hasher = blake3::Hasher::new();
    for (name, hash) in hashes {
        hasher.update(&(name.len() as u64).to_le_bytes());
        hasher.update(name.as_bytes());
        hasher.update(hash);
    }
    *hasher.finalize().as_bytes()
}
