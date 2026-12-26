//! Войска в файле мира: дерево подчинения, карточка и объяснение готовности.

use lf_analytics::forces::{self, ForcesError, Summary};
use lf_analytics::{Node, Source, explain, explain_unit};
use lf_core::book::BookKind;
use lf_core::condition::{Factor, Term};
use lf_core::date::SimDate;
use lf_core::id::{FormationId, Id};
use lf_core::journal::{EventKind, HoldingRef, Subject};
use lf_session::{Session, read_scenario_folder};
use lf_sim::scenario::Files;
use lf_sim::{Forces, InputAction, Simulation};
use std::path::Path;

fn files(name: &str) -> Files {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/scenarios");
    read_scenario_folder(&folder.join(name)).unwrap()
}

fn day(text: &str) -> SimDate {
    SimDate::parse(text).unwrap()
}

/// Мир, посчитанный по день `until`. Файл живёт, пока жива папка.
struct World {
    session: Session,
    _folder: tempfile::TempDir,
}

impl World {
    fn new(files: &Files) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("мир.linefront");
        Self {
            session: Session::create(&path, files, 1, false).unwrap(),
            _folder: folder,
        }
    }

    fn run(&mut self, until: &str) {
        let days = day(until).days() - self.session.sim.date().days();
        self.session.advance(days as u32).unwrap();
    }

    fn forces(&self) -> &Forces {
        self.session.sim.forces().unwrap()
    }

    fn unit(&self, key: &str) -> FormationId {
        let mut rows = self.forces().organization().formations().iter();
        rows.find(|(_, unit)| unit.key == key).unwrap().0
    }

    fn tree(&self, date: &str) -> Vec<forces::Row> {
        forces::tree(&self.session.file, self.forces(), day(date)).unwrap()
    }

    fn card(&self, key: &str, date: &str) -> forces::UnitView {
        let file = &self.session.file;
        forces::unit(file, self.forces(), self.unit(key), day(date)).unwrap()
    }
}

#[test]
fn a_branch_is_the_sum_of_its_units() {
    let mut world = World::new(&files("two-banks"));
    world.run("2000-03-05");
    let rows = world.tree("2000-03-05");
    assert_eq!(rows.len(), 26);
    assert_eq!(rows.iter().filter(|row| row.depth == 0).count(), 2);
    for (index, row) in rows.iter().enumerate() {
        let below = rows[index + 1..].iter();
        let below = below.take_while(|other| other.depth > row.depth);
        let branch: Vec<Summary> = below.map(|other| other.own).chain([row.own]).collect();
        let sum = |part: fn(&Summary) -> i64| branch.iter().map(part).sum::<i64>();
        let total = row.branch;
        assert_eq!(total.people.have, sum(|own| own.people.have));
        assert_eq!(total.people.places, sum(|own| own.people.places));
        assert_eq!(total.machines.have, sum(|own| own.machines.have));
        assert_eq!(total.machines.places, sum(|own| own.machines.places));
        assert!(total.people.have <= total.people.places);
        let weighted = |own: &Summary| own.ability * own.people.places as f64;
        let mean = branch.iter().map(weighted).sum::<f64>() / total.people.places as f64;
        assert!((total.ability - mean).abs() < 1e-9);
        assert!(branch.iter().any(|own| own.limit == total.limit));
        if branch.len() == 1 {
            assert_eq!(row.own, row.branch);
        }
    }
}

#[test]
fn the_past_stays_the_same() {
    let mut world = World::new(&files("two-banks"));
    world.run("2000-02-29");
    let (tree, card) = (
        world.tree("2000-02-29"),
        world.card("east.r33", "2000-02-29"),
    );
    world.run("2000-04-15");
    assert_eq!(world.tree("2000-02-29"), tree);
    assert_eq!(world.card("east.r33", "2000-02-29"), card);
    // До 1 марта полк временно подчинён другой дивизии.
    let chief = |date: &str| world.card("east.r33", date).chief;
    assert_eq!(chief("2000-02-29"), Some(world.unit("east.d1")));
    assert_eq!(chief("2000-03-01"), Some(world.unit("east.d3")));

    let look = |date: &str| forces::tree(&world.session.file, world.forces(), day(date));
    let error = look("2000-04-16").unwrap_err();
    assert!(matches!(error, ForcesError::NoData(_)), "{error}");
}

