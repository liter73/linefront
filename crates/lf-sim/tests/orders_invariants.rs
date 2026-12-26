//! Случайные распоряжения: исполнимые и нелепые. Мир отвечает на каждое, никто и ничто не
//! пропадает, а прерванный счёт даёт тот же результат.

mod common;

use common::forces::flat;
use common::scenario_files;
use lf_core::book::BookKind;
use lf_core::directive::{CommandKind, Item, Order, OrderKind, Verdict};
use lf_core::id::{EquipmentId, EstablishmentId, FormationId, Id, OrgTypeId, PersonClassId};
use lf_core::journal::{EventKind, Subject};
use lf_military::command::CommandRules;
use lf_military::org::Status;
use lf_sim::Simulation;
use lf_sim::scenario::{NewFormation, PlannedOrder, Scenario};
use proptest::prelude::*;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

const DAYS: i32 = 70;
/// Всё, что приказано до этого дня, к концу счёта обязано закончиться.
const LAST: i32 = 20;

/// «Два берега» без карты: на ней эти войска всё равно никого не двигают.
static WORLD: LazyLock<Scenario> = LazyLock::new(|| {
    let mut scenario = Scenario::from_files(&scenario_files("two-banks")).unwrap();
    let states = scenario.world.as_ref().unwrap().states.clone();
    scenario.world = Some(flat(states));
    scenario
});

/// Заготовка распоряжения. Номера сокращаются до тех, что есть в мире.
#[derive(Debug, Clone)]
struct Draft {
    day: i32,
    kind: OrderKind,
    ids: [usize; 4],
    /// Отдаёт ли его тот, кто вправе.
    lawful: bool,
    items: BTreeMap<usize, i64>,
    until: i32,
}

const KINDS: [OrderKind; 8] = [
    OrderKind::Replenish,
    OrderKind::HandOver,
    OrderKind::Restore,
    OrderKind::Priority,
    OrderKind::Reassign,
    OrderKind::Form,
    OrderKind::Disband,
    OrderKind::Group,
];

fn draft() -> impl Strategy<Value = Draft> {
    let kind = prop::sample::select(KINDS.to_vec());
    let items = prop::collection::btree_map(0usize..8, 1i64..3000, 1..4);
    let ids = prop::array::uniform4(0usize..1000);
    (1..LAST, kind, ids, prop::bool::weighted(0.8), items, 1..30).prop_map(
        |(day, kind, ids, lawful, items, until)| Draft {
            day,
            kind,
            ids,
            lawful,
            items,
            until,
        },
    )
}

fn rules() -> impl Strategy<Value = CommandRules> {
    let share = || 0.0..=1.0;
    let shares = prop::array::uniform5(share());
    let limits = prop::array::uniform4(0.01..0.99f64);
    (0.0..0.2, shares, limits, 1u32..6, 1u32..30).prop_map(
        |(error, [alarm, gap, floor, kept, _], [a, b, c, d], transfer_days, patience_days)| {
            CommandRules {
                error,
                alarm,
                gap,
                floor,
                kept,
                tired: a.max(b) + 0.005,
                rested: a.min(b),
                hungry: c.min(d),
                fed: c.max(d) + 0.005,
                transfer_days,
                patience_days,
            }
        },
    )
}

/// Распоряжения по порядку дат, в том числе те, которые исполнить нельзя.
fn plan(scenario: &Scenario, mut drafts: Vec<Draft>) -> Vec<PlannedOrder> {
    let forces = scenario.forces.as_ref().unwrap();
    let formations = forces.organization.formations();
    let structure = forces.organization.structure(scenario.start);
    let mut count = formations.len();
    drafts.sort_by_key(|draft| draft.day);
    let order = |draft: &Draft, count: usize| {
        let id = |place: usize| FormationId::from_index(draft.ids[place] % count);
        let mut recipient = id(0);
        let chiefs: Vec<FormationId> = match recipient.index() < formations.len() {
            true => structure.chiefs(recipient).collect(),
            false => Vec::new(),
        };
        let chief = chiefs.get(draft.ids[1] % chiefs.len().max(1)).copied();
        let mut issuer = chief.filter(|_| draft.lawful).unwrap_or(id(1));
        let items = draft.items.iter().map(|(number, count)| {
            let item = match number {
                0..4 => Item::People(PersonClassId::from_index(*number)),
                _ => Item::Equipment(EquipmentId::from_index(number - 4)),
            };
            (item, *count)
        });
        let items: Vec<(Item, i64)> = items.collect();
        let mut creates = None;
        let order = match draft.kind {
            OrderKind::Replenish => Order::Replenish { items },
            OrderKind::HandOver => Order::HandOver { to: id(2), items },
            OrderKind::Restore => Order::Restore,
            OrderKind::Priority => Order::Priority,
            OrderKind::Reassign => Order::Reassign {
                kind: CommandKind::ALL[draft.ids[3] % 3],
                senior: id(2),
            },
            OrderKind::Form => {
                if draft.lawful {
                    (issuer, recipient) = (chief.unwrap_or(issuer), chief.unwrap_or(recipient));
                }
                let kinds = forces.types.len();
                creates = Some(NewFormation {
                    key: format!("new{count}"),
                    name: format!("Новое {count}"),
                    kind: OrgTypeId::from_index(draft.ids[2] % kinds),
                    establishment: EstablishmentId::from_index(
                        draft.ids[3] % forces.norms.establishments.len(),
                    ),
                    origin: vec![id(0)],
                });
                let formation = FormationId::from_index(count);
                Order::Form { formation }
            }
            // Того, кто получает ввоз, расформировать не даёт сама проверка сценария.
            OrderKind::Disband if chiefs.is_empty() && recipient.index() < formations.len() => {
                Order::Restore
            }
            OrderKind::Disband => Order::Disband { into: id(2) },
            OrderKind::Group => Order::Group {
                members: vec![id(2), id(3)],
                until: scenario.start.add_days(draft.day + draft.until),
            },
        };
        PlannedOrder {
            date: scenario.start.add_days(draft.day),
            issuer,
            recipient,
            order,
            creates,
        }
    };
    let mut orders = Vec::new();
    for draft in &drafts {
        let planned = order(draft, count);
        count += usize::from(planned.creates.is_some());
        orders.push(planned);
    }
    orders
}

