//! Войска внутри мира: снабжение, расход, поломки, увольнение и причины нехватки.

mod common;

use common::forces::{MACHINES, Rules, Unit, build};
use common::{day, scenario_files, without_command};
use lf_core::book::BookKind;
use lf_core::condition::{Factor, Focus, Term};
use lf_core::date::SimDate;
use lf_core::history::{DayRecord, Metric, SeriesKey, combined_hash};
use lf_core::id::{EquipmentId, FlowId, FormationId, GoodId, Id, InputId, PersonClassId};
use lf_core::journal::{
    CauseRef, Episode, EpisodeKind, Event, EventKind, FlowRef, HoldingRef, Subject,
};
use lf_core::num::{Amount, Share};
use lf_military::org::Formation;
use lf_sim::scenario::{Files, Scenario};
use lf_sim::{Forces, InputAction, Simulation};
use std::collections::BTreeMap;

const FOOD: usize = 0;
const FUEL: usize = 1;

fn world(files: &Files) -> Simulation {
    Simulation::new(&Scenario::from_files(files).unwrap(), 1).unwrap()
}

/// «Два берега» с заменами вида «файл, что, на что». Штабы здесь не командуют: снабжение и
/// состояние проверяются отдельно от распоряжений.
fn changed(changes: &[(&str, &str, &str)]) -> Simulation {
    let mut files = scenario_files("two-banks");
    without_command(&mut files);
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

    let limit = |key: &str| {
        let ability = forces(&sim).ability(unit(&sim, key));
        (forces(&sim).rules().limit(ability), ability[Factor::Supply])
    };
    let (factor, supply) = limit("west.b11");
    assert!(
        factor == Factor::Supply && supply < 0.1,
        "{factor:?} {supply}"
    );
    assert_eq!(limit("east.r11").1, 1.0);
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
    let supply = |sim: &Simulation| forces(sim).ability(unit(sim, "west.b11"))[Factor::Supply];
    let hungry = supply(&sim);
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
    assert!(supply(&sim) > hungry + 0.3);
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
    // Темп ремонта зависит от главного дела бригады, пока идёт измерение, оно не меняется.
    let expected = |level: f64, focus: Focus| {
        let pace = if focus == Focus::Repair { 1.5 } else { 0.75 };
        let wear = |share: Share| share.raw() as f64 / Share::SCALE as f64;
        let share = |(_, class): &(EquipmentId, lf_military::supply::Equipment)| {
            let (rest, active) = (wear(class.wear_rest), wear(class.wear_active));
            let daily = rest * (1.0 - level) + active * level;
            1.0 / (1.0 + daily * f64::from(class.repair_days) / pace)
        };
        classes.iter().map(share).collect::<Vec<f64>>()
    };
    // Участие 0,5 длится с 11 января по 30 июня.
    for (start, level) in [("2000-03-31", 0.5), ("2000-08-31", 0.0)] {
        run(&mut sim, start);
        let focus = forces(&sim).state(brigade).focus;
        let found = share(&mut sim, 90);
        assert_eq!(forces(&sim).state(brigade).focus, focus);
        for (found, wanted) in found.into_iter().zip(expected(level, focus)) {
            assert!((found - wanted).abs() < 0.01, "{found} вместо {wanted}");
        }
    }
}

/// Чинить технику некому: в ремонте скапливается больше машин.
#[test]
fn repair_returns_no_more_than_is_broken() {
    let mut brigade = link(0, 1000, 0);
    brigade.places = [1000, 1];
    brigade.machines = [[0, 14], [0, 0]];
    // За день ломается половина машин, а чинят их быстрее чем за день.
    let mut rules = food_only(0, 0, (1, 2));
    rules.wear = [(500_000, 500_000, 1); 2];
    let mut sim = Simulation::new(&build(&rules, &[brigade]), 1).unwrap();
    let id = FormationId(0);
    let count = |sim: &Simulation| MACHINES[0].map(|good| goods(sim, id, good) / 1000);
    run(&mut sim, "2000-01-05");
    assert_eq!(forces(&sim).state(id).focus, Focus::Repair);
    for _ in 0..10 {
        let [before, _] = count(&sim);
        sim.step().unwrap();
        let [ready, broken] = count(&sim);
        assert_eq!(ready + broken, 14);
        assert!(
            (2 * broken - before).abs() <= 2,
            "вчерашние поломки уже исправлены"
        );
    }
}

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
    // Без ремонтников бригада занята прежде всего ремонтом, поэтому разрыв не девятикратный.
    assert!(few * 5 < usual * 4, "{few} и {usual}");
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

fn million(value: f64) -> i64 {
    (value * 1e6).round() as i64
}

