//! Войска внутри мира: снабжение, расход, поломки, увольнение и причины нехватки.

mod common;

use common::forces::{Rules, Unit, build};
use common::{day, scenario_files};
use lf_core::book::BookKind;
use lf_core::date::SimDate;
use lf_core::history::DayRecord;
use lf_core::id::{EquipmentId, FlowId, FormationId, GoodId, Id, InputId, PersonClassId};
use lf_core::journal::{CauseRef, Episode, EpisodeKind, Event, EventKind, HoldingRef, Subject};
use lf_core::num::{Amount, Share};
use lf_sim::scenario::{Files, Scenario};
use lf_sim::{Forces, InputAction, Simulation};
use std::collections::BTreeMap;

const FOOD: usize = 0;
const FUEL: usize = 1;

fn world(files: &Files) -> Simulation {
    Simulation::new(&Scenario::from_files(files).unwrap(), 1).unwrap()
}

/// «Два берега» с заменами вида «файл, что, на что».
fn changed(changes: &[(&str, &str, &str)]) -> Simulation {
    let mut files = scenario_files("two-banks");
    for (file, from, to) in changes {
        let text = String::from_utf8(files[*file].clone()).unwrap();
        assert!(text.contains(from), "в {file} нет «{from}»");
        files.insert((*file).to_owned(), text.replace(from, to).into_bytes());
    }
    world(&files)
}

fn forces(sim: &Simulation) -> &Forces {
    sim.forces().expect("в мире есть войска")
}

fn unit(sim: &Simulation, key: &str) -> FormationId {
    let mut rows = forces(sim).organization().formations().iter();
    rows.find(|(_, formation)| formation.key == key).unwrap().0
}

fn goods(sim: &Simulation, id: FormationId, good: GoodId) -> i64 {
    let account = forces(sim).organization().formations()[id].goods;
    sim.balance(BookKind::Goods, account.0, good.0)
}

fn people(sim: &Simulation, id: FormationId) -> i64 {
    let account = forces(sim).organization().formations()[id].people;
    (0..4)
        .map(|class| sim.balance(BookKind::People, account.0, class))
        .sum()
}

fn run(sim: &mut Simulation, until: &str) -> Vec<DayRecord> {
    let mut days = Vec::new();
    while sim.date() < day(until) {
        days.push(sim.step().unwrap());
    }
    days
}

/// Год без перебоев: вечером у подразделения не хватает до нормы только того, что оно истратило за
/// день.
#[test]
fn stock_settles_at_target() {
    let mut sim = changed(&[]);
    let calm = ["west.b23", "west.c2", "east.r21", "east.d2"].map(|key| unit(&sim, key));
    let food = forces(&sim).norms().stocks[FOOD].good;
    while sim.date() < day("2000-12-31") {
        let days = sim.step().unwrap();
        assert!(days.closed.is_empty());
        for id in calm {
            let target = forces(&sim).targets(id)[FOOD].total();
            let stock = goods(&sim, id, food);
            // Штаб выдал подчинённым вчерашний расход и получит его завтра.
            let served: i64 = served(&sim, id)
                .into_iter()
                .map(|id| people(&sim, id))
                .sum();
            let spent = target - stock;
            let daily = served * 2;
            assert!(
                (0..=daily + daily / 50 + 2).contains(&spent),
                "{} {}: норма {target}, запас {stock}, расход {daily}",
                sim.date(),
                forces(&sim).organization().formations()[id].key
            );
        }
    }
    assert_eq!(sim.open_episodes().count(), 0);
}

/// Подразделение и все, кого оно снабжает.
fn served(sim: &Simulation, id: FormationId) -> Vec<FormationId> {
    let structure = forces(sim).organization().structure(sim.date());
    let mut all = vec![id];
    let mut next = 0;
    while next < all.len() {
        all.extend(structure.supplied(all[next]));
        next += 1;
    }
    all
}

/// Все события и эпизоды, которые мир успел записать.
#[derive(Default)]
struct History {
    events: BTreeMap<u32, Event>,
    episodes: BTreeMap<u32, Episode>,
}

impl History {
    fn of(sim: &Simulation, days: &[DayRecord]) -> Self {
        let mut history = Self::default();
        for record in days {
            for event in &record.events {
                history.events.insert(event.id.0, event.clone());
            }
            for episode in &record.closed {
                history.episodes.insert(episode.id.0, episode.clone());
            }
        }
        for episode in sim.open_episodes() {
            history.episodes.insert(episode.id.0, episode.clone());
        }
        history
    }

