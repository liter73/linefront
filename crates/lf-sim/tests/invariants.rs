//! Свойства, которые обязаны выполняться на любом сценарии.

mod common;

use common::{account, day, empty, info};
use lf_core::book::{Asset, BookKind, PostingKind};
use lf_core::history::{Metric, SeriesKey};
use lf_core::id::{FlowId, Id, PeopleAccountId};
use lf_core::journal::Subject;
use lf_core::num::Amount;
use lf_sim::flow::{FlowDef, Per};
use lf_sim::scenario::{BookSetup, Scenario};
use lf_sim::{InputAction, Simulation};
use proptest::prelude::*;
use std::collections::BTreeMap;

/// Черновик потока: откуда, куда, норма, срок, первый день, длина, приоритет, отклонение.
type Raw = (u32, u32, i64, u8, i32, i32, u8, u16);

/// Книга со счетами world, a, b, c. Внешний счёт отдал миру всё, что есть у остальных.
fn build<A: Asset>(opening: [i64; 3], flows: Vec<Raw>) -> BookSetup<A> {
    let mut setup = BookSetup::default();
    let asset = setup.assets.push(info("asset"));
    let accounts = ["world", "a", "b", "c"].map(|key| setup.accounts.push(account(key)));
    let world = -opening.iter().sum::<i64>();
    setup.opening = accounts
        .into_iter()
        .zip([world].into_iter().chain(opening))
        .map(|(account, raw)| (account, asset, A::Amount::from_raw(raw)))
        .collect();
    let start = day("2000-02-20");
    for (from, to, amount, per, starts, length, priority, jitter) in flows {
        // Получатель 4 означает потребление, оно бывает только у товаров.
        let to = (to != 4).then_some(to);
        let kind = match (from, to) {
            (0, None) => continue,
            (_, None) if A::BOOK != BookKind::Goods => continue,
            (_, None) => PostingKind::Consume,
            (from, Some(to)) if from == to => continue,
            (0, Some(_)) => PostingKind::Import,
            (_, Some(0)) => PostingKind::Export,
            (_, Some(_)) => PostingKind::Transfer,
        };
        let starts = start.add_days(starts);
        setup.flows.push(FlowDef {
            key: format!("f{}", setup.flows.len()),
            name: String::new(),
            kind,
            from: accounts[from as usize],
            to: to.map(|to| accounts[to as usize]),
            asset,
            amount: A::Amount::from_raw(amount),
            per: match per {
                0 => Per::Day,
                1 => Per::Week,
                2 => Per::Month,
                _ => Per::ThousandPeople(PeopleAccountId(1)),
            },
            starts: Some(starts),
            stops: Some(starts.add_days(length)),
            priority,
            jitter,
        });
    }
    setup
}

fn books<A: Asset + std::fmt::Debug>() -> impl Strategy<Value = BookSetup<A>> {
    let raw = (
        0u32..4,
        0u32..5,
        0i64..5_000,
        0u8..4,
        -5i32..15,
        1i32..20,
        0u8..3,
        0u16..=1000,
    );
    (
        prop::array::uniform3(0i64..20_000),
        prop::collection::vec(raw, 0..10),
    )
        .prop_map(|(opening, flows)| build(opening, flows))
}

fn scenarios() -> impl Strategy<Value = Scenario> {
    (books(), books(), books()).prop_map(|(goods, money, people)| Scenario {
        goods,
        money,
        people,
        ..empty("2000-02-20")
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(1000))]

    /// I1–I4 проверяет сам шаг. Здесь добавлены I8, I9 и I11.
    #[test]
    fn world_is_exact_reproducible_and_resumable(scenario in scenarios(), seed: u64, change in 0i64..5_000) {
        let mut whole = Simulation::new(&scenario, seed).unwrap();
        let mut split = Simulation::new(&scenario, seed).unwrap();
        if !scenario.goods.flows.is_empty() {
            let action = InputAction::ChangeFlow {
                flow: Simulation::flow_ref(BookKind::Goods, 0),
                amount: change,
                effective: day("2000-03-03"),
            };
            // Поток, который в этот день не идёт, изменить нельзя.
            let runs = scenario.goods.flows[FlowId(0)].runs_on(day("2000-03-03"));
            prop_assert_eq!(whole.queue_input(action).is_ok(), runs);
            prop_assert_eq!(split.queue_input(action).is_ok(), runs);
        }
        let series = whole.series();
        let mut before = whole.row();
        for number in 0..20 {
            if number == 10 {
                split = Simulation::restore(&scenario, &split.sections()).unwrap();
            }
            let record = whole.step().unwrap();
            prop_assert_eq!(&record, &split.step().unwrap());
            check_parts(&scenario, &series, &before, &record.row)?;
            before = record.row;
        }
    }
}

/// Изменение каждого остатка равно сумме потоков, которые его касаются.
fn check_parts(
    scenario: &Scenario,
    series: &[SeriesKey],
    before: &[i64],
    after: &[i64],
) -> Result<(), TestCaseError> {
    fn ends<A: Asset>(setup: &BookSetup<A>, flow: FlowId) -> (u32, Option<u32>) {
        let def = &setup.flows[flow];
        (def.from.index() as u32, def.to.map(|to| to.index() as u32))
    }
    let mut change: BTreeMap<(BookKind, u32), i64> = BTreeMap::new();
    for (key, value) in series.iter().zip(after) {
        if let (Subject::Flow(flow), Metric::Done) = (key.subject, key.metric) {
            let (from, to) = match flow.book {
                BookKind::Goods => ends(&scenario.goods, flow.flow),
                BookKind::Money => ends(&scenario.money, flow.flow),
                BookKind::People => ends(&scenario.people, flow.flow),
            };
            prop_assert!(*value >= 0);
            *change.entry((flow.book, from)).or_default() -= value;
            if let Some(to) = to {
                *change.entry((flow.book, to)).or_default() += value;
            }
        }
    }
    let mut checked = 0;
    for ((key, old), new) in series.iter().zip(before).zip(after) {
        if let Subject::Holding(holding) = key.subject {
            prop_assert!(*new >= 0);
            let place = (holding.book, holding.account);
            prop_assert_eq!(new - old, change.get(&place).copied().unwrap_or(0));
            checked += 1;
        }
    }
    // По три внутренних счёта в каждой из трёх книг.
    prop_assert_eq!(checked, 9);
    Ok(())
}
