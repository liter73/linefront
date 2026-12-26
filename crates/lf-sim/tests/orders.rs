//! Распоряжения внутри мира: дорога, ответ исполнителя, люди и техника в пути, отдых, очередь на
//! складе, слияние и разделение.

mod common;

use common::{day, scenario_files, with_orders};
use lf_core::book::BookKind;
use lf_core::condition::Factor;
use lf_core::date::SimDate;
use lf_core::directive::{Order, OrderKind, Outcome, Refusal, Verdict};
use lf_core::history::{DayRecord, Metric, combined_hash};
use lf_core::id::{DirectiveId, EquipmentId, FormationId, GoodId};
use lf_core::journal::{CauseRef, EpisodeKind, Event, EventKind, HoldingRef, Subject};
use lf_core::num::Share;
use lf_military::org::Status;
use lf_sim::scenario::{Files, Scenario};
use lf_sim::{Forces, Simulation};
use std::collections::BTreeMap;

const OFFICER: u32 = 0;
const CONTRACT: u32 = 2;
/// Сами штабы ничего не решают: проверяется то, что приказал сценарий.
const QUIET: [(&str, &str); 3] = [
    ("gap = 0.05", "gap = 1"),
    ("tired = 0.35", "tired = 1"),
    ("hungry = 0.8", "hungry = 0"),
];

/// «Два берега» с заменами в главном файле и с распоряжениями.
fn files(changes: &[(&str, &str)], orders: &str) -> Files {
    let mut files = scenario_files("two-banks");
    let main = files.get_mut("scenario.toml").unwrap();
    let mut text = String::from_utf8(main.clone()).unwrap();
    for (from, to) in changes {
        assert!(text.contains(from), "нет «{from}»");
        text = text.replace(from, to);
    }
    *main = text.into_bytes();
    if !orders.is_empty() {
        with_orders(&mut files, orders);
    }
    files
}

struct World {
    sim: Simulation,
    days: Vec<DayRecord>,
}

impl World {
    fn new(files: &Files) -> Self {
        let scenario = Scenario::from_files(files).unwrap();
        Self {
            sim: Simulation::new(&scenario, 1).unwrap(),
            days: Vec::new(),
        }
    }

    fn quiet(orders: &str) -> Self {
        Self::new(&files(&QUIET, orders))
    }

    fn run(&mut self, until: &str) -> &mut Self {
        while self.sim.date() < day(until) {
            self.days.push(self.sim.step().unwrap());
        }
        self
    }

    fn forces(&self) -> &Forces {
        self.sim.forces().unwrap()
    }

    fn unit(&self, key: &str) -> FormationId {
        let mut rows = self.forces().organization().formations().iter();
        let found = rows.find(|(_, formation)| formation.key == key);
        found.unwrap_or_else(|| panic!("нет «{key}»")).0
    }

    fn status(&self, key: &str) -> Status {
        self.forces().organization().formations()[self.unit(key)].status
    }

    fn class(&self, key: &str, class: u32) -> i64 {
        let formation = &self.forces().organization().formations()[self.unit(key)];
        self.sim
            .balance(BookKind::People, formation.people.0, class)
    }

    fn people(&self, key: &str) -> i64 {
        (0..4).map(|class| self.class(key, class)).sum()
    }

    /// Исправные и неисправные машины.
    fn machines(&self, key: &str, class: u32) -> [i64; 2] {
        let formation = &self.forces().organization().formations()[self.unit(key)];
        let class = &self.forces().norms().equipment[EquipmentId(class)];
        [class.ready, class.broken].map(|good| self.goods(formation.goods.0, good))
    }

    fn goods(&self, account: u32, good: GoodId) -> i64 {
        self.sim.balance(BookKind::Goods, account, good.0) / 1000
    }

    fn events(&self) -> impl Iterator<Item = &Event> {
        self.days.iter().flat_map(|day| &day.events)
    }

