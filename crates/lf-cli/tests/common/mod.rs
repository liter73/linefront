//! Мир «Два берега», посчитанный в файле.

#![allow(dead_code, reason = "каждому файлу проверок нужна своя часть")]

use lf_analytics::forces;
use lf_core::date::SimDate;
use lf_core::id::FormationId;
use lf_session::{Session, read_scenario_folder};
use lf_sim::Forces;
use lf_sim::scenario::Files;
use std::path::Path;

const FILE: &str = "мир.linefront";

pub fn files(name: &str) -> Files {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/scenarios");
    read_scenario_folder(&folder.join(name)).unwrap()
}

/// «Два берега» с распоряжениями сценария.
pub fn with_orders(orders: &str) -> Files {
    let mut files = files("two-banks");
    let columns = "date,issuer,recipient,order,target,until,items,name,kind,establishment,origin";
    let table = format!("{columns}\n{orders}\n");
    files.insert("forces_orders.csv".to_owned(), table.into_bytes());
    let main = files.get_mut("scenario.toml").unwrap();
    main.extend_from_slice(
        "\n[[table]]\nfile = \"forces_orders.csv\"\nsource = \"тест\"\nas_of = \"2026-12-26\"\n\
         license = \"тест\"\nconfidence = \"assumption\"\n"
            .as_bytes(),
    );
    files
}

/// То же, но сами штабы ничего не решают.
pub fn quiet(orders: &str) -> Files {
    let mut files = with_orders(orders);
    let main = files.get_mut("scenario.toml").unwrap();
    let mut text = String::from_utf8(main.clone()).unwrap();
    for (from, to) in [
        ("gap = 0.05", "gap = 1"),
        ("tired = 0.35", "tired = 1"),
        ("hungry = 0.8", "hungry = 0"),
    ] {
        assert!(text.contains(from), "нет «{from}»");
        text = text.replace(from, to);
    }
    *main = text.into_bytes();
    files
}

pub fn day(text: &str) -> SimDate {
    SimDate::parse(text).unwrap()
}

/// Мир, посчитанный по день `until`. Файл живёт, пока жива папка.
pub struct World {
    pub session: Session,
    folder: tempfile::TempDir,
}

impl World {
    pub fn new(files: &Files) -> Self {
        let folder = tempfile::tempdir().unwrap();
        Self {
            session: Session::create(&folder.path().join(FILE), files, 1, false).unwrap(),
            folder,
        }
    }

    /// Закрывает файл и открывает его заново.
    pub fn reopen(self) -> Self {
        let Self { session, folder } = self;
        drop(session);
        let session = Session::open(&folder.path().join(FILE)).unwrap();
        Self { session, folder }
    }

    pub fn run(&mut self, until: &str) {
        let days = day(until).days() - self.session.sim.date().days();
        self.session.advance(days as u32).unwrap();
    }

    pub fn forces(&self) -> &Forces {
        self.session.sim.forces().unwrap()
    }

    pub fn unit(&self, key: &str) -> FormationId {
        let mut rows = self.forces().organization().formations().iter();
        rows.find(|(_, unit)| unit.key == key).unwrap().0
    }

    pub fn tree(&self, date: &str) -> Vec<forces::Row> {
        forces::tree(&self.session.file, self.forces(), day(date)).unwrap()
    }

    pub fn card(&self, key: &str, date: &str) -> forces::UnitView {
        let file = &self.session.file;
        forces::unit(file, self.forces(), self.unit(key), day(date)).unwrap()
    }
}
