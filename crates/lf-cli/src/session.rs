//! Мир, который живёт в файле: создание, продолжение, повтор.

use lf_analytics::ExplainError;
use lf_core::date::SimDate;
use lf_core::id::InputId;
use lf_sim::scenario::{Scenario, ScenarioError};
use lf_sim::{InputAction, SECTIONS, SimError, Simulation};
use lf_store::{Migrations, NewSave, SaveFile, Snapshot, StoreError};
use std::collections::BTreeMap;
use std::path::Path;

/// Контрольное состояние пишется в конце каждого тридцатидневного блока истории.
const CHECKPOINT_DAYS: i32 = 30;

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error("{0}")]
    Scenario(#[from] ScenarioError),
    #[error("{0}")]
    Sim(#[from] SimError),
    #[error("{0}")]
    Store(#[from] StoreError),
    #[error("{0}")]
    Explain(#[from] ExplainError),
    #[error("не удалось прочитать «{path}»: {source}")]
    Read {
        path: String,
        source: std::io::Error,
    },
    #[error("{0}")]
    Usage(String),
}

pub struct Session {
    pub file: SaveFile,
    pub scenario: Scenario,
    pub sim: Simulation,
}

#[derive(Debug, PartialEq, Eq)]
pub struct ReplayReport {
    pub days: i32,
    /// Первый день, где повтор разошёлся с файлом, и разделы, в которых это видно.
    pub mismatch: Option<(SimDate, Vec<String>)>,
}

/// Все разделы пока имеют первую версию. При смене схемы сюда добавляется переход.
fn migrations() -> Migrations {
    SECTIONS
        .into_iter()
        .chain([Scenario::SECTION])
        .fold(Migrations::default(), |all, name| all.with(name, &[]))
}

/// Читает папку сценария: `scenario.toml` и таблицы CSV.
pub fn read_scenario_folder(folder: &Path) -> Result<BTreeMap<String, String>, SessionError> {
    let failed = |path: &Path| {
        let path = path.display().to_string();
        move |source| SessionError::Read { path, source }
    };
    let mut files = BTreeMap::new();
    for entry in std::fs::read_dir(folder).map_err(failed(folder))? {
        let path = entry.map_err(failed(folder))?.path();
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if name.ends_with(".csv") || name.ends_with(".toml") {
            let text = std::fs::read_to_string(&path).map_err(|source| {
                if source.kind() == std::io::ErrorKind::InvalidData {
                    SessionError::Usage(format!(
                        "«{}» не в кодировке UTF-8. В Excel выберите «CSV UTF-8»",
                        path.display()
                    ))
                } else {
                    failed(&path)(source)
                }
            })?;
            files.insert(name.into_owned(), text);
        }
    }
    Ok(files)
}

impl Session {
    pub fn create(
        path: &Path,
        files: &BTreeMap<String, String>,
        seed: u64,
        replace: bool,
    ) -> Result<Self, SessionError> {
        Self::create_from(path, Scenario::from_files(files)?, seed, replace)
    }

    pub fn create_from(
        path: &Path,
        scenario: Scenario,
        seed: u64,
        replace: bool,
    ) -> Result<Self, SessionError> {
        let sim = Simulation::new(&scenario, seed)?;
        let new = NewSave {
            scenario: &scenario.to_section(),
            seed,
            snapshot: Snapshot {
                date: sim.date(),
                sections: &sim.sections(),
                open_episodes: Vec::new(),
            },
            series: &sim.series(),
            row: &sim.row(),
            hashes: &sim.hashes(),
        };
        let file = SaveFile::create(path, &new, replace)?;
        Ok(Self {
            file,
            scenario,
            sim,
        })
    }

    pub fn open(path: &Path) -> Result<Self, SessionError> {
        let file = SaveFile::open(path)?;
        let migrations = migrations();
        let scenario = Scenario::from_section(&file.scenario(&migrations)?)?;
        let sim = Simulation::restore(&scenario, &file.sections(&migrations)?)?;
        if sim.date() != file.date() {
            let text = "дата состояния не совпадает с датой файла";
            return Err(StoreError::Corrupt(text.to_owned()).into());
        }
        Ok(Self {
            file,
            scenario,
            sim,
        })
    }

    /// Считает дни вперёд. После каждого записанного контрольного состояния вызывает `saved`.
    pub fn advance(
        &mut self,
        days: u32,
        mut saved: impl FnMut(SimDate),
    ) -> Result<(), SessionError> {
        for left in (0..days).rev() {
            let record = self.sim.step()?;
            self.file.push_day(&record);
            let block_ends = (record.date.days() + 1).rem_euclid(CHECKPOINT_DAYS) == 0;
            if block_ends || left == 0 {
                self.save()?;
                saved(record.date);
            }
        }
        Ok(())
    }

    fn save(&mut self) -> Result<(), StoreError> {
        self.file.checkpoint(&Snapshot {
            date: self.sim.date(),
            sections: &self.sim.sections(),
            open_episodes: self.sim.open_episodes().collect(),
        })
    }

    /// Записывает действие игрока.
    pub fn queue(&mut self, action: InputAction) -> Result<InputId, SessionError> {
        let id = self.sim.queue_input(action)?;
        self.save()?;
        Ok(id)
    }

    /// Считает мир заново по сценарию, seed и действиям игрока и сверяет хеш каждого дня.
    pub fn replay(&self) -> Result<ReplayReport, SessionError> {
        let mut sim = Simulation::new(&self.scenario, self.file.seed()?)?;
        let start = sim.date();
        let mut inputs = self.sim.inputs().iter().peekable();
        let mut hashes = sim.hashes();
        loop {
            let date = sim.date();
            let mut stored = self.file.day_hashes(date)?;
            stored.sort();
            hashes.sort();
            if stored != hashes {
                let differs = |(name, hash): &&(String, _)| {
                    stored.iter().find(|(other, _)| other == name).map(|s| s.1) != Some(*hash)
                };
                let sections = hashes.iter().filter(differs).map(|h| h.0.clone()).collect();
                return Ok(ReplayReport {
                    days: date.days() - start.days(),
                    mismatch: Some((date, sections)),
                });
            }
            if date == self.file.date() {
                return Ok(ReplayReport {
                    days: date.days() - start.days(),
                    mismatch: None,
                });
            }
            while let Some(input) = inputs.next_if(|input| input.queued == date) {
                sim.queue_input(input.action)?;
            }
            hashes = sim.step()?.hashes;
        }
    }
}