    fn deficit(&self, sim: &Simulation, key: &str, good: GoodId) -> &Episode {
        let account = forces(sim).organization().formations()[unit(sim, key)].goods;
        let subject = Subject::Holding(HoldingRef {
            book: BookKind::Goods,
            account: account.0,
            asset: good.0,
        });
        let mut found = self.episodes.values();
        found
            .find(|episode| {
                episode.kind == EpisodeKind::AccountDeficit && episode.subject == subject
            })
            .unwrap_or_else(|| panic!("у «{key}» не было нехватки"))
    }

    /// Идёт от эпизода по самой весомой причине до того, с чего всё началось.
    fn roots(&self, episode: &Episode) -> Vec<CauseRef> {
        let mut roots = Vec::new();
        let mut queue = episode.causes.clone();
        while let Some(cause) = queue.pop() {
            match cause.source {
                CauseRef::Episode(id) => queue.extend(&self.episodes[&id.0].causes),
                CauseRef::Event(id) => queue.extend(&self.events[&id.0].causes),
                root => roots.push(root),
            }
        }
        roots
    }
}

/// Ввоз прекращён: сначала пустеет верхний склад, затем склад корпуса, затем бригада. Причина
/// нехватки в бригаде ведёт к решению игрока.
#[test]
fn stopped_import_reaches_the_brigade() {
    let mut sim = changed(&[]);
    let input = sim
        .queue_input(InputAction::ChangeFlow {
            flow: Simulation::flow_ref(BookKind::Goods, 1),
            amount: 0,
            effective: day("2000-02-01"),
        })
        .unwrap();
    let days = run(&mut sim, "2000-09-01");
    let history = History::of(&sim, &days);
    let fuel = forces(&sim).norms().stocks[FUEL].good;
    let chain = ["west.hq", "west.c1", "west.b11"].map(|key| history.deficit(&sim, key, fuel));
    assert!(chain[0].opened > day("2000-02-01"));
    assert!(chain[0].opened < chain[1].opened && chain[1].opened < chain[2].opened);
    for (lower, upper) in [(chain[1], chain[0]), (chain[2], chain[1])] {
        let source = CauseRef::Episode(upper.id);
        assert!(lower.causes.iter().any(|cause| cause.source == source));
    }
    assert_eq!(history.roots(chain[2]), [CauseRef::Input(input)]);
    assert!(
        history
            .events
            .values()
            .any(|e| e.kind == EventKind::FlowStopped),
        "прекращение ввоза записано событием"
    );
    // На востоке топливо есть, и продовольствие есть у всех.
    let west = |episode: &&Episode| match episode.subject {
        Subject::Holding(holding) => {
            let mut rows = forces(&sim).organization().formations().iter();
            let owner = rows.find(|(_, f)| f.goods.0 == holding.account).unwrap().1;
            holding.asset == fuel.0 && owner.key.starts_with("west.")
        }
        _ => false,
    };
    let mut all = history.episodes.values();
    assert!(all.all(|episode| west(&episode)));
}

/// Когда ввоз возобновился, запасы восстанавливаются, а нехватка закрывается.
#[test]
fn a_shortage_ends_when_the_import_returns() {
    let mut sim = changed(&[(
        "goods_flows.csv",
        "west.supplier,west.hq,fuel,400,day,,,,",
        "west.supplier,west.hq,fuel,400,day,,,2000-02-01,",
    )]);
    let days = run(&mut sim, "2000-08-01");
    let history = History::of(&sim, &days);
    let fuel = forces(&sim).norms().stocks[FUEL].good;
    let brigade = history.deficit(&sim, "west.b11", fuel);
    assert_eq!(
        history.roots(brigade),
        [CauseRef::Initial],
        "так задано сценарием"
    );
    assert!(brigade.closed.is_none());

    let mut sim = changed(&[(
        "goods_flows.csv",
        "west.supplier,west.hq,fuel,400,day,,,,",
        "west.supplier,west.hq,fuel,0,day,,,,",
    )]);
    run(&mut sim, "2000-06-15");
    assert!(sim.open_episodes().count() > 0);
    sim.queue_input(InputAction::ChangeFlow {
        flow: Simulation::flow_ref(BookKind::Goods, 1),
        amount: 1_000_000,
        effective: day("2000-06-16"),
    })
    .unwrap();
    run(&mut sim, "2000-07-15");
    assert_eq!(sim.open_episodes().count(), 0);
    let brigade = unit(&sim, "west.b11");
    let target = forces(&sim).targets(brigade)[FUEL].total();
    assert!(goods(&sim, brigade, fuel) > target / 2);
}

