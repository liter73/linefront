//! Основа симуляции: числа, даты, ID, случайные потоки, книги балансов, журнал причин
//! и координаты.
//!
//! Крейт не знает ни об одной предметной системе и не обращается к файлам и часам.

pub mod book;
pub mod condition;
pub mod date;
pub mod directive;
pub mod geo;
pub mod history;
pub mod id;
pub mod journal;
pub mod num;
pub mod phase;
pub mod picture;
pub mod rng;