    /// Все записи об одном распоряжении.
    fn story(&self, id: u32) -> Vec<&Event> {
        let about = |event: &&Event| match &event.kind {
            EventKind::DirectiveIssued { id: found, .. }
            | EventKind::DirectiveAssessed { id: found, .. }
            | EventKind::DirectiveFinished { id: found, .. }
            | EventKind::CargoSent { id: found, .. }
            | EventKind::CargoArrived { id: found, .. }
            | EventKind::CargoTurned { id: found, .. } => *found == DirectiveId(id),
            _ => false,
        };
        self.events().filter(about).collect()
    }

    fn verdict(&self, id: u32) -> (SimDate, Verdict) {
        let mut story = self.story(id).into_iter();
        let found = story.find_map(|event| match event.kind {
            EventKind::DirectiveAssessed { verdict, .. } => Some((event.date, verdict)),
            _ => None,
        });
        found.expect("распоряжение дошло")
    }

    fn outcome(&self, id: u32) -> Option<(SimDate, Outcome)> {
        self.story(id)
            .into_iter()
            .find_map(|event| match event.kind {
                EventKind::DirectiveFinished { outcome, .. } => Some((event.date, outcome)),
                _ => None,
            })
    }

    /// Ряд одного показателя подразделения по дням.
    fn series(&self, key: &str, metric: Metric) -> Vec<i64> {
        let subject = Subject::Formation(self.unit(key));
        let keys = self.sim.series();
        let place = keys
            .iter()
            .position(|k| (k.subject, k.metric) == (subject, metric));
        let place = place.expect("такой ряд есть");
        self.days
            .iter()
            .filter_map(|day| day.row.get(place))
            .copied()
            .collect()
    }
}

/// Резерв командования доезжает до бригады через пять дней после ответа, и вся история видна по
/// ссылкам на причины.
#[test]
fn an_order_goes_all_the_way() {
    let row = "2000-02-01,west.hq,west.b23,replenish,,,contract 500; tank 5,,,,";
    let mut world = World::quiet(row);
    world.run("2000-02-01");
    let before = (
        world.class("west.b23", CONTRACT),
        world.machines("west.b23", 0),
    );
    let reserve = world.class("west.hq", CONTRACT);
    let told = [(reserve - 500, 500, 0), (reserve - 500, 500, 500)];

    world.run("2000-02-02");
    assert_eq!(world.verdict(0), (day("2000-02-02"), Verdict::Accepted));
    let left = world.class("west.hq", CONTRACT);
    // За день приходят и уходят единицы людей, поэтому сравнение с запасом.
    assert!((left - told[0].0).abs() < 25, "в резерве {left}");
    assert_eq!(world.outcome(0), None, "люди ещё едут");

    world.run("2000-02-08");
    assert_eq!(world.outcome(0), Some((day("2000-02-07"), Outcome::Done)));
    let after = (
        world.class("west.b23", CONTRACT),
        world.machines("west.b23", 0),
    );
    assert!(
        (after.0 - before.0 - 500).abs() < 10,
        "{before:?} {after:?}"
    );
    let sum = |[ready, broken]: [i64; 2]| ready + broken;
    assert_eq!(sum(after.1), sum(before.1) + 5);
    let arrived = world.series("west.b23", Metric::Arrived);
    let days: Vec<(usize, i64)> = arrived
        .iter()
        .copied()
        .enumerate()
        .filter(|(_, count)| *count > 0)
        .collect();
    let first = (day("2000-02-07").days() - day("2000-01-02").days()) as usize;
    assert_eq!(days, [(first, 500)]);

    // Каждая запись ссылается на предыдущую.
    let story = world.story(0);
    let kinds: Vec<&str> = story
        .iter()
        .map(|event| match event.kind {
            EventKind::DirectiveIssued { .. } => "отдано",
            EventKind::DirectiveAssessed { .. } => "принято",
            EventKind::CargoSent { .. } => "отправлено",
            EventKind::CargoArrived { .. } => "прибыло",
            EventKind::DirectiveFinished { .. } => "исполнено",
            _ => "другое",
        })
        .collect();
    assert_eq!(
        kinds,
        ["отдано", "принято", "отправлено", "прибыло", "исполнено"]
    );
    assert_eq!(story[0].causes[0].source, CauseRef::Initial);
    for pair in story.windows(2) {
        assert_eq!(pair[1].causes[0].source, CauseRef::Event(pair[0].id));
    }
    let (hq, brigade) = (world.unit("west.hq"), world.unit("west.b23"));
    let subjects: Vec<Subject> = story.iter().map(|event| event.subject).collect();
    let expected = [hq, brigade, hq, brigade, brigade].map(Subject::Formation);
    assert_eq!(subjects, expected);
}

