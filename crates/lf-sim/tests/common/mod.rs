//! Сборка малых сценариев для тестов.
#![allow(dead_code)]

pub mod forces;

use lf_core::book::{Account, AccountKind, PostingKind};
use lf_core::date::SimDate;
use lf_core::id::{FlowId, GoodId, Id, PeopleAccountId, PersonClassId, StockAccountId};
use lf_core::num::{Amount, People, Qty};
use lf_sim::flow::{FlowDef, Per};
use lf_sim::scenario::{AssetInfo, Files, Scenario};
use std::path::Path;

pub fn day(text: &str) -> SimDate {
    SimDate::parse(text).unwrap()
}

/// Файлы сценария-образца из папки `data/scenarios`.
pub fn scenario_files(name: &str) -> Files {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../data/scenarios")
        .join(name);
    let paths = std::fs::read_dir(folder).unwrap();
    let paths = paths.map(|entry| entry.unwrap().path());
    paths
        .filter(|path| path.extension().unwrap() != "md")
        .map(|path| {
            let name = path.file_name().unwrap().to_str().unwrap().to_owned();
            (name, std::fs::read(path).unwrap())
        })
        .collect()
}

/// Убирает из главного файла раздел о командовании: войска живут без распоряжений.
pub fn without_command(files: &mut Files) {
    let main = files.get_mut("scenario.toml").unwrap();
    let text = String::from_utf8(main.clone()).unwrap();
    let start = text.find("[forces.command]\n").unwrap();
    let length = text[start..].find("\n\n").unwrap();
    *main = (text[..start].to_owned() + &text[start + length..]).into_bytes();
}

/// Добавляет таблицу распоряжений и запись о её источнике.
pub fn with_orders(files: &mut Files, rows: &str) {
    let columns = "date,issuer,recipient,order,target,until,items,name,kind,establishment,origin";
    let table = format!("{columns}\n{rows}\n");
    files.insert("forces_orders.csv".to_owned(), table.into_bytes());
    let source = "\n[[table]]\nfile = \"forces_orders.csv\"\nsource = \"тест\"\n\
                  as_of = \"2026-12-26\"\nlicense = \"тест\"\nconfidence = \"assumption\"\n";
    let main = files.get_mut("scenario.toml").unwrap();
    main.extend_from_slice(source.as_bytes());
}

pub fn info(key: &str) -> AssetInfo {
    AssetInfo {
        key: key.to_owned(),
        name: key.to_owned(),
        unit: "т".to_owned(),
    }
}

pub fn account(key: &str) -> Account {
    Account {
        key: key.to_owned(),
        name: key.to_owned(),
        kind: if key == "world" {
            AccountKind::Boundary
        } else {
            AccountKind::Internal
        },
    }
}

pub fn empty(start: &str) -> Scenario {
    Scenario {
        key: "test".to_owned(),
        name: "test".to_owned(),
        start: day(start),
        provenance: Vec::new(),
        goods: Default::default(),
        money: Default::default(),
        people: Default::default(),
        world: None,
        forces: None,
        command: None,
    }
}

/// Счета 0 = world, далее a, b, c; один товар.
pub fn goods(start: &str, opening: &[(u32, i64)]) -> Scenario {
    let mut scenario = empty(start);
    scenario.goods.assets.push(info("fuel"));
    for key in ["world", "a", "b", "c"] {
        scenario.goods.accounts.push(account(key));
    }
    scenario.goods.opening = opening
        .iter()
        .map(|(id, raw)| (StockAccountId(*id), GoodId(0), Qty::from_raw(*raw)))
        .collect();
    scenario
}

pub fn flow(from: u32, to: Option<u32>, raw: i64) -> FlowDef<GoodId> {
    FlowDef {
        key: String::new(),
        name: String::new(),
        kind: match (from, to) {
            (0, _) => PostingKind::Import,
            (_, Some(0)) => PostingKind::Export,
            (_, Some(_)) => PostingKind::Transfer,
            (_, None) => PostingKind::Consume,
        },
        from: StockAccountId(from),
        to: to.map(StockAccountId),
        asset: GoodId(0),
        amount: Qty::from_raw(raw),
        per: Per::Day,
        starts: None,
        stops: None,
        priority: 5,
        jitter: 0,
    }
}

pub fn add(scenario: &mut Scenario, mut def: FlowDef<GoodId>) -> FlowId {
    def.key = format!("f{}", scenario.goods.flows.len());
    scenario.goods.flows.push(def)
}

/// Добавляет счёт людей с заданной численностью.
pub fn add_people(scenario: &mut Scenario, count: i64) -> PeopleAccountId {
    if scenario.people.assets.is_empty() {
        scenario.people.assets.push(info("adult"));
    }
    let key = format!("p{}", scenario.people.accounts.len());
    let id = scenario.people.accounts.push(account(&key));
    let class = PersonClassId::from_index(0);
    scenario
        .people
        .opening
        .push((id, class, People::from_raw(count)));
    id
}
