//! Счёт можно остановить и делить на части, файл при этом остаётся целым.

use lf_core::date::SimDate;
use lf_session::{Session, read_scenario_folder};
use std::path::Path;

#[test]
fn long_run_can_stop() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("мир.linefront");
    let banks = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/scenarios/two-banks");
    let files = read_scenario_folder(&banks).unwrap();
    let mut session = Session::create(&path, &files, 1, false).unwrap();
    let start = session.sim.date();

    // Сорок пятый день — середина второго блока истории.
    let mut seen = Vec::new();
    session
        .advance_while(365, |date| {
            seen.push(date);
            seen.len() < 45
        })
        .unwrap();
    let days: Vec<SimDate> = (1..=45).map(|day| start.add_days(day)).collect();
    assert_eq!(seen, days, "о каждом дне сообщается один раз");
    assert_eq!(session.sim.date(), start.add_days(45));
    drop(session);

    let mut session = Session::open(&path).unwrap();
    assert_eq!(
        session.file.date(),
        start.add_days(45),
        "посчитанное не потеряно"
    );
    session.check().unwrap();
    assert_eq!(session.replay().unwrap().mismatch, None);
    session.advance(5).unwrap();
    assert_eq!(session.file.date(), start.add_days(50));
}

/// Окно считает мир короткими кусками. Файл от этого расти не должен.
#[test]
fn a_file_does_not_remember_how_it_was_split() {
    let folder = tempfile::tempdir().unwrap();
    let banks = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/scenarios/two-banks");
    let files = read_scenario_folder(&banks).unwrap();
    let checked = |name: &str, parts: &[u32]| {
        let path = folder.path().join(name);
        let mut session = Session::create(&path, &files, 1, false).unwrap();
        for days in parts {
            session.advance(*days).unwrap();
        }
        let states = session.check().unwrap();
        (states, session.sim.hashes())
    };
    let whole = checked("целиком", &[100]);
    // Начало мира, концы трёх блоков истории и последний день.
    assert_eq!(whole.0, 5);
    assert_eq!(checked("по частям", &[7; 14]).0, 5);
    assert_eq!(checked("по дням", &[&[1; 40][..], &[60]].concat()), whole);
}