/// Поток на склад войск привозит не больше, чем склад просит.
#[test]
fn import_stops_at_the_target() {
    let mut sim = changed(&[("goods_flows.csv", "fuel,400,", "fuel,90000,")]);
    let top = unit(&sim, "west.hq");
    let fuel = forces(&sim).norms().stocks[FUEL].good;
    for _ in 0..60 {
        sim.step().unwrap();
        assert!(goods(&sim, top, fuel) <= forces(&sim).targets(top)[FUEL].total());
    }
}

/// Поломки и ремонт уравновешивают друг друга, а машин остаётся столько же.
#[test]
fn wear_and_repair_balance() {
    let mut sim = changed(&[
        // Полный штат, и никто не увольняется.
        ("forces_formations.csv", ",0.9,0.85,0.7,0.8", ",1,1,0.7,0.8"),
        ("scenario.toml", "sergeant = 0.12", "sergeant = 0"),
    ]);
    let brigade = unit(&sim, "west.b11");
    let classes: Vec<_> = forces(&sim).norms().equipment.iter().collect();
    let classes: Vec<_> = classes.into_iter().map(|(id, c)| (id, c.clone())).collect();
    let total = |sim: &Simulation, id: EquipmentId| {
        let (_, class) = &classes[id.index()];
        goods(sim, brigade, class.ready) + goods(sim, brigade, class.broken)
    };
    let before: Vec<i64> = classes.iter().map(|(id, _)| total(&sim, *id)).collect();
    let share = |sim: &mut Simulation, days: usize| {
        let mut ready = vec![0i64; classes.len()];
        for _ in 0..days {
            sim.step().unwrap();
            for (sum, (_, class)) in ready.iter_mut().zip(&classes) {
                *sum += goods(sim, brigade, class.ready);
            }
        }
        let all: Vec<i64> = classes.iter().map(|(id, _)| total(sim, *id)).collect();
        assert_eq!(all, before, "машины не появляются и не исчезают");
        let share = |(sum, all): (i64, i64)| sum as f64 / (all * days as i64) as f64;
        ready.into_iter().zip(all).map(share).collect::<Vec<f64>>()
    };
    let expected = |level: f64| {
        let wear = |share: Share| share.raw() as f64 / Share::SCALE as f64;
        let share = |(_, class): &(EquipmentId, lf_military::supply::Equipment)| {
            let (rest, active) = (wear(class.wear_rest), wear(class.wear_active));
            let daily = rest * (1.0 - level) + active * level;
            1.0 / (1.0 + daily * f64::from(class.repair_days))
        };
        classes.iter().map(share).collect::<Vec<f64>>()
    };
    // Участие 0,5 длится с 11 января по 30 июня.
    run(&mut sim, "2000-03-31");
    let busy = share(&mut sim, 90);
    run(&mut sim, "2000-08-31");
    let calm = share(&mut sim, 90);
    for (found, wanted) in [(busy, expected(0.5)), (calm, expected(0.0))] {
        for (found, wanted) in found.into_iter().zip(wanted) {
            assert!((found - wanted).abs() < 0.01, "{found} вместо {wanted}");
        }
    }
}

/// Чинить технику некому: в ремонте скапливается больше машин.
#[test]
fn missing_repairers_slow_the_repair() {
    let ready = |changes: &[(&str, &str, &str)]| {
        let mut sim = changed(changes);
        run(&mut sim, "2000-06-01");
        let good = forces(&sim).norms().equipment[EquipmentId(1)].ready;
        goods(&sim, unit(&sim, "west.b11"), good)
    };
    let few_people = (
        "forces_formations.csv",
        "west.c1,0.9,0.85,0.7,0.8",
        "west.c1,0.1,0.85,0.7,0.8",
    );
    let usual = ready(&[]);
    let few = ready(&[few_people]);
    assert!(few * 3 < usual * 2, "{few} и {usual}");
    let unnamed = ("scenario.toml", "repairers = \"sergeant\"\n", "");
    let (many, few) = (ready(&[unnamed]), ready(&[unnamed, few_people]));
    assert_eq!(
        many, few,
        "если категория не названа, она ни на что не влияет"
    );
}