/// Каждый отказ называет свою причину.
#[test]
fn a_refusal_names_the_reason() {
    let refused = |rows: &str, id: u32| {
        let mut world = World::quiet(rows);
        world.run("2000-02-10");
        let (_, verdict) = world.verdict(id);
        let Verdict::Refused(refusal) = verdict else {
            panic!("{rows}: {verdict:?}");
        };
        assert_eq!(world.outcome(id), None, "отклонённое не исполняется");
        refusal
    };
    // Бригада полна сил.
    let row = "2000-02-01,west.hq,west.b13,restore,,,,,,,";
    assert_eq!(refused(row, 0), Refusal::NotNeeded);
    // Лишних орудий у командования нет.
    let row = "2000-02-01,west.hq,west.b23,replenish,,,gun 5,,,,";
    assert_eq!(refused(row, 0), Refusal::NothingInReserve);
    // В бригаде 60 % людей, отдавать некого.
    let row = "2000-02-01,west.c2,west.b23,hand_over,west.b22,,contract 100,,,,";
    assert_eq!(refused(row, 0), Refusal::TooWeakMyself);
    // Пока распоряжение шло, бригаду передали другому корпусу.
    let rows = "2000-02-01,west.c2,west.b22,restore,,,,,,,\n\
                2000-02-01,west.hq,west.b22,reassign,west.c1,,,,administrative,,";
    assert_eq!(refused(rows, 0), Refusal::NotMyHeadquarters);
    // Пока распоряжение шло, бригаду расформировали.
    let rows = "2000-02-01,west.c2,west.b22,restore,,,,,,,\n\
                2000-02-01,west.hq,west.b22,disband,west.b23,,,,,,";
    assert_eq!(refused(rows, 0), Refusal::Disbanded);
    // Бригада корпуса ещё сдаёт людей, поэтому корпус расформировать рано.
    let rows = "2000-02-01,west.hq,west.b21,reassign,west.c1,,,,administrative,,\n\
                2000-02-01,west.hq,west.b22,reassign,west.c1,,,,administrative,,\n\
                2000-02-01,west.hq,west.b23,reassign,west.c1,,,,administrative,,\n\
                2000-02-01,west.hq,west.b24,disband,west.b23,,,,,,\n\
                2000-02-02,west.hq,west.c2,disband,west.c1,,,,,,";
    assert_eq!(refused(rows, 4), Refusal::NotAllowed);
}

/// Приказано больше, чем есть в резерве: уезжает то, что есть, а свой штат командование не трогает.
#[test]
fn an_order_can_be_done_in_part() {
    let row = "2000-02-01,west.hq,west.c2,replenish,,,contract 5000,,,,";
    let mut world = World::quiet(row);
    world.run("2000-02-02");
    assert_eq!(world.verdict(0).1, Verdict::InPart);
    let staff = 150;
    let left = world.class("west.hq", CONTRACT);
    assert!(
        (staff - 2..=staff).contains(&left),
        "в штабе осталось {left}"
    );
    world.run("2000-02-07");
    assert_eq!(world.outcome(0), Some((day("2000-02-07"), Outcome::InPart)));
}

