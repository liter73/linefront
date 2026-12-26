//! Замер масштаба войск: сколько стоят день, файл и ответы на вопросы в большой армии.
//!
//! cargo run --release -p lf-cli --example forces_scale -- <копий> <дней> [файл] [без-штабов]
//! Мир — «Два берега», в котором обе армии повторены столько раз, сколько указано. В одной копии
//! 26 подразделений. Со словом «без-штабов» сводок и распоряжений в мире нет.
#![allow(
    clippy::disallowed_methods,
    reason = "замер времени идёт вне симуляции"
)]

use lf_analytics::orders::{basis, orders};
use lf_analytics::{explain_unit, forces};
use lf_core::id::{FormationId, Id};
use lf_session::{Session, read_scenario_folder};
use lf_sim::scenario::Files;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Дописывает в таблицу её же строки с новыми ключами. `keys` — столбцы, где стоят ключи
/// подразделений и потоков.
fn repeat(files: &mut Files, table: &str, copies: usize, keys: &[usize]) {
    let bytes = files.get_mut(table).unwrap();
    let text = String::from_utf8(bytes.clone()).unwrap();
    for copy in 1..copies {
        for line in text.lines().skip(1).filter(|line| !line.is_empty()) {
            let cells = line.split(',').enumerate().map(|(column, cell)| {
                if keys.contains(&column) && !cell.is_empty() {
                    format!("{cell}.{copy}")
                } else {
                    cell.to_owned()
                }
            });
            bytes.extend_from_slice(cells.collect::<Vec<_>>().join(",").as_bytes());
            bytes.push(b'\n');
        }
    }
}

/// Убирает из сценария раздел о штабах.
fn silence(files: &mut Files) {
    let bytes = files.get_mut("scenario.toml").unwrap();
    let text = String::from_utf8(bytes.clone()).unwrap();
    let from = text.find("[forces.command]").unwrap();
    let until = from + text[from..].find("[[").unwrap();
    bytes.drain(from..until);
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mut number = |default: usize| args.next().map_or(default, |text| text.parse().unwrap());
    let (copies, days) = (number(231), number(90) as u32);
    let path = PathBuf::from(args.next().unwrap_or("forces.linefront".to_owned()));
    let silent = args.next().is_some_and(|word| word == "без-штабов");

    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/scenarios/two-banks");
    let mut files = read_scenario_folder(&folder).unwrap();
    for (table, keys) in [
        ("forces_formations.csv", &[0, 5][..]),
        ("forces_links.csv", &[0, 2]),
        ("forces_activity.csv", &[0]),
        ("forces_reserves.csv", &[0]),
        ("goods_flows.csv", &[0, 3]),
        ("people_flows.csv", &[0, 3]),
    ] {
        repeat(&mut files, table, copies, keys);
    }
    if silent {
        silence(&mut files);
    }

    let clock = Instant::now();
    let mut session = Session::create(&path, &files, 1, true).unwrap();
    let units = session
        .sim
        .forces()
        .unwrap()
        .organization()
        .formations()
        .len();
    println!("подразделений {units}, создание {:.1?}", clock.elapsed());

    let clock = Instant::now();
    session.advance(days).unwrap();
    let spent = clock.elapsed();
    println!(
        "{days} дней за {spent:.1?}, {:.2} мс на день",
        spent.as_secs_f64() * 1e3 / f64::from(days)
    );
    drop(session);

    let size = std::fs::metadata(&path).unwrap().len();
    println!("файл {:.1} МБ", size as f64 / 1e6);
    let clock = Instant::now();
    let session = Session::open(&path).unwrap();
    println!("открытие {:.1?}", clock.elapsed());

    let army = session.sim.forces().unwrap();
    let (from, to) = (session.scenario.start, session.file.date());
    let clock = Instant::now();
    let rows = forces::tree(&session.file, army, to).unwrap();
    println!("дерево, строк {}: {:.1?}", rows.len(), clock.elapsed());
    let unit = FormationId::from_index(2);
    let clock = Instant::now();
    forces::unit(&session.file, army, unit, to).unwrap();
    println!("карточка {:.1?}", clock.elapsed());
    let clock = Instant::now();
    explain_unit(&session.file, army, unit, from, to).unwrap();
    println!("почему изменилась готовность {:.1?}", clock.elapsed());
    let clock = Instant::now();
    let stories = orders(&session.file).unwrap();
    println!("распоряжений {}: {:.1?}", stories.len(), clock.elapsed());
    if let Some(story) = stories.last() {
        let clock = Instant::now();
        basis(&session.file, army, story).unwrap();
        println!("что штаб знал и как было {:.1?}", clock.elapsed());
    }
}
