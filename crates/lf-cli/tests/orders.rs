//! Распоряжения в файле мира: кто, кому и что приказал, что штаб знал и чем это кончилось.

mod common;

use common::{World, day, files, quiet, with_orders};
use lf_analytics::orders::{Story, basis, orders};
use lf_core::condition::Factor;
use lf_core::directive::{Order, OrderKind, Outcome, Refusal, Verdict};
use lf_core::journal::EventKind;
use std::collections::BTreeSet;

fn stories(world: &World) -> Vec<Story> {
    orders(&world.session.file).unwrap()
}

#[test]
fn a_story_goes_from_the_order_to_its_end() {
    let rows = "2000-02-01,west.hq,west.b23,replenish,,,contract 500; tank 5,,,,\n\
                2000-02-01,west.hq,west.b13,restore,,,,,,,\n\
                2000-02-01,west.hq,west.c2,replenish,,,contract 5000,,,,\n\
                2000-02-10,west.hq,west.b22,reassign,west.c1,,,,administrative,,";
    let mut world = World::new(&quiet(rows));
    world.run("2000-02-10");
    let all = stories(&world);
    let dates: Vec<_> = all.iter().map(|story| story.date).collect();
    assert_eq!(
        dates,
        ["2000-02-01", "2000-02-01", "2000-02-01", "2000-02-10"].map(day)
    );
    assert!(
        all.iter()
            .all(|story| story.issuer == world.unit("west.hq"))
    );

    let first = &all[0];
    assert_eq!(first.recipient, world.unit("west.b23"));
    assert_eq!(first.order.kind(), OrderKind::Replenish);
    assert_eq!(
        first.verdict(),
        Some((day("2000-02-02"), Verdict::Accepted))
    );
    assert_eq!(first.outcome(), Some((day("2000-02-07"), Outcome::Done)));
    let steps: Vec<&EventKind> = first.steps.iter().map(|event| &event.kind).collect();
    assert!(matches!(
        steps[..],
        [
            EventKind::DirectiveAssessed { .. },
            EventKind::CargoSent { .. },
            EventKind::CargoArrived { .. },
            EventKind::DirectiveFinished { .. },
        ]
    ));
    let refused = Verdict::Refused(Refusal::NotNeeded);
    assert_eq!(all[1].verdict(), Some((day("2000-02-02"), refused)));
    assert_eq!(all[1].outcome(), None);
    assert_eq!(all[2].outcome().unwrap().1, Outcome::InPart);
    // Последнее ещё в пути.
    assert_eq!(all[3].verdict(), None);

    let about = |key: &str| {
        let unit = world.unit(key);
        all.iter().filter(|story| story.touches(unit)).count()
    };
    assert_eq!(
        [about("west.hq"), about("west.b22"), about("west.c1")],
        [4, 1, 1]
    );
    assert_eq!([about("west.b11"), about("west.b13")], [0, 1]);
    // Распоряжение сценария ни на каких сведениях не основано.
    let found = basis(&world.session.file, world.forces(), first).unwrap();
    assert_eq!(found, None);
}

/// Подразделение, созданное посреди счёта, живёт в файле так же, как в памяти, даже если мир
/// открывали заново в тот самый день, когда оно появилось.
#[test]
fn a_new_formation_survives_reopening() {
    let rows = "2000-02-01,west.hq,west.c2,form,west.b25,,,25-я бригада,brigade,west.mech,west.b22 west.b23\n\
                2000-02-03,west.hq,west.b22,disband,west.b25,,,,,,\n\
                2000-02-03,west.hq,west.b23,disband,west.b25,,,,,,";
    let files = with_orders(rows);
    let mut whole = World::new(&files);
    whole.run("2000-03-10");
    let mut parts = World::new(&files);
    for until in ["2000-01-31", "2000-02-01", "2000-02-02", "2000-02-20"] {
        parts.run(until);
        parts = parts.reopen();
    }
    parts.run("2000-03-10");
    let parts = parts.reopen();
    assert_eq!(parts.session.sim.sections(), whole.session.sim.sections());
    assert_eq!(stories(&parts), stories(&whole));
    for date in ["2000-01-31", "2000-02-02", "2000-02-15", "2000-03-10"] {
        assert_eq!(parts.tree(date), whole.tree(date), "{date}");
    }
    parts.session.check().unwrap();
    let report = parts.session.replay().unwrap();
    assert_eq!((report.days, report.mismatch), (69, None));
}

/// Штаб решает по сводке, а рядом видно, как было на самом деле.
#[test]
fn a_decision_is_compared_with_the_truth() {
    let mut world = World::new(&files("two-banks"));
    world.run("2000-04-01");
    let all = stories(&world);
    assert!(all.len() > 20, "{}", all.len());
    let mut seen = BTreeSet::new();
    let mut differs = 0;
    for story in &all {
        let found = basis(&world.session.file, world.forces(), story).unwrap();
        let found = found.expect("своё решение штаб принимает по сводке");
        assert!(found.day < story.date);
        assert!((0.0..=1.0).contains(&found.known) && (0.0..=1.0).contains(&found.real));
        // Ошибка сводки мала, а за дни в пути многое не меняется.
        assert!((found.known - found.real).abs() < 0.35, "{found:?}");
        differs += usize::from((found.known - found.real).abs() > 0.005);
        let about = match &story.order {
            Order::HandOver { to, .. } => *to,
            _ => story.recipient,
        };
        assert_eq!(found.about, about);
        seen.insert(found.factor);
    }
    assert!(
        differs > 5,
        "сводка почти никогда не равна правде: {differs}"
    );
    assert!(
        seen.contains(&Factor::People) && seen.contains(&Factor::Freshness),
        "{seen:?}"
    );

    // Правда о подразделении без подчинённых равна его карточке накануне.
    let mut compared = 0;
    for story in &all {
        let found = basis(&world.session.file, world.forces(), story).unwrap();
        let found = found.unwrap();
        let formation = &world.forces().organization().formations()[found.about];
        let card = world.card(&formation.key, &story.date.add_days(-1).to_string());
        let expected = match found.factor {
            Factor::People => card.own.people.have as f64 / card.own.people.places as f64,
            Factor::Freshness | Factor::Supply => card.ability[found.factor],
            _ => continue,
        };
        if card.juniors.is_empty() {
            assert!((found.real - expected).abs() < 1e-5, "{found:?} {expected}");
            compared += 1;
        }
    }
    assert!(compared > 10, "{compared}");
}