/// Груз больше, чем мест: лишние возвращаются, и ни один человек не пропадает.
#[test]
fn a_surplus_goes_back() {
    // Полк отдаёт половину себя, хотя новому полку столько не нужно.
    let rows = "2000-02-01,east.hq,east.a2,form,east.r34,,,34-й полк,regiment,east.tank,east.r31\n\
                2000-02-01,east.hq,east.r31,hand_over,east.r34,,sergeant 210; contract 750,,,,";
    let mut world = World::quiet(rows);
    world.run("2000-02-20");
    let turned = world
        .story(1)
        .into_iter()
        .find_map(|event| match &event.kind {
            EventKind::CargoTurned { to, items, .. } => Some((*to, items.clone())),
            _ => None,
        });
    let (to, items) = turned.expect("лишние поехали назад");
    assert_eq!(to, world.unit("east.r31"));
    // В танковом полку 700 мест для контрактников, приехали 750.
    let back: Vec<(u32, i64)> = items
        .iter()
        .map(|(what, count)| (what.asset, *count))
        .collect();
    assert_eq!(back, [(CONTRACT, 50)]);
    assert_eq!(world.outcome(1).unwrap().1, Outcome::InPart);
    assert!(world.class("east.r34", CONTRACT) > 690);
}

/// Пока люди ехали, их бригаду расформировали. Они возвращаются к тому, кто их отправил.
#[test]
fn nobody_is_lost_if_the_brigade_is_gone() {
    let rows = "2000-02-01,west.hq,west.b24,replenish,,,contract 300; tank 6,,,,\n\
                2000-02-01,west.hq,west.b24,disband,west.b21,,,,,,";
    let mut world = World::quiet(rows);
    world.run("2000-02-07");
    let outcome = world.outcome(0).unwrap().1;
    assert_eq!(outcome, Outcome::Cancelled, "принять некому");
    assert_eq!(world.people("west.b24"), 0);
    world.run("2000-02-20");
    let count = |items: &[(HoldingRef, i64)]| items.iter().map(|(_, count)| *count).collect();
    let story = world.story(0).into_iter();
    let moves: Vec<(Subject, Vec<i64>)> = story
        .filter_map(|event| match &event.kind {
            EventKind::CargoSent { items, .. }
            | EventKind::CargoTurned { items, .. }
            | EventKind::CargoArrived { items, .. } => Some((event.subject, count(items))),
            _ => None,
        })
        .collect();
    let [hq, brigade] = ["west.hq", "west.b24"].map(|key| Subject::Formation(world.unit(key)));
    let all = vec![300, 6000];
    let there_and_back = [(hq, all.clone()), (brigade, all.clone()), (hq, all)];
    assert_eq!(moves, there_and_back);
    assert_eq!(world.status("west.b24"), Status::Disbanded);
}

/// Корпус видит, что бригаду расформировывают, и не шлёт ей пополнение, хотя приказал это не он.
#[test]
fn a_leaving_brigade_needs_nothing() {
    // Корпус решает раз в неделю, поэтому проверяется каждый день недели.
    for order in 1..=7 {
        let date = day("2000-01-31").add_days(order);
        let row = format!("{date},west.hq,west.b23,disband,west.b24,,,,,,");
        let mut world = World::new(&files(&[], &row));
        world.run("2000-03-01");
        let brigade = world.unit("west.b23");
        let asked = |event: &&Event| {
            let kind = &event.kind;
            matches!(kind, EventKind::DirectiveIssued { recipient, .. } if *recipient == brigade)
        };
        // Приказ идёт день, а сводка о том, что бригада всё сдала, ещё два.
        let late = world.events().filter(asked);
        let late = late.filter(|event| event.date >= date.add_days(3));
        assert_eq!(late.count(), 0, "приказ от {date}");
    }
}