#[test]
fn a_card_shows_what_the_world_holds() {
    let mut world = World::new(&files("two-banks"));
    world.run("2000-03-05");
    let sim = &world.session.sim;
    let forces = world.forces();
    let norms = forces.norms();
    for (id, unit) in forces.organization().formations().iter() {
        let card = world.card(&unit.key, "2000-03-05");
        assert!((card.ability.value - forces.ability(id).value).abs() < 1e-6);
        assert_eq!(card.limit, forces.rules().limit(forces.ability(id)));
        assert_eq!(card.focus, forces.state(id).focus);
        let staff = &norms.establishments[unit.establishment];
        for row in &card.people {
            let class = row.class.index() as u32;
            let held = sim.balance(BookKind::People, unit.people.0, class);
            let mut places = staff.people.iter();
            let places = places.find(|(other, _)| *other == row.class);
            assert_eq!(
                (row.have, row.places),
                (held, places.map_or(0, |(_, n)| *n))
            );
        }
        let held: i64 = (0..4)
            .map(|class| sim.balance(BookKind::People, unit.people.0, class))
            .sum();
        assert_eq!(card.people.iter().map(|row| row.have).sum::<i64>(), held);
        for row in &card.equipment {
            let class = &norms.equipment[row.class];
            let count = |good: lf_core::id::GoodId| {
                sim.balance(BookKind::Goods, unit.goods.0, good.0) / 1000
            };
            assert_eq!(
                (row.ready, row.broken),
                (count(class.ready), count(class.broken))
            );
        }
        for (row, stock) in card.stocks.iter().zip(&norms.stocks) {
            assert_eq!(row.good, stock.good);
            let held = sim.balance(BookKind::Goods, unit.goods.0, stock.good.0);
            assert_eq!(row.amount, held);
        }
    }
    // Запас бригады после пополнения близок к норме: 5 дней при полном участии, а при участии 0,5
    // продовольствия уходит столько же, топлива меньше.
    let card = world.card("west.b11", "2000-03-05");
    let days: Vec<f64> = card.stocks.iter().map(|row| row.days.unwrap()).collect();
    assert!((3.5..=5.1).contains(&days[0]), "{days:?}");
    assert!(days[1] > 4.0, "{days:?}");
    assert_eq!(card.activity, 0.5);
}

/// Прогноз восстановления сбывается: счёт повторяет его без вмешательства.
#[test]
fn recovery_comes_true() {
    let mut files = files("two-banks");
    let main = String::from_utf8(files["scenario.toml"].clone()).unwrap();
    // Люди не увольняются, иначе покой не вернул бы прежнюю способность.
    let start = main.find("[forces.leave]").unwrap();
    let end = main[start + 1..].find("\n[").unwrap() + start + 1;
    let main = format!("{}[forces.leave]\n{}", &main[..start], &main[end..]);
    files.insert("scenario.toml".to_owned(), main.into_bytes());
    let mut world = World::new(&files);
    world.run("2000-04-30");
    let unit = world.unit("west.b13");
    let (days, value) = world.card("west.b13", "2000-04-30").recovery.unwrap();
    assert!((10..60).contains(&days), "{days}");
    let ability = |world: &World| world.forces().ability(unit).value;
    assert!(ability(&world) < value - 0.05);
    let near = |world: &World| (ability(world) - value).abs();
    world.run(&day("2000-04-30").add_days(days as i32).to_string());
    assert!(near(&world) < 0.015, "{} вместо {value}", ability(&world));
}

#[test]
fn contributions_explain_every_change() {
    let mut world = World::new(&files("two-banks"));
    world.run("2000-08-01");
    let session = &world.session;
    for (from, to) in [
        ("2000-01-02", "2000-08-01"),
        ("2000-02-01", "2000-02-01"),
        ("2000-05-01", "2000-06-30"),
    ] {
        for (id, unit) in world.forces().organization().formations().iter() {
            let found =
                explain_unit(&session.file, world.forces(), id, day(from), day(to)).unwrap();
            let sum: f64 = found.parts.iter().map(|(_, part)| part).sum();
            let change = found.after.value - found.before.value;
            assert!(
                (change - sum).abs() < 1e-5,
                "{}: {change} и {sum}",
                unit.key
            );
            for factor in [Factor::Training, Factor::Cohesion, Factor::Freshness] {
                let terms = found
                    .terms
                    .iter()
                    .filter(|(term, _)| term.factor() == factor);
                let sum: f64 = terms.map(|(_, value)| value).sum();
                let change = found.after[factor] - found.before[factor];
                assert!((change - sum).abs() < 2e-4, "{} {factor:?}", unit.key);
            }
            let people = |date: SimDate| -> i64 {
                let card = forces::unit(&session.file, world.forces(), id, date).unwrap();
                card.people.iter().map(|row| row.have).sum()
            };
            let change = people(day(to)) - people(day(from).add_days(-1));
            assert_eq!(found.arrived - found.left, change);
            assert!(found.left >= 0);
        }
    }
    let found = explain_unit(
        &session.file,
        world.forces(),
        world.unit("west.b13"),
        day("2000-01-02"),
        day("2000-04-30"),
    )
    .unwrap();
    // Три месяца с участием 0,7: сильнее всего сказалась усталость.
    assert_eq!(found.parts[0].0, Factor::Freshness);
    assert!(found.parts[0].1 < 0.0);
    let strain = found
        .terms
        .iter()
        .find(|(term, _)| *term == Term::Strain)
        .unwrap();
    assert!(strain.1 < -0.3);
    assert!(found.activity > 0.4 && found.activity < 0.6);
    let tasks = found
        .tasks
        .iter()
        .all(|event| matches!(event.kind, EventKind::FocusChanged { .. }));
    assert!(tasks && !found.tasks.is_empty());
}