/// За год уходит названная сценарием доля людей, и все они оказываются на граничном счёте.
#[test]
fn service_ends_by_the_yearly_share() {
    let mut sim = changed(&[]);
    let regiment = unit(&sim, "east.r21");
    let account = forces(&sim).organization().formations()[regiment].people;
    let count = |sim: &Simulation, class: u32| sim.balance(BookKind::People, account.0, class);
    let before: Vec<i64> = (0..4).map(|class| count(&sim, class)).collect();
    run(&mut sim, "2000-12-31");
    let after: Vec<i64> = (0..4).map(|class| count(&sim, class)).collect();
    // Доля считается от тех, кто остался, поэтому за год уходит 1 − e^(−доля).
    for (class, yearly) in [(0, 0.06), (1, 0.12), (2, 0.2), (3, 1.0)] {
        let kept = after[class] as f64 / before[class] as f64;
        let expected = libm::exp(-yearly);
        assert!(
            (kept - expected).abs() < 0.01,
            "{class}: {kept} и {expected}"
        );
    }
    let boundary = sim.balance(BookKind::People, 1, 0);
    assert!(
        boundary > -240,
        "офицеры вернулись на граничный счёт: {boundary}"
    );
}

/// Продовольствие на тысячу человек в день в покое и при полном участии, дни запаса у
/// подразделения и на складе для подчинённых.
fn food_only(rest: i64, active: i64, days: (u32, u32)) -> Rules {
    let mut uses = [[0, 0]; 6];
    uses[0] = [rest, active];
    Rules {
        uses,
        days: [days; 2],
        wear: [(0, 0, 1); 2],
        leave: [0, 0],
        repairers: None,
    }
}

/// Подразделение, которое снабжает предыдущее в списке.
fn link(index: usize, people: i64, stock: i64) -> Unit {
    Unit {
        supplier: index.checked_sub(1).unwrap_or(usize::MAX),
        places: [1, 1],
        people: [people, 0],
        machines: [[0, 0]; 2],
        stock: [stock, 0],
        import: [0, 0, 0],
        fight: (0, 0, 0),
    }
}

const RATION: GoodId = GoodId(0);

/// Штаб раздаёт только запас для подчинённых, а свой оставляет себе, поэтому все остаются без
/// продовольствия в один день.
#[test]
fn a_depot_keeps_its_own_ration() {
    let rules = food_only(10, 10, (2, 2));
    let scenario = build(&rules, &[link(0, 1000, 40), link(1, 1000, 20)]);
    let mut sim = Simulation::new(&scenario, 1).unwrap();
    let mut days = run(&mut sim, "2000-01-04");
    let history = History::of(&sim, &days);
    let depot = history.deficit(&sim, "u0", RATION);
    assert_eq!((depot.opened, depot.integral), (day("2000-01-04"), 10));
    assert_eq!(sim.open_episodes().count(), 1, "сегодня накормлены все");

    days.extend(run(&mut sim, "2000-01-05"));
    let history = History::of(&sim, &days);
    // 10 вчера, 10 не выдано сегодня и 10 не хватило самому штабу.
    assert_eq!(history.deficit(&sim, "u0", RATION).integral, 30);
    let brigade = history.deficit(&sim, "u1", RATION);
    assert_eq!((brigade.opened, brigade.integral), (day("2000-01-05"), 10));
}

/// Склад корпуса опустел, хотя сегодня ему выдали всё: виновата вчерашняя недостача наверху.
#[test]
fn yesterdays_debt_explains_an_empty_depot() {
    let rules = food_only(10, 10, (1, 2));
    let mut top = link(0, 0, 0);
    top.import[0] = 1000;
    let mut scenario = build(&rules, &[top, link(1, 0, 20), link(2, 1000, 10)]);
    scenario.goods.flows[FlowId(0)].starts = Some(day("2000-01-05"));
    let mut sim = Simulation::new(&scenario, 1).unwrap();
    let days = run(&mut sim, "2000-01-08");
    let history = History::of(&sim, &days);
    let [top, corps, brigade] = ["u0", "u1", "u2"].map(|key| history.deficit(&sim, key, RATION));
    let dates = |episode: &Episode| (episode.opened, episode.closed);
    assert_eq!(dates(top), (day("2000-01-04"), Some(day("2000-01-05"))));
    assert_eq!(dates(corps), (day("2000-01-05"), Some(day("2000-01-06"))));
    assert_eq!(dates(brigade), (day("2000-01-05"), Some(day("2000-01-06"))));
    let sources = |episode: &Episode| -> Vec<CauseRef> {
        episode.causes.iter().map(|cause| cause.source).collect()
    };
    assert_eq!(sources(corps), [CauseRef::Episode(top.id)]);
    assert_eq!(sources(brigade), [CauseRef::Episode(corps.id)]);
}