/// Штаб судит по сводкам: о том, что случилось вчера, он ещё не знает.
#[test]
fn a_decision_uses_only_the_picture() {
    // Корпус решает раз в неделю, командование приказывает его бригаде за день до этого.
    let probe = World::quiet("");
    let turn = |world: &World, key: &str| {
        let id = world.unit(key).0 as i32;
        let first = day("2000-02-01").days();
        let day = (first..).find(|day| (day + id).rem_euclid(7) == 0).unwrap();
        SimDate::from_days(day)
    };
    let review = turn(&probe, "west.c1");
    let order = review.add_days(-2);
    let row = format!("{order},west.hq,west.b11,hand_over,west.b23,,contract 300,,,,");
    let orders = |rows: &str| {
        let mut world = World::new(&files(&[], rows));
        world.run(&review.add_days(7).to_string());
        let corps = Subject::Formation(world.unit("west.c1"));
        let issued = world.events().filter(|event| event.subject == corps);
        let issued: Vec<(SimDate, EventKind, CauseRef)> = issued
            .filter(|event| matches!(event.kind, EventKind::DirectiveIssued { .. }))
            .map(|event| (event.date, event.kind.clone(), event.causes[0].source))
            .collect();
        (world, issued)
    };
    let (world, told) = orders(&row);
    let brigade = Subject::Formation(world.unit("west.b11"));
    let sent = world.events().any(|event| {
        matches!(event.kind, EventKind::CargoSent { .. })
            && (event.subject, event.date) == (brigade, review.add_days(-1))
    });
    assert!(sent, "триста человек уехали вчера");
    let on = |issued: &[(SimDate, EventKind, CauseRef)],
              date: SimDate|
     -> Vec<(FormationId, OrderKind)> {
        issued
            .iter()
            .filter(|(day, ..)| *day == date)
            .filter_map(|(_, kind, _)| match kind {
                EventKind::DirectiveIssued {
                    recipient, order, ..
                } => Some((*recipient, order.kind())),
                _ => None,
            })
            .collect()
    };
    let (_, calm) = orders("");
    assert_eq!(on(&told, review), on(&calm, review), "корпус ещё не знает");
    // Любое решение ссылается на сводку, которой не меньше двух дней.
    assert!(!told.is_empty());
    for (date, _, cause) in &told {
        let CauseRef::Known { day, value, .. } = cause else {
            panic!("{cause:?}");
        };
        assert!(date.days() - day.days() >= 2, "{date}: сводка от {day}");
        assert!((0..=Share::SCALE).contains(value));
    }
}

/// Уставшую бригаду выводят на отдых, и она возвращается сама, когда восстановит силы.
#[test]
fn rest_ends_by_itself() {
    let mut world = World::new(&files(&[], ""));
    world.run("2000-06-30");
    let rested = world.events().find_map(|event| match &event.kind {
        EventKind::DirectiveIssued {
            id,
            recipient,
            order: Order::Restore,
        } => Some((*id, *recipient, event.causes[0].source)),
        _ => None,
    });
    let (id, brigade, cause) = rested.expect("кто-то устал");
    let CauseRef::Known {
        about,
        factor,
        value,
        ..
    } = cause
    else {
        panic!("{cause:?}");
    };
    assert_eq!((about, factor), (brigade, Factor::Freshness));
    assert!(value <= Share::SCALE * 65 / 100, "запас сил {value}");
    let (from, verdict) = world.verdict(id.0);
    assert_eq!(verdict, Verdict::Accepted);
    let (until, outcome) = world.outcome(id.0).expect("отдых закончился");
    assert_eq!(outcome, Outcome::Done);
    let length = until.days() - from.days();
    assert!((7..60).contains(&length), "отдых длился {length} дней");

    let key = world.forces().organization().formations()[brigade]
        .key
        .clone();
    let first = day("2000-01-02").days();
    let place = |date: SimDate| (date.days() - first) as usize;
    let level = world.series(&key, Metric::Activity);
    let status = world.series(&key, Metric::Status);
    assert!(level[place(from) - 1] > 0, "до отдыха бригада воевала");
    assert!(
        level[place(from)..place(until)]
            .iter()
            .all(|level| *level == 0)
    );
    assert!(
        status[place(from)..place(until)]
            .iter()
            .all(|status| *status == Status::Restoring as i64)
    );
    assert_eq!(status[place(until)], Status::Active as i64);
}

