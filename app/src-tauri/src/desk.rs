//! Работа с мирами по просьбам окна: список, создание, просмотр дня, счёт дней.
//!
//! Окно считает мир короткими кусками и само решает, просить ли следующий. Поэтому остановка,
//! ход счёта и просмотр посчитанного не требуют ни фоновой нити, ни сообщений из программы.

use crate::scenarios;
use lf_analytics::front::FrontError;
use lf_analytics::view;
use lf_core::date::SimDate;
use lf_session::{Session, SessionError};
use lf_store::{SaveFile, StoreError};
use serde::{Deserialize, Serialize};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant, UNIX_EPOCH};

const EXTENSION: &str = "linefront";
/// Столько длится один кусок счёта: окно успевает показать ход и заметить остановку.
const PIECE: Duration = Duration::from_millis(150);

#[derive(Debug, thiserror::Error)]
pub enum DeskError {
    #[error(transparent)]
    Session(#[from] SessionError),
    #[error(transparent)]
    Front(#[from] FrontError),
    #[error("мир не открыт")]
    Nothing,
    #[error("в программе нет сценария «{0}»")]
    NoScenario(String),
    #[error("папка с мирами «{path}» недоступна: {source}")]
    Folder {
        path: String,
        source: std::io::Error,
    },
    #[error(
        "в расчёте произошла ошибка программы. Мир закрыт, дни до последнего показанного \
         записаны в файл"
    )]
    Broken,
}

impl From<StoreError> for DeskError {
    fn from(error: StoreError) -> Self {
        Self::Session(error.into())
    }
}

/// Просьба окна. Даты передаются числом дней от 1 января 1970 года.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "command", rename_all = "camelCase")]
pub enum Request {
    Scenarios,
    Worlds,
    Create {
        scenario: String,
    },
    Open {
        path: PathBuf,
    },
    /// Закрывает мир: Windows не даёт удалить или перенести открытый файл.
    Close,
    BaseMap,
    /// Высота клеток: по два байта, младший первым. Пусто, если рельефа нет.
    Relief,
    /// Длина описания четырьмя байтами, описание [`view::DayView`] и байты поля.
    Day {
        date: SimDate,
        since: SimDate,
    },
    History {
        from: SimDate,
        to: SimDate,
    },
    /// Считает дни до `until`, но не дольше одного куска. Отвечает последним посчитанным днём.
    Advance {
        until: SimDate,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WorldInfo {
    pub path: PathBuf,
    pub name: String,
    pub first: SimDate,
    pub last: SimDate,
}

/// Строка списка миров.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SavedWorld {
    pub path: PathBuf,
    pub name: String,
    /// Последний посчитанный день. Нет, если файл не читается.
    pub last: Option<SimDate>,
    pub problem: Option<String>,
    /// Когда файл изменён, секунды от 1 января 1970 года.
    pub changed: u64,
}

pub struct Desk {
    folder: PathBuf,
    open: Mutex<Option<Session>>,
}

impl Desk {
    pub fn new(folder: PathBuf) -> Self {
        Self {
            folder,
            open: Mutex::new(None),
        }
    }

    /// Папка с мирами. Создаётся, если её ещё нет.
    pub fn folder(&self) -> Result<&Path, DeskError> {
        std::fs::create_dir_all(&self.folder).map_err(|source| self.unavailable(source))?;
        Ok(&self.folder)
    }

    fn unavailable(&self, source: std::io::Error) -> DeskError {
        DeskError::Folder {
            path: self.folder.display().to_string(),
            source,
        }
    }

    /// Выполняет просьбу. Ответ записан в JSON, кроме `Relief` и `Day`.
    pub fn answer(&self, request: Request) -> Result<Vec<u8>, DeskError> {
        self.guard(|| self.perform(request))
    }

    /// Превращает ошибку программы в обычный отказ: иначе окно ждало бы ответа вечно.
    fn guard<T>(&self, work: impl FnOnce() -> Result<T, DeskError>) -> Result<T, DeskError> {
        catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|_| {
            *self.open.lock().unwrap_or_else(PoisonError::into_inner) = None;
            self.open.clear_poison();
            Err(DeskError::Broken)
        })
    }

    fn perform(&self, request: Request) -> Result<Vec<u8>, DeskError> {
        Ok(match request {
            Request::Scenarios => json(&scenarios::list()),
            Request::Worlds => json(&self.worlds()?),
            Request::Create { scenario } => json(&self.create(&scenario)?),
            Request::Open { path } => json(&self.open(path)?),
            Request::Close => {
                *self.open.lock().expect("ошибка счёта закрывает мир") = None;
                json(&())
            }
            Request::BaseMap => json(&self.with(|s| Ok(view::base_map(&s.scenario)?))?),
            Request::Relief => self.with(|session| {
                let heights = view::relief(&session.scenario).unwrap_or_default();
                Ok(heights
                    .iter()
                    .flat_map(|metres| metres.to_le_bytes())
                    .collect())
            })?,
            Request::Day { date, since } => self.with(|session| {
                let day = view::day(&session.file, &session.scenario, date, since)?;
                let text = json(&day);
                let length = (text.len() as u32).to_le_bytes();
                Ok([&length[..], &text, &day.field].concat())
            })?,
            Request::History { from, to } => {
                json(&self.with(|session| {
                    Ok(view::history(&session.file, &session.scenario, from, to)?)
                })?)
            }
            Request::Advance { until } => json(&self.with(|session| advance(session, until))?),
        })
    }

