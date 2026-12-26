//! Случайные миры с войсками: ничего не теряется и не появляется, у каждой нехватки есть причина,
//! а прерванный счёт даёт тот же результат.

mod common;

use common::forces::{CLASSES, MACHINES, OUTSIDE, Rules, SUPPLIES, Unit, build};
use lf_core::book::{Asset, BookKind};
use lf_core::id::{GoodId, Id};
use lf_core::journal::{CauseRef, Subject};
use lf_core::num::Share;
use lf_sim::Simulation;
use lf_sim::scenario::BookSetup;
use proptest::prelude::*;
use std::collections::{BTreeMap, BTreeSet};

const DAYS: usize = 24;

fn unit() -> impl Strategy<Value = Unit> {
    use prop::array::uniform2;
    let fight = (-3i32..20, 0i32..20, 0i64..=Share::SCALE);
    (
        0usize..8,
        uniform2(1i64..3000),
        uniform2(0i64..3000),
        uniform2(uniform2(0i64..60)),
        uniform2(0i64..200_000),
        prop::array::uniform3(prop_oneof![Just(0i64), 0i64..60_000]),
        fight,
    )
        .prop_map(
            |(supplier, places, people, machines, stock, import, fight)| Unit {
                supplier,
                places,
                people,
                machines,
                stock,
                import: [import[0], import[1], import[2] / 1000],
                fight,
            },
        )
}

fn rules() -> impl Strategy<Value = Rules> {
    use prop::array::uniform2;
    let share = || 0i64..=Share::SCALE;
    (
        prop::array::uniform6(uniform2(0i64..5000)),
        uniform2((1u32..6, 2u32..9)),
        uniform2((share(), share(), 1u32..30)),
        uniform2(share()),
        prop::option::of(0usize..2),
    )
        .prop_map(|(uses, days, wear, leave, repairers)| Rules {
            uses,
            days,
            wear,
            leave,
            repairers,
        })
}

fn accounts<A: Asset>(setup: &BookSetup<A>) -> u32 {
    setup.accounts.len() as u32
}

/// Сумма остатков на всех счетах, кроме граничного.
fn inside(sim: &Simulation, book: BookKind, accounts: u32, asset: u32) -> i64 {
    let balances = (1..accounts).map(|account| sim.balance(book, account, asset));
    balances.inspect(|balance| assert!(*balance >= 0)).sum()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(1000))]

    #[test]
    fn nothing_is_lost(rules in rules(), units in prop::collection::vec(unit(), 1..9), seed: u64) {
        let scenario = build(&rules, &units);
        let mut sim = Simulation::new(&scenario, seed).unwrap();
        let mut split = Simulation::new(&scenario, seed).unwrap();
        let (goods, people) = (accounts(&scenario.goods), accounts(&scenario.people));
        let machines = |sim: &Simulation| MACHINES.map(|[ready, broken]| {
            let count = |good: GoodId| inside(sim, BookKind::Goods, goods, good.0);
            count(ready) + count(broken)
        });
        // Вместе с граничным счётом: сколько ввезено или уволено, на столько он изменился.
        let all = |sim: &Simulation, book, accounts, asset: usize| {
            let asset = asset as u32;
            inside(sim, book, accounts, asset) + sim.balance(book, OUTSIDE, asset)
        };
        let counted = |sim: &Simulation| CLASSES.map(|class| {
            all(sim, BookKind::People, people, class.index())
        });
        let supplies = |sim: &Simulation| SUPPLIES.map(|good| {
            all(sim, BookKind::Goods, goods, good.index())
        });
        let (tanks, heads) = (machines(&sim), counted(&sim));
        let mut left = supplies(&sim);
        let mut events = BTreeSet::new();
        let mut holders = BTreeMap::new();
        for number in 0..DAYS {
            if number == DAYS / 2 {
                split = Simulation::restore(&scenario, &split.sections()).unwrap();
            }
            let record = sim.step().unwrap();
            prop_assert_eq!(&record, &split.step().unwrap());
            prop_assert_eq!(machines(&sim), tanks);
            prop_assert_eq!(counted(&sim), heads);
            let now = supplies(&sim);
            prop_assert!(now.iter().zip(left).all(|(now, before)| *now <= before));
            left = now;

            events.extend(record.events.iter().map(|event| event.id));
            for episode in record.closed.iter().chain(sim.open_episodes()) {
                if let Subject::Holding(holding) = episode.subject {
                    holders.insert(episode.id, holding.account);
                }
            }
            for episode in record.closed.iter().chain(sim.open_episodes()) {
                prop_assert!(!episode.causes.is_empty() && episode.integral >= 0);
                for cause in &episode.causes {
                    prop_assert!(cause.weight > 0);
                    let known = match cause.source {
                        // Снабжающий стоит в списке раньше, поэтому объяснение не ходит по кругу.
                        CauseRef::Episode(id) => holders[&id] < holders[&episode.id],
                        CauseRef::Event(id) => events.contains(&id),
                        source => source == CauseRef::Initial,
                    };
                    prop_assert!(known);
                }
            }
        }
    }
}
