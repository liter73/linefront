//! Штабы внутри мира: кто кому докладывает, что из этого узнаёт и что решает.

mod common;

use common::{day, scenario_files, without_command};
use lf_core::book::BookKind;
use lf_core::id::FormationId;
use lf_military::command::{Count, Known};
use lf_sim::scenario::{Files, Scenario};
use lf_sim::{Forces, Simulation};

/// «Два берега» с заменами в главном файле.
fn two_banks(changes: &[(&str, &str)]) -> Files {
    let mut files = scenario_files("two-banks");
    for (from, to) in changes {
        let text = String::from_utf8(files["scenario.toml"].clone()).unwrap();
        assert!(text.contains(from), "нет «{from}»");
        files.insert("scenario.toml".to_owned(), text.replace(from, to).into());
    }
    files
}

fn world(files: &Files) -> Simulation {
    Simulation::new(&Scenario::from_files(files).unwrap(), 1).unwrap()
}

fn forces(sim: &Simulation) -> &Forces {
    sim.forces().expect("в мире есть войска")
}

fn unit(sim: &Simulation, key: &str) -> FormationId {
    let mut rows = forces(sim).organization().formations().iter();
    rows.find(|(_, formation)| formation.key == key).unwrap().0
}

/// Что штаб знает о подразделении.
fn known(sim: &Simulation, office: &str, about: &str) -> Option<Known> {
    let desk = forces(sim).desk(unit(sim, office))?;
    desk.known(unit(sim, about)).cloned()
}

fn run(sim: &mut Simulation, until: &str) {
    while sim.date() < day(until) {
        sim.step().unwrap();
    }
}

/// Сколько людей в подразделении на самом деле.
fn staffed(sim: &Simulation, key: &str) -> i64 {
    let forces = forces(sim);
    let formation = &forces.organization().formations()[unit(sim, key)];
    (0..4)
        .map(|class| sim.balance(BookKind::People, formation.people.0, class))
        .sum()
}

fn sum(counts: &[Count]) -> i64 {
    counts.iter().map(|count| count.have).sum()
}

/// Корпус знает бригаду, какой она была два дня назад, командование знает корпус со всеми, кем тот
/// командует, ещё на день позже.
#[test]
fn headquarters_know_the_past() {
    // Без ошибки оценки видно, на какой день смотрит штаб.
    let mut sim = world(&two_banks(&[("error = 0.03", "error = 0")]));
    let mut past = Vec::new();
    let all = [
        "west.c1", "west.b11", "west.b12", "west.b13", "west.b14", "west.b21",
    ];
    for _ in 0..12 {
        past.push(all.map(|key| staffed(&sim, key)));
        sim.step().unwrap();
    }
    let brigade = known(&sim, "west.c1", "west.b11").unwrap();
    let age = |known: &Known| sim.date().days() - known.report.day.days();
    assert_eq!(age(&brigade), 2);
    assert_eq!(sum(&brigade.report.people), past[past.len() - 2][1]);

    // 21-я бригада числится во 2-м корпусе, но командует ею 1-й: ему она и докладывает.
    assert!(known(&sim, "west.c1", "west.b21").is_some());
    assert!(known(&sim, "west.c2", "west.b21").is_none());

    // Сводка корпуса идёт день и составлена по данным двухдневной давности.
    let corps = known(&sim, "west.hq", "west.c1").unwrap();
    assert_eq!(age(&corps), 3);
    let own = past[past.len() - 1][0];
    let juniors: i64 = past[past.len() - 3][1..].iter().sum();
    assert_eq!(sum(&corps.report.people), own + juniors);
    assert!(
        known(&sim, "west.hq", "west.b11").is_none(),
        "о бригадах докладывает корпус"
    );
    // Чужие штабы ничего не знают.
    assert!(known(&sim, "east.hq", "west.c1").is_none());
}

/// Ошибка сводки случайна, но у одного мира всегда одна и та же.
#[test]
fn a_report_is_blurred_the_same_way_every_time() {
    let run = |seed| {
        let scenario = Scenario::from_files(&two_banks(&[])).unwrap();
        let mut sim = Simulation::new(&scenario, seed).unwrap();
        run(&mut sim, "2000-01-10");
        sum(&known(&sim, "east.d1", "east.r11").unwrap().report.people)
    };
    assert_eq!(run(1), run(1));
    assert_ne!(run(1), run(2));
}

/// Картина штабов переживает сохранение.
#[test]
fn desks_resume_from_sections() {
    let scenario = Scenario::from_files(&two_banks(&[])).unwrap();
    let mut whole = Simulation::new(&scenario, 1).unwrap();
    run(&mut whole, "2000-01-20");
    let mut resumed = Simulation::restore(&scenario, &whole.sections()).unwrap();
    let desk = |sim: &Simulation| forces(sim).desk(unit(sim, "west.c1")).cloned();
    assert!(desk(&whole).is_some() && desk(&whole) == desk(&resumed));
    for _ in 0..10 {
        assert_eq!(whole.step().unwrap(), resumed.step().unwrap());
    }
}

/// Если сценарий не описывает командование, штабы ничего не узнают, а войска считаются как раньше.
#[test]
fn forces_live_without_command() {
    let mut files = two_banks(&[]);
    without_command(&mut files);
    let mut sim = world(&files);
    run(&mut sim, "2000-01-10");
    assert!(forces(&sim).desk(unit(&sim, "west.c1")).is_none());
    assert!(
        sim.sections()
            .iter()
            .all(|section| section.name != "command")
    );
}

#[test]
fn wrong_command_numbers_are_refused() {
    for (from, to, word) in [
        ("error = 0.03", "error = -0.1", "error"),
        ("alarm = 0.15", "alarm = 2", "alarm"),
        ("alarm = 0.15", "alert = 0.15", "alert"),
        ("rested = 0.15", "rested = 0.6", "rested должно быть меньше"),
        ("transfer_days = 5", "transfer_days = 0", "transfer_days"),
    ] {
        let error = Scenario::from_files(&two_banks(&[(from, to)])).unwrap_err();
        assert!(error.to_string().contains(word), "{error}");
    }
    let zero = ("delay_days = 1", "delay_days = 0");
    let error = Scenario::from_files(&two_banks(&[zero])).unwrap_err();
    assert!(error.to_string().contains("delay_days"), "{error}");
}
