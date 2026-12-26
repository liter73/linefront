//! Распоряжения штабов: слова, которыми о них говорят журнал, сценарий и войска. Кто и когда вправе
//! приказывать, решает `lf-military`.

use crate::date::SimDate;
use crate::id::{EquipmentId, FormationId, PersonClassId};
use serde::{Deserialize, Serialize};
use std::fmt;

/// То, что положено по штату: люди одной категории или машины одного класса.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Item {
    People(PersonClassId),
    Equipment(EquipmentId),
}

/// Что штаб может приказать. Сценарий перечисляет для каждого вида штаба, что ему разрешено.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrderKind {
    /// Пополнить людьми и техникой из резерва.
    Replenish,
    /// Отдать часть людей или техники соседу.
    HandOver,
    /// Вывести на восстановление.
    Restore,
    /// Снабжать раньше остальных.
    Priority,
    /// Переподчинить.
    Reassign,
    /// Сформировать новое подразделение.
    Form,
    Disband,
    /// Временно объединить под одним штабом.
    Group,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandKind {
    /// Постоянное: чьё это подразделение.
    Administrative,
    /// Кто руководит сейчас.
    Operational,
    /// Кто снабжает, если не постоянный вышестоящий.
    Support,
    /// Группа на срок.
    Temporary,
}

impl CommandKind {
    pub const ALL: [Self; 4] = [
        Self::Administrative,
        Self::Operational,
        Self::Support,
        Self::Temporary,
    ];
}

impl fmt::Display for CommandKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Administrative => "административный",
            Self::Operational => "оперативный",
            Self::Support => "обеспечивающий",
            Self::Temporary => "временный",
        })
    }
}

/// Что приказано. Исполняет тот, кому распоряжение отправлено.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Order {
    /// Принять людей и технику из резерва штаба.
    Replenish {
        items: Vec<(Item, i64)>,
    },
    HandOver {
        to: FormationId,
        items: Vec<(Item, i64)>,
    },
    Restore,
    Priority,
    Reassign {
        kind: CommandKind,
        senior: FormationId,
    },
    /// Принять под своё начало новое подразделение и собрать его.
    Form {
        formation: FormationId,
    },
    /// Сдать всё, что есть, другому подразделению и прекратить существование.
    Disband {
        into: FormationId,
    },
    /// Временно возглавить подразделения. `until` — первый день, когда группы уже нет.
    Group {
        members: Vec<FormationId>,
        until: SimDate,
    },
}

impl Order {
    pub fn kind(&self) -> OrderKind {
        match self {
            Self::Replenish { .. } => OrderKind::Replenish,
            Self::HandOver { .. } => OrderKind::HandOver,
            Self::Restore => OrderKind::Restore,
            Self::Priority => OrderKind::Priority,
            Self::Reassign { .. } => OrderKind::Reassign,
            Self::Form { .. } => OrderKind::Form,
            Self::Disband { .. } => OrderKind::Disband,
            Self::Group { .. } => OrderKind::Group,
        }
    }

    /// Кого сколько передать.
    pub fn items(&self) -> &[(Item, i64)] {
        match self {
            Self::Replenish { items } | Self::HandOver { items, .. } => items,
            _ => &[],
        }
    }

    pub fn amount(&self, item: Item) -> i64 {
        let mut items = self.items().iter();
        items
            .find(|(other, _)| *other == item)
            .map_or(0, |(_, amount)| *amount)
    }

    /// Подразделения, которых распоряжение касается, кроме исполнителя.
    pub fn others(&self) -> &[FormationId] {
        match self {
            Self::HandOver { to: id, .. }
            | Self::Reassign { senior: id, .. }
            | Self::Form { formation: id }
            | Self::Disband { into: id } => std::slice::from_ref(id),
            Self::Group { members, .. } => members,
            Self::Replenish { .. } | Self::Restore | Self::Priority => &[],
        }
    }
}

/// Почему распоряжение нельзя исполнить.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Refusal {
    /// Штаб больше не командует этим подразделением.
    NotMyHeadquarters,
    /// Отдавать нечего: резерв пуст.
    NothingInReserve,
    /// Самому не хватает.
    TooWeakMyself,
    /// Приказанное уже есть: мест нет, силы восстановлены, запасы полны.
    NotNeeded,
    /// Кого-то из участников уже нет.
    Disbanded,
    /// Подчинение так не устроено.
    NotAllowed,
}

/// Ответ исполнителя.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Verdict {
    Accepted,
    /// Исполнит только часть.
    InPart,
    Refused(Refusal),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Outcome {
    Done,
    /// Сделано меньше, чем приказано.
    InPart,
    /// Прервано: исполнителя расформировали или переподчинили, а груз принять некому.
    Cancelled,
}
