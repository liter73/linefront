mod common;

use common::{add, add_people, day, flow, goods};
use lf_core::book::{BookKind, PostingKind};
use lf_core::history::{DayRecord, Metric, SeriesKey};
use lf_core::id::{FlowId, Id, PersonClassId};
use lf_core::journal::{CauseRef, EpisodeKind, Event, EventKind, FlowRef, HoldingRef, Subject};
use lf_core::num::{Amount, People};
use lf_core::rng::RngRoot;
use lf_sim::flow::{FlowDef, Per};
use lf_sim::{InputAction, SimError, Simulation};

fn stock(sim: &Simulation, account: u32) -> i64 {
    sim.balance(BookKind::Goods, account, 0)
}

fn run(sim: &mut Simulation, days: u32) -> Vec<DayRecord> {
    (0..days).map(|_| sim.step().unwrap()).collect()
}

fn holding(account: u32) -> Subject {
    Subject::Holding(HoldingRef {
        book: BookKind::Goods,
        account,
        asset: 0,
    })
}

fn flow_subject(id: FlowId) -> Subject {
    Subject::Flow(goods_flow(id))
}

fn goods_flow(flow: FlowId) -> FlowRef {
    FlowRef {
        book: BookKind::Goods,
        flow,
    }
}

#[test]
fn received_goods_move_on_only_next_day() {
    let mut scenario = goods("2000-01-01", &[(1, 100)]);
    add(&mut scenario, flow(1, Some(2), 100));
    add(&mut scenario, flow(2, Some(3), 100));
    let mut sim = Simulation::new(&scenario, 1).unwrap();
    sim.step().unwrap();
    assert_eq!(
        [stock(&sim, 1), stock(&sim, 2), stock(&sim, 3)],
        [0, 100, 0]
    );
    sim.step().unwrap();
    assert_eq!(
        [stock(&sim, 1), stock(&sim, 2), stock(&sim, 3)],
        [0, 0, 100]
    );
}

#[test]
fn import_can_be_forwarded_same_day_because_phase_is_earlier() {
    let mut scenario = goods("2000-01-01", &[]);
    add(&mut scenario, flow(0, Some(1), 100));
    add(&mut scenario, flow(1, Some(2), 60));
    add(&mut scenario, flow(2, None, 25));
    let mut sim = Simulation::new(&scenario, 1).unwrap();
    sim.step().unwrap();
    assert_eq!([stock(&sim, 1), stock(&sim, 2)], [40, 35]);
}

#[test]
fn shortage_is_shared_by_priority_then_by_plan() {
    for (priorities, expected) in [([5, 5], [50, 50]), ([1, 5], [80, 20]), ([5, 1], [20, 80])] {
        let mut scenario = goods("2000-01-01", &[(1, 100)]);
        for (target, priority) in [2, 3].into_iter().zip(priorities) {
            add(
                &mut scenario,
                FlowDef {
                    priority,
                    ..flow(1, Some(target), 80)
                },
            );
        }
        let mut sim = Simulation::new(&scenario, 1).unwrap();
        sim.step().unwrap();
        assert_eq!([stock(&sim, 2), stock(&sim, 3)], expected);
    }
}

#[test]
fn monthly_and_weekly_amounts_are_exact() {
    // 31 января: начальный день, дальше полные февраль (29 дней) и март.
    let mut scenario = goods("2000-01-31", &[]);
    for (target, per) in [(1, Per::Month), (2, Per::Week)] {
        add(
            &mut scenario,
            FlowDef {
                per,
                ..flow(0, Some(target), 100)
            },
        );
    }
    let mut sim = Simulation::new(&scenario, 1).unwrap();
    run(&mut sim, 29);
    assert_eq!(stock(&sim, 1), 100);
    run(&mut sim, 31);
    assert_eq!(stock(&sim, 1), 200);

    // 31 января 2000 года — понедельник, поэтому первая полная неделя заканчивается 13 февраля.
    let mut sim = Simulation::new(&scenario, 1).unwrap();
    run(&mut sim, 6);
    let sunday = stock(&sim, 2);
    run(&mut sim, 7);
    assert_eq!(sim.date(), day("2000-02-13"));
    assert_eq!(stock(&sim, 2) - sunday, 100);
}

#[test]
fn consumption_follows_headcount() {
    let mut scenario = goods("2000-01-01", &[(1, 1_000_000)]);
    let people = add_people(&mut scenario, 500);
    let guests = add_people(&mut scenario, 1000);
    add(
        &mut scenario,
        FlowDef {
            per: Per::ThousandPeople(people),
            ..flow(1, None, 3)
        },
    );
    scenario.people.flows.push(FlowDef {
        key: "arrival".to_owned(),
        name: String::new(),
        kind: PostingKind::Transfer,
        from: guests,
        to: Some(people),
        asset: PersonClassId::from_index(0),
        amount: People::from_raw(500),
        per: Per::Day,
        starts: Some(day("2000-01-05")),
        stops: Some(day("2000-01-06")),
        priority: 5,
        jitter: 0,
    });
    let mut sim = Simulation::new(&scenario, 1).unwrap();
    run(&mut sim, 3);
    // 500 человек × 3 на тысячу = 1,5 в день: за три дня 4,5, выдано 4.
    assert_eq!(stock(&sim, 1), 1_000_000 - 4);
    run(&mut sim, 1);
    // 5 января людей уже тысяча. Половина с прошлых дней не потеряна: 4,5 + 3 = 7,5.
    assert_eq!(stock(&sim, 1), 1_000_000 - 7);
    run(&mut sim, 1);
    assert_eq!(stock(&sim, 1), 1_000_000 - 10);
}

