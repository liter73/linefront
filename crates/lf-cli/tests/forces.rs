//! Войска в файле мира: дерево подчинения, карточка и объяснение готовности.

mod common;

use common::{World, day, files, quiet};
use lf_analytics::forces::{self, ForcesError, Status, Summary};
use lf_analytics::{CauseNode, Explanation, Node, Part, Source, explain, explain_unit};
use lf_core::book::BookKind;
use lf_core::condition::{Factor, Term};
use lf_core::date::SimDate;
use lf_core::id::{GoodId, Id};
use lf_core::journal::{EventKind, HoldingRef, Subject};
use lf_sim::{InputAction, Simulation};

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
    for date in ["2000-03-05", "2000-07-20"] {
        world.run(date);
        every_card_is_true(&world, date);
    }
    // Подразделение, созданное распоряжением, показано так же.
    let mut world = World::new(&quiet(SPLIT));
    world.run("2000-02-20");
    every_card_is_true(&world, "2000-02-20");
    assert_eq!(world.card("west.b15", "2000-02-20").status, Status::Forming);
    let error = |date: &str| {
        let unit = world.unit("west.b15");
        forces::unit(&world.session.file, world.forces(), unit, day(date)).unwrap_err()
    };
    assert!(matches!(error("2000-02-01"), ForcesError::NoUnit { .. }));
}

/// Половина 13-й бригады становится новой бригадой.
const SPLIT: &str = "2000-02-01,west.hq,west.c1,form,west.b15,,,15-я бригада,brigade,west.tank,west.b13\n\
                     2000-02-01,west.hq,west.b13,hand_over,west.b15,,contract 300; tank 10,,,,";