/// Остановка ввоза остаётся причиной, пока запас после неё не восстановился.
#[test]
fn a_past_stop_matters_until_the_stock_is_refilled() {
    // Первая нехватка у бригады, ввоз которой останавливали с 5 по 8 января.
    let shortage = |need: (i64, i64), import: i64, fight: i32| {
        let mut top = link(0, 0, need.1 * 3);
        top.import[0] = import;
        let mut brigade = link(1, 1000, need.1);
        brigade.fight = (fight, 100, Share::SCALE);
        let rules = food_only(need.0, need.1, (1, 3));
        let mut scenario = build(&rules, &[top, brigade]);
        let flow = &mut scenario.goods.flows[FlowId(0)];
        (flow.stops, flow.jitter) = (None, 0);
        let mut sim = Simulation::new(&scenario, 1).unwrap();
        for (amount, date) in [(0, "2000-01-05"), (import, "2000-01-09")] {
            let action = InputAction::ChangeFlow {
                flow: Simulation::flow_ref(BookKind::Goods, 0),
                amount,
                effective: day(date),
            };
            sim.queue_input(action).unwrap();
        }
        let days = run(&mut sim, "2000-03-01");
        let history = History::of(&sim, &days);
        let episode = history.deficit(&sim, "u1", RATION);
        (episode.opened, history.roots(episode))
    };
    // Ввоза хватает только на обычный день, и потерянное за четыре дня не вернулось.
    let (opened, roots) = shortage((10, 20), 10, 10);
    assert_eq!(opened, day("2000-01-13"));
    assert_eq!(roots, [CauseRef::Input(InputId(0))]);
    // Запас успел восстановиться, а потом расход стал больше ввоза.
    let (_, roots) = shortage((10, 40), 30, 20);
    assert_eq!(roots, [CauseRef::Initial]);
}

/// Состояние войск переживает сохранение посреди счёта.
#[test]
fn forces_resume_from_sections() {
    let files = scenario_files("two-banks");
    let scenario = Scenario::from_files(&files).unwrap();
    let mut whole = Simulation::new(&scenario, 1).unwrap();
    run(&mut whole, "2000-02-20");
    let mut resumed = Simulation::restore(&scenario, &whole.sections()).unwrap();
    assert!(
        whole
            .sections()
            .iter()
            .any(|section| section.name == "forces")
    );
    for _ in 0..30 {
        assert_eq!(whole.step().unwrap(), resumed.step().unwrap());
    }
}

#[test]
fn flows_touch_formations_only_by_import() {
    let refused = |file: &str, row: &str, words: [&str; 2]| {
        let mut files = scenario_files("two-banks");
        let text = String::from_utf8(files[file].clone()).unwrap();
        files.insert(file.to_owned(), format!("{text}{row}\n").into_bytes());
        let error = Scenario::from_files(&files).unwrap_err().to_string();
        assert!(words.iter().all(|word| error.contains(word)), "{error}");
    };
    let goods = "goods_flows.csv";
    refused(
        goods,
        "theft,Расход,west.b11,,fuel,1,day,,,,,",
        ["theft", "«west.b11»"],
    );
    refused(
        goods,
        "move,Передача,west.b11,west.b12,fuel,1,day,,,,,",
        ["move", "«west.b11»"],
    );
    let people = "people_flows.csv";
    refused(
        people,
        "away,Уход,west.b11,west.people,contract,1,day,,,,,",
        ["away", "«west.b11»"],
    );
}

/// Штаб без запаса на завтра ничего не сможет раздать: пополнение приходит через день.
#[test]
fn a_depot_holds_at_least_two_days() {
    let refused = |from: &str, to: &str| {
        let mut files = scenario_files("two-banks");
        let text = String::from_utf8(files["scenario.toml"].clone()).unwrap();
        files.insert(
            "scenario.toml".to_owned(),
            text.replace(from, to).into_bytes(),
        );
        Scenario::from_files(&files).unwrap_err().to_string()
    };
    assert!(refused("depot_days = 7", "depot_days = 1").contains("depot_days"));
    assert!(refused("\ndays = 4", "\ndays = 0").contains("days"));
}

#[test]
fn dates_and_classes_are_what_the_tests_expect() {
    let sim = changed(&[]);
    assert_eq!(sim.date(), SimDate::parse("2000-01-01").unwrap());
    assert_eq!(forces(&sim).norms().repairers, Some(PersonClassId(1)));
}