/// world → a → b → расход. Импорт прекращён, дефицит доходит до b по цепочке.
#[test]
fn deficit_is_traced_to_stopped_import() {
    let mut scenario = goods("2000-01-01", &[(1, 30), (2, 10)]);
    let import = add(
        &mut scenario,
        FlowDef {
            stops: Some(day("2000-01-12")),
            ..flow(0, Some(1), 20)
        },
    );
    let supply = add(&mut scenario, flow(1, Some(2), 20));
    let eat = add(&mut scenario, flow(2, None, 20));
    let mut sim = Simulation::new(&scenario, 1).unwrap();
    let records = run(&mut sim, 16);

    let events: Vec<&Event> = records.iter().flat_map(|r| &r.events).collect();
    assert_eq!(events.len(), 1);
    let stop = events[0];
    assert_eq!(stop.kind, EventKind::FlowStopped);
    assert_eq!(stop.subject, flow_subject(import));
    assert_eq!(stop.date, day("2000-01-12"));
    assert_eq!(stop.causes[0].source, CauseRef::Initial);

    let find = |kind, subject| {
        sim.open_episodes()
            .find(|e| e.kind == kind && e.subject == subject)
            .unwrap()
    };
    let deficit_a = find(EpisodeKind::AccountDeficit, holding(1));
    let short_ab = find(EpisodeKind::FlowShortfall, flow_subject(supply));
    let deficit_b = find(EpisodeKind::AccountDeficit, holding(2));
    let short_eat = find(EpisodeKind::FlowShortfall, flow_subject(eat));

    let sources = |links: &[lf_core::journal::CauseLink]| -> Vec<CauseRef> {
        links.iter().map(|l| l.source).collect()
    };
    // Запаса a = 30 хватает на 12 января и половину 13-го.
    assert_eq!(deficit_a.opened, day("2000-01-13"));
    assert_eq!(sources(&deficit_a.causes), [CauseRef::Event(stop.id)]);
    assert_eq!(sources(&short_ab.causes), [CauseRef::Episode(deficit_a.id)]);
    assert_eq!(sources(&deficit_b.causes), [CauseRef::Episode(short_ab.id)]);
    assert_eq!(
        sources(&short_eat.causes),
        [CauseRef::Episode(deficit_b.id)]
    );
    // 13 января не хватило 10, затем по 20 каждый день до 17-го.
    assert_eq!(short_ab.integral, 10 + 20 * 4);
}

#[test]
fn deficit_closes_when_supply_returns() {
    let mut scenario = goods("2000-01-01", &[]);
    add(
        &mut scenario,
        FlowDef {
            starts: Some(day("2000-01-05")),
            ..flow(0, Some(1), 10)
        },
    );
    add(&mut scenario, flow(1, None, 10));
    let mut sim = Simulation::new(&scenario, 1).unwrap();
    let records = run(&mut sim, 6);
    let closed: Vec<_> = records.iter().flat_map(|r| &r.closed).collect();
    assert_eq!(closed.len(), 2);
    for episode in closed {
        assert_eq!(episode.opened, day("2000-01-02"));
        assert_eq!(episode.closed, Some(day("2000-01-05")));
        assert_eq!(episode.integral, 30);
    }
    assert_eq!(sim.open_episodes().count(), 0);
}

/// Норма 3 в месяц: большинство дней без плана. Дефицит не должен дробиться.
#[test]
fn rare_flow_keeps_one_episode() {
    let mut scenario = goods("2000-01-01", &[]);
    add(
        &mut scenario,
        FlowDef {
            per: Per::Month,
            ..flow(1, None, 3)
        },
    );
    let mut sim = Simulation::new(&scenario, 1).unwrap();
    let records = run(&mut sim, 60);
    assert!(records.iter().all(|r| r.closed.is_empty()));
    let ids: Vec<u32> = sim.open_episodes().map(|e| e.id.0).collect();
    assert_eq!(ids, [0, 1]);
}

