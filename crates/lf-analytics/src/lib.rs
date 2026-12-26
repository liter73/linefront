//! Чтение мира для экранов и отчётов. Ничего не рассчитывает и не меняет: причины берутся из
//! журнала, который симуляция записала в момент расчёта.

mod explain;
pub mod front;
pub mod view;

pub use explain::{CauseNode, ExplainError, Explanation, Node, Part, explain};
