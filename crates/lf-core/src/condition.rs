//! Состояние подразделения: из чего складывается способность и чем оно занято.

use serde::{Deserialize, Serialize};

/// Множитель способности. Значение каждого лежит от 0 до 1, больше значит лучше.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Factor {
    /// Доля занятых мест по штату.
    People,
    /// Доля исправной штатной техники с учётом важности классов.
    Equipment,
    /// Какую часть нужных припасов подразделение получало в последние недели.
    Supply,
    Training,
    Cohesion,
    /// Единица минус усталость.
    Freshness,
}

impl Factor {
    pub const ALL: [Self; 6] = [
        Self::People,
        Self::Equipment,
        Self::Supply,
        Self::Training,
        Self::Cohesion,
        Self::Freshness,
    ];
}

/// Слагаемое, из-за которого множитель изменился за день.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Term {
    /// Подготовка: пришли и ушли люди с другой подготовкой.
    TrainingPeople,
    TrainingStudy,
    /// Организованность: новички ещё не сработались с остальными.
    CohesionPeople,
    CohesionBond,
    /// Бодрость: участие утомляет, отдых восстанавливает.
    Strain,
    Rest,
}

impl Term {
    pub const ALL: [Self; 6] = [
        Self::TrainingPeople,
        Self::TrainingStudy,
        Self::CohesionPeople,
        Self::CohesionBond,
        Self::Strain,
        Self::Rest,
    ];

    /// Какой множитель меняет это слагаемое.
    pub fn factor(self) -> Factor {
        match self {
            Self::TrainingPeople | Self::TrainingStudy => Factor::Training,
            Self::CohesionPeople | Self::CohesionBond => Factor::Cohesion,
            Self::Strain | Self::Rest => Factor::Freshness,
        }
    }
}

/// Чем подразделение занято прежде всего.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Serialize, Deserialize)]
pub enum Focus {
    #[default]
    Study,
    Repair,
    Rest,
}

impl Focus {
    pub const ALL: [Self; 3] = [Self::Study, Self::Repair, Self::Rest];
}