/// Половина техники в ремонте: в понедельник бригада берётся за ремонт, и у события есть причина.
#[test]
fn focus_follows_the_weakest() {
    let mut brigade = link(0, 1000, 1000);
    brigade.places = [1000, 1];
    brigade.machines = [[10, 10], [5, 5]];
    let mut rules = food_only(1, 1, (1, 2));
    rules.wear = [(0, 0, 30); 2];
    let mut sim = Simulation::new(&build(&rules, &[brigade]), 1).unwrap();
    let id = FormationId(0);
    assert_eq!(forces(&sim).state(id).focus, Focus::Study);
    // Мир начинается в субботу 1 января 2000 года.
    let days = run(&mut sim, "2000-01-10");
    let changed = |record: &DayRecord| (record.date, record.events.clone());
    let days = days
        .iter()
        .map(changed)
        .filter(|(_, events)| !events.is_empty());
    let [(date, events)] = &days.collect::<Vec<_>>()[..] else {
        panic!("выбор меняется один раз");
    };
    assert_eq!((*date, date.weekday()), (day("2000-01-03"), 0));
    let event = &events[0];
    let to = Focus::Repair;
    assert_eq!(event.kind, EventKind::FocusChanged { to });
    assert_eq!(event.subject, Subject::Formation(id));
    assert_eq!(event.causes[0].source, CauseRef::Factor(Factor::Equipment));
    // Если починить всё, способность вырастет в √2 раз. Два дня ремонта уже прошли.
    assert!((300_000..=414_214).contains(&event.causes[0].weight));
    assert_eq!(forces(&sim).state(id).focus, to);
}

/// Бои утомляют, покой возвращает силы. Пополнение снижает подготовку штаба, который его принял.
#[test]
fn newcomers_change_the_unit() {
    let mut brigade = link(0, 1, 0);
    brigade.places = [1, 1000];
    brigade.people = [1, 500];
    brigade.import = [0, 0, 100];
    let mut sim = Simulation::new(&build(&food_only(0, 0, (1, 2)), &[brigade]), 1).unwrap();
    let id = FormationId(0);
    let before = *forces(&sim).ability(id);
    assert_eq!(
        (before[Factor::Training], before[Factor::Cohesion]),
        (1.0, 1.0)
    );
    let account = forces(&sim).organization().formations()[id].people;
    sim.step().unwrap();
    let new = sim.balance(BookKind::People, account.0, 1) - 500;
    assert!((90..=110).contains(&new));
    // Новички приходят с подготовкой 0,2 и ещё не знают своей бригады.
    let (new, old) = (new as f64, 501.0);
    let after = forces(&sim).ability(id);
    let expected = (old + 0.2 * new) / (old + new);
    assert!((after[Factor::Training] - expected).abs() < 0.002);
    assert!((after[Factor::Cohesion] - old / (old + new)).abs() < 0.002);
}

#[test]
fn a_year_changes_the_state() {
    let mut sim = changed(&[]);
    let brigade = unit(&sim, "west.b11");
    let start = *forces(&sim).ability(brigade);
    assert!((start[Factor::People] - 0.9).abs() < 0.001);
    assert_eq!(
        (start[Factor::Freshness], start[Factor::Supply]),
        (1.0, 1.0)
    );
    run(&mut sim, "2000-06-30");
    let fight = *forces(&sim).ability(brigade);
    // Участие 0,5 и отдых уравновешиваются: 0,02 · 0,5 против 0,05 · 0,5 · темп отдыха.
    let tired = 1.0 - fight[Factor::Freshness];
    assert!((0.2..0.36).contains(&tired), "{tired}");
    assert!(fight[Factor::Equipment] < start[Factor::Equipment]);
    assert!(fight.value < start.value);
    run(&mut sim, "2000-12-31");
    let rest = *forces(&sim).ability(brigade);
    assert!(rest[Factor::Freshness] > 0.99 && rest[Factor::Training] > fight[Factor::Training]);
    assert!(rest[Factor::Supply] > 0.999_999);
}

/// Ряды подразделений повторяют состояние, а слагаемые за полгода дают всё изменение.
#[test]
fn formation_series_tell_the_state() {
    let mut sim = changed(&[]);
    let keys = sim.series();
    let place = |id: FormationId, metric: Metric| {
        let subject = Subject::Formation(id);
        let key = SeriesKey { subject, metric };
        keys.iter().position(|other| *other == key).unwrap()
    };
    let first = sim.row();
    assert_eq!(first.len(), keys.len());
    let days = run(&mut sim, "2000-06-30");
    let last = &days.last().unwrap().row;
    for (id, formation) in forces(&sim).organization().formations().iter() {
        let ability = forces(&sim).ability(id);
        assert_eq!(last[place(id, Metric::Ability)], million(ability.value));
        for factor in Factor::ALL {
            let column = place(id, Metric::Factor(factor));
            assert_eq!(last[column], million(ability[factor]));
        }
        let focus = Focus::ALL[last[place(id, Metric::Focus)] as usize];
        assert_eq!(focus, forces(&sim).state(id).focus);
        for factor in [Factor::Training, Factor::Cohesion, Factor::Freshness] {
            let column = place(id, Metric::Factor(factor));
            let terms = Term::ALL.into_iter().filter(|term| term.factor() == factor);
            let sum: i64 = terms
                .map(|term| place(id, Metric::Term(term)))
                .map(|column| days.iter().map(|day| day.row[column]).sum::<i64>())
                .sum();
            let gap = last[column] - first[column] - sum;
            assert!(gap.abs() < 200, "{} {factor:?}: {gap}", formation.key);
        }
    }
    let active = place(unit(&sim, "west.b11"), Metric::Activity);
    let level = |date: &str| {
        let mut days = days.iter();
        days.find(|record| record.date == day(date)).unwrap().row[active]
    };
    assert_eq!((level("2000-01-10"), level("2000-01-11")), (0, 500_000));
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
    for (id, formation) in forces(&whole).organization().formations().iter() {
        let known = |sim: &Simulation| (*forces(sim).ability(id), forces(sim).state(id).clone());
        let key = &formation.key;
        assert_eq!(known(&whole), known(&resumed), "{key} сразу после загрузки");
    }
    for _ in 0..30 {
        assert_eq!(whole.step().unwrap(), resumed.step().unwrap());
    }
}

