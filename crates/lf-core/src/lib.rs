//! Основа симуляции: числа, даты, ID, случайные потоки, книги балансов и журнал причин.
//!
//! Крейт не знает ни об одной предметной системе и не обращается к файлам и часам.

pub mod book;
pub mod date;
pub mod history;
pub mod id;
pub mod journal;
pub mod num;
pub mod phase;
pub mod rng;