/// Сколько каждого вида людей и каждого класса техники во всём мире вместе с граничными счетами.
fn everything(scenario: &Scenario, sim: &Simulation) -> Vec<i64> {
    let forces = sim.forces().unwrap();
    let new = forces.organization().formations().len()
        - scenario
            .forces
            .as_ref()
            .unwrap()
            .organization
            .formations()
            .len();
    let sum = |book, accounts: usize, asset: u32| -> i64 {
        let accounts = 0..(accounts + new) as u32;
        let balances = accounts.map(|account| (account, sim.balance(book, account, asset)));
        balances
            .inspect(|(account, balance)| assert!(*account < 2 || *balance >= 0))
            .map(|(_, balance)| balance)
            .sum()
    };
    let (people, goods) = (&scenario.people, &scenario.goods);
    let classes = 0..people.assets.len() as u32;
    let classes = classes.map(|class| sum(BookKind::People, people.accounts.len(), class));
    let machines = forces.norms().equipment.iter().map(|(_, class)| {
        let count = |asset| sum(BookKind::Goods, goods.accounts.len(), asset);
        count(class.ready.0) + count(class.broken.0)
    });
    classes.chain(machines).collect()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(200))]

    #[test]
    fn every_order_is_answered_and_nothing_is_lost(
        rules in rules(),
        offices in prop::collection::vec((0u32..12, 0u32..4), 8),
        drafts in prop::collection::vec(draft(), 0..30),
        seed: u64,
    ) {
        let mut scenario = WORLD.clone();
        let types = &mut scenario.forces.as_mut().unwrap().types;
        let kinds: Vec<OrgTypeId> = types.iter().map(|(id, _)| id).collect();
        for (id, (capacity, delay)) in kinds.into_iter().zip(offices) {
            if let Some(headquarters) = &mut types[id].headquarters {
                (headquarters.capacity, headquarters.delay_days) = (capacity, delay);
                headquarters.may = KINDS.to_vec();
            }
        }
        let orders = plan(&scenario, drafts);
        let command = scenario.command.as_mut().unwrap();
        (command.rules, command.orders) = (rules, orders);

        let mut sim = Simulation::new(&scenario, seed).unwrap();
        let mut split = Simulation::new(&scenario, seed).unwrap();
        let all = everything(&scenario, &sim);
        let mut width = sim.series().len();
        let (mut issued, mut done) = (BTreeMap::new(), BTreeSet::new());
        for number in 0..DAYS {
            if number == DAYS / 2 {
                split = Simulation::restore(&scenario, &split.sections()).unwrap();
            }
            let record = sim.step().unwrap();
            prop_assert_eq!(&record, &split.step().unwrap());
            prop_assert_eq!(everything(&scenario, &sim), all.clone());

            let keys = sim.series();
            width += record.added.len();
            prop_assert_eq!((record.row.len(), keys.len()), (width, width));
            prop_assert!(keys.ends_with(&record.added));
            let unique: BTreeSet<_> = keys.iter().collect();
            prop_assert_eq!(unique.len(), width);

            let forces = sim.forces().unwrap();
            prop_assert!(forces.organization().is_whole());
            for (_, formation) in forces.organization().formations().iter() {
                if formation.status == Status::Disbanded {
                    let heads = (0..4).map(|class| sim.balance(BookKind::People, formation.people.0, class));
                    let goods = 0..scenario.goods.assets.len() as u32;
                    let goods = goods.map(|good| sim.balance(BookKind::Goods, formation.goods.0, good));
                    prop_assert!(heads.chain(goods).all(|count| count == 0), "{}", formation.key);
                }
            }
            for event in &record.events {
                prop_assert!(!event.causes.is_empty());
                match &event.kind {
                    EventKind::DirectiveIssued { id, order, .. } => {
                        issued.insert(*id, (event.date, order.clone()));
                    }
                    EventKind::DirectiveAssessed { id, verdict: Verdict::Refused(_) }
                    | EventKind::DirectiveFinished { id, .. } => {
                        prop_assert!(done.insert(*id), "{id:?} закончилось дважды");
                    }
                    _ => {}
                }
                let known = match event.subject {
                    Subject::Formation(id) => id.index() < forces.organization().formations().len(),
                    _ => true,
                };
                prop_assert!(known);
            }
        }
        for (id, (date, order)) in issued {
            let late = date.days() - scenario.start.days() < LAST;
            prop_assert!(!late || done.contains(&id), "{date}: {id:?} {order:?} не закончилось");
        }
    }
}