/// Припасов на всех не хватает: сначала получает тот, кого приказано снабжать раньше.
#[test]
fn priority_is_served_first() {
    let mut changed = files(&QUIET, "2000-02-20,west.c1,west.b11,priority,,,,,,,");
    let flows = String::from_utf8(changed["goods_flows.csv"].clone()).unwrap();
    let flows = flows.replace("west.hq,food,150", "west.hq,food,30");
    changed.insert("goods_flows.csv".to_owned(), flows.into_bytes());
    let mut world = World::new(&changed);
    world.run("2000-02-21");
    let supplied = |world: &World, key: &str| world.forces().state(world.unit(key)).supplied();
    assert!(supplied(&world, "west.b11") < 0.9, "запасы кончились");
    world.run("2000-03-20");
    let (first, other) = (supplied(&world, "west.b11"), supplied(&world, "west.b12"));
    assert!(first > other + 0.2, "{first} и {other}");
    let done = world.outcome(0).map(|(_, outcome)| outcome);
    assert_eq!(done, Some(Outcome::Done), "обеспеченность дошла до порога");
}

/// Две бригады сливаются в новую, она собирается и начинает числиться обычной.
#[test]
fn two_brigades_merge_into_a_new_one() {
    let rows = "2000-02-01,west.hq,west.c2,form,west.b25,,,25-я бригада,brigade,west.mech,west.b22 west.b23\n\
                2000-02-03,west.hq,west.b22,disband,west.b25,,,,,,\n\
                2000-02-03,west.hq,west.b23,disband,west.b25,,,,,,";
    let mut world = World::quiet(rows);
    let total = |world: &World| -> i64 {
        ["west.b22", "west.b23", "west.c2"]
            .map(|key| world.people(key))
            .iter()
            .sum()
    };
    world.run("2000-02-01");
    let base = world.days.last().unwrap().row.len();
    assert_eq!(world.status("west.b25"), Status::Forming);
    let organization = world.forces().organization();
    assert!(
        !organization.exists(world.unit("west.b25"), day("2000-02-01")),
        "распоряжение ещё идёт"
    );
    let added = &world.days.last().unwrap().added;
    assert!(!added.is_empty() && base == world.sim.series().len());
    let before = total(&world);

    world.run("2000-02-04");
    assert_eq!(world.status("west.b22"), Status::Disbanding);
    assert_eq!(world.people("west.b22"), 0, "все в дороге");
    world.run("2000-02-20");
    for key in ["west.b22", "west.b23"] {
        assert_eq!(world.status(key), Status::Disbanded);
        assert_eq!((world.people(key), world.machines(key, 0)), (0, [0, 0]));
    }
    assert_eq!(world.status("west.b25"), Status::Active, "людей хватает");
    let organization = world.forces().organization();
    assert_eq!(
        organization.successors(world.unit("west.b22")),
        [world.unit("west.b25")]
    );
    let merged = world.people("west.b25");
    assert!((3800..=4000).contains(&merged), "в новой бригаде {merged}");
    // Кому не хватило мест, теперь в резерве корпуса. За месяц уволились немногие.
    let after = world.people("west.b25") + world.people("west.c2");
    assert!((0..60).contains(&(before - after)), "{before} {after}");
    // Приходят не чужими людьми: часть слаженности сохранилась.
    let state = world.forces().state(world.unit("west.b25"));
    assert!((0.3..0.6).contains(&state.cohesion), "{}", state.cohesion);
    assert!(state.training[CONTRACT as usize] > 0.45);
}

/// Бригада делится: новая получает своих людей от старой, хотя та становится слабее порога.
#[test]
fn a_brigade_splits() {
    let rows = "2000-02-01,west.hq,west.c1,form,west.b15,,,15-я бригада,brigade,west.mech,west.b11\n\
                2000-02-02,west.c1,west.b11,hand_over,west.b15,,officer 150; sergeant 330; contract 1300; tank 12,,,,";
    let mut world = World::quiet(rows);
    world.run("2000-02-20");
    assert_eq!(world.verdict(1).1, Verdict::Accepted);
    assert!((147..=150).contains(&world.class("west.b15", OFFICER)));
    let tanks: i64 = world.machines("west.b15", 0).iter().sum();
    assert_eq!(tanks, 12);
    // Собрать её до порога нечем, поэтому через два месяца штаб перестаёт ждать.
    assert_eq!(world.status("west.b15"), Status::Forming);
    let level = world.series("west.b15", Metric::Activity);
    assert!(level.iter().all(|level| *level == 0));
    world.run("2000-04-10");
    assert_eq!(world.status("west.b15"), Status::Active);
    assert_eq!(world.outcome(0).unwrap().1, Outcome::InPart);
}