    fn with<T>(
        &self,
        work: impl FnOnce(&mut Session) -> Result<T, DeskError>,
    ) -> Result<T, DeskError> {
        let mut open = self.open.lock().expect("ошибка счёта закрывает мир");
        work(open.as_mut().ok_or(DeskError::Nothing)?)
    }

    fn worlds(&self) -> Result<Vec<SavedWorld>, DeskError> {
        let entries = std::fs::read_dir(self.folder()?).map_err(|e| self.unavailable(e))?;
        let mut worlds = Vec::new();
        for entry in entries {
            let path = entry.map_err(|e| self.unavailable(e))?.path();
            if path.extension().is_none_or(|end| end != EXTENSION) {
                continue;
            }
            let file = SaveFile::open(&path);
            let changed = path.metadata().and_then(|meta| meta.modified()).ok();
            let changed = changed.and_then(|time| time.duration_since(UNIX_EPOCH).ok());
            worlds.push(SavedWorld {
                name: name(&path),
                last: file.as_ref().ok().map(SaveFile::date),
                problem: file.err().map(|error| error.to_string()),
                changed: changed.map_or(0, |time| time.as_secs()),
                path,
            });
        }
        worlds.sort_by(|a, b| (b.changed, &a.name).cmp(&(a.changed, &b.name)));
        Ok(worlds)
    }

    fn create(&self, key: &str) -> Result<WorldInfo, DeskError> {
        let unknown = || DeskError::NoScenario(key.to_owned());
        let files = scenarios::files(key).ok_or_else(unknown)?;
        let scenarios = scenarios::list();
        let scenario = scenarios
            .iter()
            .find(|s| s.key == key)
            .ok_or_else(unknown)?;
        let folder = self.folder()?;
        let free = (1..)
            .map(|number| match number {
                1 => format!("{}.{EXTENSION}", scenario.name),
                _ => format!("{} {number}.{EXTENSION}", scenario.name),
            })
            .map(|file| folder.join(file))
            .find(|path| !path.exists());
        let path = free.expect("свободное имя найдётся");
        self.show(path, |path| Session::create(path, &files, 1, false))
    }

    fn open(&self, path: PathBuf) -> Result<WorldInfo, DeskError> {
        self.show(path, Session::open)
    }

    /// Делает мир открытым. Мир без карты показать нельзя, прежний при этом остаётся.
    fn show(
        &self,
        path: PathBuf,
        start: impl FnOnce(&Path) -> Result<Session, SessionError>,
    ) -> Result<WorldInfo, DeskError> {
        // Прежний мир мог не дописать последний кусок счёта. Тот же файл без него устарел бы сразу.
        let mut open = self.open.lock().expect("ошибка счёта закрывает мир");
        let session = start(&path)?;
        if session.scenario.world.is_none() {
            return Err(FrontError::NoMap.into());
        }
        let info = WorldInfo {
            name: name(&path),
            path,
            first: session.file.start()?,
            last: session.file.date(),
        };
        *open = Some(session);
        Ok(info)
    }
}

#[expect(
    clippy::disallowed_methods,
    reason = "часы решают, когда ответить окну, а посчитанное от них не зависит"
)]
fn advance(session: &mut Session, until: SimDate) -> Result<SimDate, DeskError> {
    let days = until.days().saturating_sub(session.file.date().days());
    let started = Instant::now();
    session.advance_while(u32::try_from(days).unwrap_or(0), |_| {
        started.elapsed() < PIECE
    })?;
    Ok(session.file.date())
}

fn name(path: &Path) -> String {
    path.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn json(value: &impl Serialize) -> Vec<u8> {
    serde_json::to_vec(value).expect("ответ окну всегда можно записать")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_error_closes_the_world_but_not_the_window() {
        let folder = tempfile::tempdir().unwrap();
        let desk = Desk::new(folder.path().to_owned());
        let scenario = "two-banks".to_owned();
        desk.answer(Request::Create { scenario }).unwrap();
        let broken =
            desk.guard(|| desk.with(|_| -> Result<(), DeskError> { panic!("проверка") }));
        assert!(matches!(broken, Err(DeskError::Broken)));
        assert!(matches!(
            desk.answer(Request::BaseMap),
            Err(DeskError::Nothing)
        ));
        assert_eq!(desk.worlds().unwrap().len(), 1, "файл мира цел");
    }

    #[test]
    fn opening_waits_until_the_last_piece_is_written() {
        let folder = tempfile::tempdir().unwrap();
        let desk = Desk::new(folder.path().to_owned());
        let world = desk.create("two-banks").unwrap();
        let (counting, started) = std::sync::mpsc::channel();
        let slow = |session: &mut Session| {
            counting.send(()).unwrap();
            std::thread::sleep(Duration::from_millis(100));
            Ok(session.advance(3)?)
        };
        std::thread::scope(|threads| {
            threads.spawn(|| desk.with(slow).unwrap());
            started.recv().unwrap();
            let again = desk.open(world.path).unwrap();
            assert_eq!(again.last, world.first.add_days(3));
        });
        desk.with(|session| Ok(session.advance(1)?)).unwrap();
    }
}