/// Остаток подразделения меняют не только потоки: каждая перемена должна быть названа.
#[test]
fn a_holding_of_a_unit_is_explained_in_full() {
    let mut world = World::new(&files("two-banks"));
    world.run("2000-04-01");
    let session = &world.session;
    let scenario = &session.scenario;
    let look = |book, account, asset| {
        let holding = HoldingRef {
            book,
            account,
            asset,
        };
        let (from, to) = (day("2000-01-02"), day("2000-04-01"));
        let forces = session.sim.forces();
        let found = explain(&session.file, scenario, forces, holding, from, to);
        found.map(|found| {
            let sum: i64 = found.parts.iter().map(|part| part.change).sum();
            assert_eq!(found.closing - found.opening, sum);
            let sources = found.parts.iter().map(|part| part.source);
            (sources.collect::<Vec<_>>(), found.parts)
        })
    };
    for (_, unit) in world.forces().organization().formations().iter() {
        for asset in 0..scenario.goods.assets.len() as u32 {
            // У актива, которого у подразделения никогда не было, нет и ряда.
            let _ = look(BookKind::Goods, unit.goods.0, asset);
        }
        for class in 0..4 {
            let _ = look(BookKind::People, unit.people.0, class);
        }
    }
    let norms = world.forces().norms();
    let fuel = norms.stocks[1].good.0;
    let account = |key: &str| &world.forces().organization().formations()[world.unit(key)];
    let (sources, _) = look(BookKind::Goods, account("west.b11").goods.0, fuel).unwrap();
    assert_eq!(sources, [Source::Supply, Source::Use]);
    let (sources, _) = look(BookKind::Goods, account("west.c1").goods.0, fuel).unwrap();
    assert_eq!(sources, [Source::Supply, Source::HandOut, Source::Use]);
    let (sources, _) = look(BookKind::Goods, account("west.hq").goods.0, fuel).unwrap();
    assert!(matches!(
        sources[..],
        [Source::Flow(_), Source::HandOut, Source::Use]
    ));
    let tank = norms.equipment.iter().next().unwrap().1.broken.0;
    let (sources, parts) = look(BookKind::Goods, account("west.b13").goods.0, tank).unwrap();
    assert_eq!(sources, [Source::Repair]);
    assert!(parts[0].change > 0);
    let (sources, parts) = look(BookKind::People, account("west.b13").people.0, 1).unwrap();
    assert_eq!(sources, [Source::Leave]);
    assert!(parts[0].change < 0);
}

#[test]
fn a_shortage_of_fuel_explains_the_fall() {
    let mut world = World::new(&files("two-banks"));
    world
        .session
        .queue(InputAction::ChangeFlow {
            flow: Simulation::flow_ref(BookKind::Goods, 1),
            amount: 0,
            effective: day("2000-02-01"),
        })
        .unwrap();
    world.run("2000-09-01");
    let session = &world.session;
    let unit = world.unit("west.b11");
    let (from, to) = (day("2000-01-02"), day("2000-09-01"));
    let found = explain_unit(&session.file, world.forces(), unit, from, to).unwrap();
    let fuel = world.forces().norms().stocks[1].good;
    assert_eq!(
        (found.parts[0].0, &found.short[..]),
        (Factor::Supply, &[fuel][..])
    );
    // От бригады через корпус и командование до действия игрока.
    let mut causes = &found.causes[..];
    let mut path = Vec::new();
    while let Some(next) = causes.first() {
        path.push(match &next.node {
            Node::Episode(episode) => match episode.subject {
                Subject::Holding(holding) => holding.account,
                _ => panic!("эпизод о счёте"),
            },
            Node::Event(event) => {
                assert_eq!(event.kind, EventKind::FlowStopped);
                1000
            }
            Node::Input(_) => 2000,
            node => panic!("{node:?}"),
        });
        causes = &next.causes;
    }
    let account = |key: &str| {
        let formations = world.forces().organization().formations();
        formations[world.unit(key)].goods.0
    };
    let expected = [
        account("west.b11"),
        account("west.c1"),
        account("west.hq"),
        1000,
        2000,
    ];
    assert_eq!(path, expected);
}
