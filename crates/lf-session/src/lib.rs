//! Мир, который живёт в файле: создание, продолжение, повтор. Крейт связывает симуляцию и файл,
//! им пользуются и командная строка, и окно.

use lf_core::date::SimDate;
use lf_core::id::InputId;
use lf_sim::scenario::{Files, Scenario, ScenarioError};
use lf_sim::{InputAction, SECTIONS, SimError, Simulation, Space};
use lf_store::{Migrations, NewSave, SaveFile, Snapshot, StoreError};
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
    #[error("не удалось прочитать «{path}»: {source}")]
    Read {
        path: String,
        source: std::io::Error,
    },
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

/// Разделы состояния пока имеют первую версию. При смене схемы сюда добавляется переход.
fn migrations() -> Migrations {
    SECTIONS
        .into_iter()
        .fold(Migrations::default(), |all, name| all.with(name, &[]))
        .with(
            Scenario::SECTION,
            &[
                Scenario::upgrade_from_1,
                Scenario::upgrade_from_2,
                Scenario::upgrade_from_3,
            ],
        )
}

/// Читает папку сценария: главный файл, таблицы, фигуры карты и рельеф.
pub fn read_scenario_folder(folder: &Path) -> Result<Files, SessionError> {
    let failed = |path: &Path| {
        let path = path.display().to_string();
        move |source| SessionError::Read { path, source }
    };
    let mut files = Files::new();
    for entry in std::fs::read_dir(folder).map_err(failed(folder))? {
        let path = entry.map_err(failed(folder))?.path();
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let known = [".toml", ".csv", ".geojson", ".png"];
        if known.iter().any(|end| name.ends_with(end)) {
            let bytes = std::fs::read(&path).map_err(failed(&path))?;
            files.insert(name.into_owned(), bytes);
        }
    }
    Ok(files)
}

impl Session {
    pub fn create(
        path: &Path,
        files: &Files,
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
            picture: sim.space().map(Space::picture),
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

    /// Считает дни вперёд.
    pub fn advance(&mut self, days: u32) -> Result<(), SessionError> {
        self.advance_while(days, |_| true)
    }

    /// Считает дни вперёд, пока `go_on` после очередного дня отвечает `true`. Остановка записывает
    /// все посчитанные дни.
    pub fn advance_while(
        &mut self,
        days: u32,
        mut go_on: impl FnMut(SimDate) -> bool,
    ) -> Result<(), SessionError> {
        for left in (0..days).rev() {
            let record = self.sim.step()?;
            self.file.push_day(&record)?;
            let block_ends = (record.date.days() + 1).rem_euclid(CHECKPOINT_DAYS) == 0;
            let last = !go_on(record.date) || left == 0;
            if block_ends || last {
                self.save()?;
            }
            if last {
                break;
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

    /// Проверяет файл целиком. Возвращает число проверенных контрольных состояний.
    pub fn check(&self) -> Result<usize, SessionError> {
        let snapshots = self.file.check()?;
        let date = self.file.date();
        // Поле хранится точно, картина округлённо: они записаны отдельно и обязаны сходиться.
        if self.file.picture(date)?.as_ref() != self.sim.space().map(Space::picture) {
            let text = format!("карта за {date} не совпадает с полем контроля");
            return Err(StoreError::Corrupt(text).into());
        }
        Ok(snapshots)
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