/// Полученное, израсходованное и выданное подчинённым объясняют остаток каждого дня. Люди приходят
/// по потокам сценария и по распоряжениям.
#[test]
fn supply_series_explain_every_balance() {
    let scenario = Scenario::from_files(&scenario_files("two-banks")).unwrap();
    let mut sim = Simulation::new(&scenario, 1).unwrap();
    let keys = sim.series();
    let column = |subject: Subject, metric: Metric| {
        let key = SeriesKey { subject, metric };
        keys.iter().position(|other| *other == key)
    };
    let mut before = sim.row();
    let (mut handed_out, mut arrived, mut moved) = (0, 0, 0);
    for record in run(&mut sim, "2000-03-15") {
        let forces = forces(&sim);
        let structure = forces.organization().structure(record.date);
        let value = |subject, metric| column(subject, metric).map_or(0, |index| record.row[index]);
        let done = |book, flow| value(Subject::Flow(FlowRef { book, flow }), Metric::Done);
        for (id, unit) in forces.organization().formations().iter() {
            for stock in &forces.norms().stocks {
                let holding = |unit: &Formation| {
                    let (book, account) = (BookKind::Goods, unit.goods.0);
                    let asset = stock.good.0;
                    Subject::Holding(HoldingRef {
                        book,
                        account,
                        asset,
                    })
                };
                let own = holding(unit);
                let juniors = structure.supplied(id).iter();
                let given: i64 = juniors
                    .map(|junior| holding(&forces.organization().formations()[*junior]))
                    .map(|junior| value(junior, Metric::Received))
                    .sum();
                let balance = column(own, Metric::Balance).unwrap();
                let imports = scenario.goods.flows.iter();
                let imports = imports.filter(|(_, def)| def.to == Some(unit.goods));
                let imports = imports.filter(|(_, def)| def.asset == stock.good);
                let imports: i64 = imports.map(|(id, _)| done(BookKind::Goods, id)).sum();
                let sum = imports + value(own, Metric::Received) - value(own, Metric::Used) - given;
                assert_eq!(record.row[balance] - before[balance], sum, "{}", unit.key);
                handed_out += given;
            }
            let recruits = scenario.people.flows.iter();
            let recruits = recruits.filter(|(_, def)| def.to == Some(unit.people));
            let came: i64 = recruits.map(|(id, _)| done(BookKind::People, id)).sum();
            let own = record.events.iter();
            let own = own.filter(|event| event.subject == Subject::Formation(id));
            let brought = own.filter_map(|event| match &event.kind {
                EventKind::CargoArrived { items, .. } => Some(items),
                _ => None,
            });
            let people = brought.flatten();
            let people = people.filter(|(item, _)| item.book == BookKind::People);
            let brought: i64 = people.map(|(_, count)| count).sum();
            assert_eq!(
                value(Subject::Formation(id), Metric::Arrived),
                came + brought
            );
            arrived += came;
            moved += brought;
        }
        before.clone_from(&record.row);
    }
    assert!(handed_out > 0 && arrived > 0 && moved > 0);
}

/// Эталон: другое значение означает, что расчёт войск изменился. На всех системах он один.
#[test]
fn golden_forces_hash() {
    let mut sim = changed(&[]);
    let days = run(&mut sim, "2000-04-10");
    let mut hashes = days.last().unwrap().hashes.clone();
    hashes.retain(|(name, _)| ["goods", "people", "forces"].contains(&name.as_str()));
    assert_eq!(hashes.len(), 3);
    let hash = combined_hash(&hashes);
    let hash: String = hash.iter().map(|byte| format!("{byte:02x}")).collect();
    assert_eq!(
        hash,
        "f1f7732ce66737549c6d5975c48023a77e36c40091aef8bfbabdf9670607ef9c"
    );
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
