//! Чтение мира для экранов и отчётов. Ничего не меняет: причины берутся из журнала, который
//! симуляция записала в момент расчёта.

mod explain;
pub mod forces;
pub mod front;
pub mod orders;
pub mod view;

pub use explain::{
    AbilityChange, CauseNode, ExplainError, Explanation, Node, Part, Source, explain, explain_unit,
};

use lf_core::date::SimDate;
use lf_store::{SaveFile, StoreError};

/// За эту дату в файле ничего нет.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("за {date} данных нет, в файле дни с {first} по {last}")]
pub struct NoData {
    pub date: SimDate,
    pub first: SimDate,
    pub last: SimDate,
}

fn known<E: From<NoData> + From<StoreError>>(file: &SaveFile, date: SimDate) -> Result<(), E> {
    let (first, last) = (file.start()?, file.date());
    if (first..=last).contains(&date) {
        Ok(())
    } else {
        Err(NoData { date, first, last }.into())
    }
}