#[test]
fn player_input_takes_effect_on_its_date_and_is_a_cause() {
    let mut scenario = goods("2000-01-01", &[]);
    let import = add(&mut scenario, flow(0, Some(1), 10));
    add(&mut scenario, flow(1, None, 10));
    let mut sim = Simulation::new(&scenario, 1).unwrap();
    let change = |amount, date: &str| InputAction::ChangeFlow {
        flow: goods_flow(import),
        amount,
        effective: day(date),
    };
    assert!(matches!(
        sim.queue_input(change(0, "2000-01-01")),
        Err(SimError::Input(_))
    ));
    let id = sim.queue_input(change(4, "2000-01-03")).unwrap();
    let first = sim.step().unwrap();
    assert!(first.events.is_empty());
    let second = sim.step().unwrap();
    assert_eq!(second.events.len(), 1);
    assert_eq!(
        second.events[0].kind,
        EventKind::FlowChanged { from: 10, to: 4 }
    );
    assert_eq!(second.events[0].causes[0].source, CauseRef::Input(id));
    assert_eq!(second.events[0].causes[0].weight, 6);
    let deficit = sim
        .open_episodes()
        .find(|e| e.kind == EpisodeKind::AccountDeficit)
        .unwrap();
    assert_eq!(
        deficit.causes[0].source,
        CauseRef::Event(second.events[0].id)
    );
}

/// Иначе действие молча ничего не меняет, а виновником нехватки ошибочно назван сценарий.
#[test]
fn player_input_needs_a_flow_that_runs_on_that_day() {
    let mut scenario = goods("2000-01-01", &[]);
    let import = add(
        &mut scenario,
        FlowDef {
            starts: Some(day("2000-01-05")),
            stops: Some(day("2000-01-10")),
            ..flow(0, Some(1), 10)
        },
    );
    let mut sim = Simulation::new(&scenario, 1).unwrap();
    let change = |date| InputAction::ChangeFlow {
        flow: goods_flow(import),
        amount: 4,
        effective: day(date),
    };
    for (date, hint) in [
        ("2000-01-04", "начинается 2000-01-05"),
        ("2000-01-10", "идёт по 2000-01-09"),
    ] {
        let error = sim.queue_input(change(date)).unwrap_err().to_string();
        assert!(error.contains(hint), "{error}");
    }
    // В первый и в последний день поток уже и ещё идёт, поэтому действие срабатывает.
    sim.queue_input(change("2000-01-05")).unwrap();
    run(&mut sim, 4);
    assert_eq!(stock(&sim, 1), 4);
    sim.queue_input(change("2000-01-09")).unwrap();
}

#[test]
fn jitter_stays_in_range_and_depends_on_seed() {
    let mut scenario = goods("2000-01-01", &[]);
    add(
        &mut scenario,
        FlowDef {
            jitter: 100,
            ..flow(0, Some(1), 10_000)
        },
    );
    let daily = |seed| -> Vec<i64> {
        let mut sim = Simulation::new(&scenario, seed).unwrap();
        let mut last = 0;
        (0..200)
            .map(|_| {
                sim.step().unwrap();
                let now = stock(&sim, 1);
                now - std::mem::replace(&mut last, now)
            })
            .collect()
    };
    let one = daily(1);
    assert!(one.iter().all(|v| (9_000..=11_000).contains(v)));
    assert!(one.iter().any(|v| *v < 9_500) && one.iter().any(|v| *v > 10_500));
    assert_eq!(one, daily(1));
    assert_ne!(one, daily(2));
}

/// Планы считаются частями в несколько нитей. Поток обязан получить своё число, в какую бы часть
/// он ни попал, а мир обязан быть одинаковым при любом числе нитей.
#[test]
fn threads_do_not_matter() {
    let mut scenario = goods("2000-01-01", &[(1, 1_000_000_000)]);
    let count = 3000;
    for index in 0..count {
        add(
            &mut scenario,
            FlowDef {
                jitter: 200,
                ..flow(1, (index % 2 == 0).then_some(2), 10_000)
            },
        );
    }
    let run_on = |threads: usize| {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(threads);
        pool.build()
            .unwrap()
            .install(|| run(&mut Simulation::new(&scenario, 9).unwrap(), 5))
    };
    let days = run_on(1);
    assert_eq!(days, run_on(4));

    let sim = Simulation::new(&scenario, 9).unwrap();
    let keys = sim.series();
    let last = days.last().unwrap();
    let numbers = RngRoot::new(9).family("flow.goods", last.date, "jitter");
    for index in 0..count {
        let key = SeriesKey {
            subject: flow_subject(FlowId(index)),
            metric: Metric::Done,
        };
        let done = last.row[keys.iter().position(|found| *found == key).unwrap()];
        let shift = numbers.stream(u64::from(index)).between(-200, 200);
        assert_eq!(done, 10_000 * (1000 + shift) / 1000, "поток {index}");
    }
}

#[test]
fn overflow_stops_the_simulation() {
    let mut scenario = goods("2000-01-01", &[(1, i64::MAX - 5)]);
    add(&mut scenario, flow(0, Some(1), 10));
    let mut sim = Simulation::new(&scenario, 1).unwrap();
    assert!(matches!(sim.step(), Err(SimError::Day { .. })));
    assert_eq!(sim.step(), Err(SimError::Stopped));
}