/// Временная группа собирается по распоряжению и расходится в свой день.
#[test]
fn a_group_lasts_until_its_day() {
    let row = "2000-02-01,east.hq,east.d3,group,east.r11 east.r12,2000-03-01,,,,,";
    let mut world = World::quiet(row);
    let chief = |world: &World| {
        let structure = world.forces().organization().structure(world.sim.date());
        structure.chief(world.unit("east.r11"))
    };
    world.run("2000-02-02");
    assert_eq!(chief(&world), Some(world.unit("east.d1")));
    world.run("2000-02-03");
    assert_eq!(chief(&world), Some(world.unit("east.d3")));
    world.run("2000-03-01");
    assert_eq!(chief(&world), Some(world.unit("east.d1")));
    assert_eq!(world.outcome(0), Some((day("2000-03-01"), Outcome::Done)));
}

/// Перегрузка штаба записана одним эпизодом, и у неё есть причина.
#[test]
fn an_overloaded_headquarters_is_on_record() {
    let slow = (
        "key = \"corps\"\nname = \"корпус\"\nparents = [\"command\"]\ncapacity = 8",
        "key = \"corps\"\nname = \"корпус\"\nparents = [\"command\"]\ncapacity = 2",
    );
    let mut world = World::new(&files(&[slow, QUIET[0], QUIET[1], QUIET[2]], ""));
    world.run("2000-03-01");
    let corps = Subject::Formation(world.unit("west.c1"));
    let mut open = world.sim.open_episodes();
    let episode =
        open.find(|episode| (episode.kind, episode.subject) == (EpisodeKind::Overload, corps));
    let episode = episode.expect("пять бригад на две сводки в день");
    assert_eq!(episode.causes[0].source, CauseRef::Initial);
    let load = world.series("west.c1", Metric::Overload);
    assert!(load.last().unwrap() > &0);
    let age = |world: &World| world.series("west.c1", Metric::ReportAge).last().copied();
    let mut usual = World::quiet("");
    usual.run("2000-03-01");
    assert_eq!(usual.series("west.c1", Metric::Overload).last(), Some(&0));
    assert!(age(&world) > age(&usual), "сводки ждут очереди");
}

/// Полгода со штабами: никто не получает больше, чем положено, и распоряжений немного.
#[test]
fn nothing_is_ordered_twice() {
    let mut world = World::new(&files(&[], ""));
    let brigades = [
        "west.b11", "west.b12", "west.b13", "west.b14", "west.b21", "west.b22", "west.b23",
        "west.b24",
    ];
    let places: BTreeMap<&str, i64> = brigades
        .iter()
        .map(|key| {
            let forces = world.forces();
            let staff = forces.organization().formations()[world.unit(key)].establishment;
            let places = &forces.norms().establishments[staff].people;
            (*key, places.iter().map(|(_, count)| count).sum())
        })
        .collect();
    while world.sim.date() < day("2000-07-01") {
        let next = world.sim.date().next().to_string();
        world.run(&next);
        for key in brigades {
            assert!(world.people(key) <= places[key], "{next}: {key}");
        }
    }
    let issued = world
        .events()
        .filter(|event| matches!(event.kind, EventKind::DirectiveIssued { .. }));
    let count = issued.count();
    println!("распоряжений за полгода: {count}");
    assert!((10..150).contains(&count), "распоряжений {count}");
    let turned = world
        .events()
        .filter(|event| matches!(event.kind, EventKind::CargoTurned { .. }));
    assert_eq!(turned.count(), 0, "лишнего не возили");
}

