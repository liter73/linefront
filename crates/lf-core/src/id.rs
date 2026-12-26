//! Типизированные ID и плотная таблица. ID выдаются по порядку и не используются повторно.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::marker::PhantomData;

pub trait Id: Copy + Ord + fmt::Debug + Send + Sync {
    fn from_index(index: usize) -> Self;
    fn index(self) -> usize;
}

macro_rules! define_id {
    ($($(#[$doc:meta])* $name:ident),+ $(,)?) => {$(
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub u32);

        impl Id for $name {
            fn from_index(index: usize) -> Self {
                Self(u32::try_from(index).expect("ID не помещается в u32"))
            }

            fn index(self) -> usize {
                self.0 as usize
            }
        }
    )+};
}

define_id!(
    GoodId,
    CurrencyId,
    PersonClassId,
    StockAccountId,
    MoneyAccountId,
    PeopleAccountId,
    /// Номер потока внутри своей книги.
    FlowId,
    EventId,
    EpisodeId,
    /// Номер действия игрока.
    InputId,
    StateId,
    SiteId,
    LinkId,
    /// Источник скорости линии фронта.
    SpeedId,
    /// Подразделение: от округа до бригады.
    FormationId,
    /// Вид организации: какой это уровень и что его штаб вправе решать.
    OrgTypeId,
    /// Штат: сколько людей и техники положено подразделению.
    EstablishmentId,
    /// Класс техники.
    EquipmentId,
    /// Распоряжение штаба.
    DirectiveId,
);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Table<I, T> {
    rows: Vec<T>,
    #[serde(skip)]
    marker: PhantomData<fn(I)>,
}

impl<I, T> Default for Table<I, T> {
    fn default() -> Self {
        Self {
            rows: Vec::new(),
            marker: PhantomData,
        }
    }
}

impl<I: Id, T> Table<I, T> {
    pub fn push(&mut self, row: T) -> I {
        let id = I::from_index(self.rows.len());
        self.rows.push(row);
        id
    }

    pub fn get(&self, id: I) -> Option<&T> {
        self.rows.get(id.index())
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// Все строки по порядку номеров.
    pub fn rows(&self) -> &[T] {
        &self.rows
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (I, &T)> {
        self.rows
            .iter()
            .enumerate()
            .map(|(index, row)| (I::from_index(index), row))
    }
}

impl<I: Id, T> std::ops::Index<I> for Table<I, T> {
    type Output = T;

    fn index(&self, id: I) -> &T {
        &self.rows[id.index()]
    }
}

impl<I: Id, T> std::ops::IndexMut<I> for Table<I, T> {
    fn index_mut(&mut self, id: I) -> &mut T {
        &mut self.rows[id.index()]
    }
}

impl<I: Id, T> FromIterator<T> for Table<I, T> {
    fn from_iter<It: IntoIterator<Item = T>>(iter: It) -> Self {
        Self {
            rows: iter.into_iter().collect(),
            marker: PhantomData,
        }
    }
}

/// Строки одинаковой длины, по одной на сущность. Все значения лежат в памяти подряд.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rows<I, T> {
    width: usize,
    cells: Vec<T>,
    marker: PhantomData<fn(I)>,
}

impl<I, T> Default for Rows<I, T> {
    fn default() -> Self {
        Self {
            width: 0,
            cells: Vec::new(),
            marker: PhantomData,
        }
    }
}

impl<I: Id, T: Clone + Default> Rows<I, T> {
    pub fn new(rows: usize, width: usize) -> Self {
        Self {
            width,
            cells: vec![T::default(); rows * width],
            marker: PhantomData,
        }
    }
}

impl<I: Id, T> std::ops::Index<I> for Rows<I, T> {
    type Output = [T];

    fn index(&self, id: I) -> &[T] {
        &self.cells[id.index() * self.width..][..self.width]
    }
}

impl<I: Id, T> std::ops::IndexMut<I> for Rows<I, T> {
    fn index_mut(&mut self, id: I) -> &mut [T] {
        &mut self.cells[id.index() * self.width..][..self.width]
    }
}
