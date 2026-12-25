//! Файл сохранения `.linefront`: снимки, история и ряды в одной базе SQLite.
//!
//! Хранилище не знает, что лежит внутри разделов. Всё, что накоплено с прошлого контрольного
//! состояния, записывается одной транзакцией, поэтому прерванный запуск не портит файл.

mod file;
mod frames;
mod migrate;
mod series;

pub use file::{NewSave, SaveFile, Snapshot};
pub use migrate::{Migrations, Upgrade};

use lf_core::date::SimDate;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("файл «{0}» не найден")]
    NotFound(String),
    #[error("файл «{0}» уже существует")]
    Exists(String),
    #[error("«{0}» не является сохранением linefront")]
    NotASave(String),
    #[error(
        "{what} имеет версию {found}, а эта программа понимает только {supported}. \
         Обновите linefront"
    )]
    TooNew {
        what: String,
        found: u32,
        supported: u32,
    },
    #[error("файл повреждён: {0}")]
    Corrupt(String),
    #[error("переход раздела «{section}» с версии {from} не удался: {message}")]
    Upgrade {
        section: String,
        from: u32,
        message: String,
    },
    #[error("файл изменила другая программа: в нём {found}, а ожидалось {expected}")]
    ChangedOutside { found: SimDate, expected: SimDate },
    #[error("карта за {0} не от этого мира")]
    WrongMap(SimDate),
    #[error("ошибка базы данных: {0}")]
    Sqlite(rusqlite::Error),
    #[error("{0}")]
    Io(#[from] std::io::Error),
}

impl From<rusqlite::Error> for StoreError {
    fn from(error: rusqlite::Error) -> Self {
        use rusqlite::ErrorCode;
        match error.sqlite_error_code() {
            Some(ErrorCode::DatabaseCorrupt) => Self::Corrupt(error.to_string()),
            _ => Self::Sqlite(error),
        }
    }
}