/// Год со штабами: самые слабые бригады и полки поднимаются почти до порога боеспособности и там
/// остаются, а сосед, который помог, не получает то же самое обратно.
#[test]
fn manning_grows_and_does_not_swing() {
    let mut world = World::new(&files(&[], ""));
    let forces = world.forces();
    let structure = forces.organization().structure(world.sim.date());
    let all = forces.organization().formations().iter();
    let fighting = all.filter(|(id, _)| structure.juniors(*id).is_empty());
    let units: Vec<(String, i64)> = fighting
        .map(|(_, unit)| {
            let places = &forces.norms().establishments[unit.establishment].people;
            let places = places.iter().map(|(_, count)| count).sum();
            (unit.key.clone(), places)
        })
        .collect();
    let weakest = |world: &World| {
        let mannings = units
            .iter()
            .map(|(key, places)| world.people(key) as f64 / *places as f64);
        mannings.fold(1.0, f64::min)
    };
    assert!(weakest(&world) < 0.65);

    world.run("2000-06-30");
    while world.sim.date() < day("2000-12-31") {
        let next = world.sim.date().next().to_string();
        world.run(&next);
        assert!(weakest(&world) > 0.7, "{next}: {}", weakest(&world));
    }

    let helps = world.events().filter_map(|event| match &event.kind {
        EventKind::DirectiveIssued {
            recipient,
            order: Order::HandOver { to, items },
            ..
        } => Some((event.date, *recipient, *to, items)),
        _ => None,
    });
    let helps: Vec<_> = helps.collect();
    assert!(!helps.is_empty());
    for (date, donor, weak, items) in &helps {
        let back = helps.iter().find(|(later, from, to, others)| {
            let soon = later > date && *later < date.add_days(90);
            let same = |item| others.iter().any(|(other, _)| other == item);
            soon && (from, to) == (weak, donor) && items.iter().any(|(item, _)| same(item))
        });
        assert_eq!(back, None, "{date}: {donor:?} → {weak:?}");
    }
}

const REORGANIZATION: &str = "\
2000-02-01,west.hq,west.c2,form,west.b25,,,25-я бригада,brigade,west.mech,west.b22 west.b23
2000-02-03,west.hq,west.b22,disband,west.b25,,,,,,
2000-02-03,west.hq,west.b23,disband,west.b25,,,,,,
2000-03-01,east.hq,east.d3,group,east.r11 east.r12,2000-04-01,,,,,
2000-04-20,east.hq,east.a2,form,east.d4,,,4-я дивизия,division,east.division,
2000-04-25,east.hq,east.r33,reassign,east.d4,,,,administrative,,";

/// Год с распоряжениями продолжается из сохранения день в день, в том числе с новыми
/// подразделениями, и на любом компьютере одинаков.
#[test]
fn a_year_with_command() {
    let scenario = Scenario::from_files(&files(&[], REORGANIZATION)).unwrap();
    let mut whole = Simulation::new(&scenario, 1).unwrap();
    let mut resumed = Simulation::new(&scenario, 1).unwrap();
    let mut last = None;
    while whole.date() < day("2000-12-31") {
        if whole.date().days() % 23 == 0 {
            let keys = whole.series();
            resumed = Simulation::restore(&scenario, &whole.sections()).unwrap();
            assert_eq!(resumed.series(), keys);
            assert_eq!(resumed.sections(), whole.sections());
        }
        let record = whole.step().unwrap();
        assert_eq!(record.row.len(), whole.series().len());
        assert_eq!(record, resumed.step().unwrap(), "{}", whole.date());
        last = Some(record);
    }
    let hash = combined_hash(&last.unwrap().hashes);
    let hash: String = hash.iter().map(|byte| format!("{byte:02x}")).collect();
    assert_eq!(
        hash,
        "b2c6baaab6d797e2d56de1a3f0a2cd6c05451c9a0c8f8fe5f10ed7efee06b70c"
    );
}
