//! Свойства, которые обязаны выполняться на любом сценарии.

mod common;

use common::{add, add_people, day, flow, goods};
use lf_core::book::BookKind;
use lf_core::history::{Metric, SeriesKey};
use lf_core::id::FlowId;
use lf_core::journal::Subject;
use lf_sim::flow::{FlowDef, Per};
use lf_sim::scenario::Scenario;
use lf_sim::{InputAction, Simulation};
use proptest::prelude::*;
use std::collections::BTreeMap;

type Raw = (u32, u32, i64, u8, i32, i32, u8, u16);

fn build(opening: [i64; 3], people: i64, flows: Vec<Raw>) -> Scenario {
    let opening: Vec<(u32, i64)> = opening.into_iter().zip(1..).map(|(q, a)| (a, q)).collect();
    let mut scenario = goods("2000-02-20", &opening);
    let town = add_people(&mut scenario, people);
    for (from, to, amount, per, starts, length, priority, jitter) in flows {
        // Получатель 4 означает потребление.
        let to = (to != 4).then_some(to);
        if to == Some(from) || (from == 0 && to.is_none()) {
            continue;
        }
        let starts = scenario.start.add_days(starts);
        let def = FlowDef {
            per: match per {
                0 => Per::Day,
                1 => Per::Week,
                2 => Per::Month,
                _ => Per::ThousandPeople(town),
            },
            starts: Some(starts),
            stops: Some(starts.add_days(length)),
            priority,
            jitter,
            ..flow(from, to, amount)
        };
        add(&mut scenario, def);
    }
    scenario
}

fn scenarios() -> impl Strategy<Value = Scenario> {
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
        0i64..5_000,
        prop::collection::vec(raw, 1..12),
    )
        .prop_map(|(opening, people, flows)| build(opening, people, flows))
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
    let mut change: BTreeMap<u32, i64> = BTreeMap::new();
    for (key, value) in series.iter().zip(after) {
        if let (Subject::Flow(flow), Metric::Done) = (key.subject, key.metric)
            && flow.book == BookKind::Goods
        {
            let def = &scenario.goods.flows[flow.flow];
            *change.entry(def.from.0).or_default() -= value;
            if let Some(to) = def.to {
                *change.entry(to.0).or_default() += value;
            }
        }
    }
    for ((key, old), new) in series.iter().zip(before).zip(after) {
        if let Subject::Holding(holding) = key.subject
            && holding.book == BookKind::Goods
        {
            prop_assert!(*new >= 0);
            let expected = change.get(&holding.account).copied().unwrap_or(0);
            prop_assert_eq!(new - old, expected);
        }
    }
    Ok(())
}