fn every_card_is_true(world: &World, date: &str) {
    let sim = &world.session.sim;
    let forces = world.forces();
    let norms = forces.norms();
    for (id, unit) in forces.organization().formations().iter() {
        let card = world.card(&unit.key, date);
        assert_eq!(card.status, unit.status, "{}", unit.key);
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
}

#[test]
fn stocks_are_kept_near_the_norm() {
    let mut world = World::new(&files("two-banks"));
    world.run("2000-03-05");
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
            assert_eq!(found.arrived - found.left - found.sent, change);
            assert!(found.left >= 0 && found.sent >= 0);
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

/// Раскладывает остаток счёта за всё время мира и сверяет сумму вкладов с изменением.
fn look(world: &World, book: BookKind, account: u32, asset: u32) -> Option<Explanation> {
    let session = &world.session;
    let holding = HoldingRef {
        book,
        account,
        asset,
    };
    let (from, to) = (session.scenario.start.next(), session.file.date());
    let forces = session.sim.forces();
    let found = explain(&session.file, &session.scenario, forces, holding, from, to);
    // У актива, которого на счёте никогда не было, нет и ряда.
    let found = found.ok()?;
    let sum: i64 = found.parts.iter().map(|part| part.change).sum();
    assert_eq!(found.closing - found.opening, sum, "{holding:?}");
    Some(found)
}

fn sources(found: &Explanation) -> Vec<Source> {
    found.parts.iter().map(|part| part.source).collect()
}

/// Остаток подразделения меняют не только потоки: каждая перемена должна быть названа.
#[test]
fn a_holding_of_a_unit_is_explained_in_full() {
    let mut world = World::new(&quiet(""));
    world.run("2000-04-01");
    for (_, unit) in world.forces().organization().formations().iter() {
        for asset in 0..world.session.scenario.goods.assets.len() as u32 {
            look(&world, BookKind::Goods, unit.goods.0, asset);
        }
        for class in 0..4 {
            look(&world, BookKind::People, unit.people.0, class);
        }
    }
    let norms = world.forces().norms();
    let account = |key: &str| &world.forces().organization().formations()[world.unit(key)];
    let goods = |key: &str, good: GoodId| {
        look(&world, BookKind::Goods, account(key).goods.0, good.0).unwrap()
    };
    let fuel = norms.stocks[1].good;
    let found = goods("west.b11", fuel);
    assert_eq!(sources(&found), [Source::Supply, Source::Use]);
    let found = goods("west.c1", fuel);
    let expected = [Source::Supply, Source::HandOut, Source::Use];
    assert_eq!(sources(&found), expected);
    let found = goods("west.hq", fuel);
    assert!(matches!(
        sources(&found)[..],
        [Source::Flow(_), Source::HandOut, Source::Use]
    ));
    let found = goods("west.b13", norms.equipment.iter().next().unwrap().1.broken);
    assert_eq!(sources(&found), [Source::Repair]);
    assert!(found.parts[0].change > 0);
    let found = look(&world, BookKind::People, account("west.b13").people.0, 1).unwrap();
    assert_eq!(sources(&found), [Source::Leave]);
    assert!(found.parts[0].change < 0);
}

/// Кого и что перевезли по распоряжению, показано отдельно от службы, снабжения и поломок, и
/// причина ведёт к самому распоряжению.
#[test]
fn what_an_order_moved_is_told_apart() {
    let rows = "2000-02-01,west.hq,west.b23,replenish,,,contract 500; tank 5,,,,\n\
                2000-02-15,west.hq,west.b24,disband,west.b21,,,,,,";
    let mut world = World::new(&quiet(rows));
    // Одна бригада ещё едет к другой: часть груза лежит на счёте дороги.
    world.run("2000-02-17");
    let sim = &world.session.sim;
    let assets = world.session.scenario.goods.assets.len() as u32;
    for (book, assets) in [(BookKind::Goods, assets), (BookKind::People, 4)] {
        let mut some = false;
        for asset in 0..assets {
            let accounts = 0..sim.accounts(book).len() as u32;
            let parts = accounts.filter_map(|account| look(&world, book, account, asset));
            let parts = parts.flat_map(|found| found.parts);
            let moved = |part: &Part| matches!(part.source, Source::Brought | Source::Sent);
            let moved: Vec<i64> = parts.filter(moved).map(|part| part.change).collect();
            // Что уехало с одного счёта, приехало на другой, считая и дорогу.
            assert_eq!(moved.iter().sum::<i64>(), 0, "{book:?} {asset}");
            some |= !moved.is_empty();
        }
        assert!(some, "{book:?}");
    }

    let account = |key: &str| &world.forces().organization().formations()[world.unit(key)];
    let contract = |key: &str| look(&world, BookKind::People, account(key).people.0, 2).unwrap();
    let found = contract("west.b23");
    assert_eq!(sources(&found), [Source::Brought, Source::Leave]);
    assert_eq!(found.parts[0].change, 500);
    let found = contract("west.hq");
    let sent = found.parts.iter().find(|part| part.source == Source::Sent);
    assert_eq!(sent.unwrap().change, -500);
    let gone = contract("west.b24");
    assert_eq!(gone.closing, 0);
    assert_eq!(sources(&gone), [Source::Sent, Source::Leave]);

    // Приехали люди, потому что их отправили, а отправили по распоряжению сценария.
    let chain = |found: &Explanation| {
        let mut path = Vec::new();
        let mut causes: &[CauseNode] = &found.causes;
        while let Some(next) = causes.first() {
            path.push(match &next.node {
                Node::Event(event) => match event.kind {
                    EventKind::CargoArrived { .. } => "приехало",
                    EventKind::CargoSent { .. } => "отправлено",
                    EventKind::DirectiveAssessed { .. } => "принято",
                    EventKind::DirectiveIssued { .. } => "приказано",
                    _ => "другое",
                },
                Node::Initial => "сценарий",
                node => panic!("{node:?}"),
            });
            causes = &next.causes;
        }
        path
    };
    let expected = ["приехало", "отправлено", "принято", "приказано", "сценарий"];
    assert_eq!(chain(&contract("west.b23")), expected);
    assert_eq!(chain(&contract("west.hq")), expected[1..]);
}

/// Готовность объясняют и люди, которых передали, и сами распоряжения.
#[test]
fn an_order_explains_the_ability() {
    let rows = "2000-02-01,west.c1,west.b13,hand_over,west.b12,,contract 60,,,,";
    let mut world = World::new(&quiet(rows));
    world.run("2000-03-01");
    let found = |key: &str| {
        let (from, to) = (day("2000-01-02"), day("2000-03-01"));
        let session = &world.session;
        explain_unit(&session.file, world.forces(), world.unit(key), from, to).unwrap()
    };
    let (donor, weak) = (found("west.b13"), found("west.b12"));
    assert_eq!((donor.sent, donor.arrived), (60, 0));
    assert_eq!((weak.sent, weak.arrived), (0, 60));
    for found in [&donor, &weak] {
        assert_eq!(found.orders.len(), 1);
        assert_eq!(found.orders[0].recipient, world.unit("west.b13"));
    }
    let leave = |key: &str| -> i64 {
        let unit = &world.forces().organization().formations()[world.unit(key)];
        let found = (0..4).filter_map(|class| look(&world, BookKind::People, unit.people.0, class));
        let parts = found.flat_map(|found| found.parts);
        let parts = parts.filter(|part| part.source == Source::Leave);
        -parts.map(|part| part.change).sum::<i64>()
    };
    assert_eq!(donor.left, leave("west.b13"));
    assert_eq!(weak.left, leave("west.b12"));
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
