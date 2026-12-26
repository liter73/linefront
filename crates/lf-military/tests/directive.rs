//! Что штаб решает по сводкам.

mod common;

use common::rules;
use lf_core::condition::Factor;
use lf_core::date::SimDate;
use lf_core::directive::{Item, Order, OrderKind};
use lf_core::id::{DirectiveId, EquipmentId, EventId, FormationId, PersonClassId};
use lf_core::journal::CauseRef;
use lf_core::rng::RngRoot;
use lf_military::command::{CommandRules, Count, Desk, Report};
use lf_military::directive::{Decision, Directive, Office, Stage};
use std::collections::BTreeMap;

const SOLDIERS: Item = Item::People(PersonClassId(0));
const TANKS: Item = Item::Equipment(EquipmentId(0));
const HQ: FormationId = FormationId(0);
const ALL: [OrderKind; 4] = [
    OrderKind::Replenish,
    OrderKind::HandOver,
    OrderKind::Restore,
    OrderKind::Priority,
];
/// Штабу 1000 мест каждого вида кажется достаточно, чтобы доли читались как проценты.
const PLACES: i64 = 1000;

fn day(days: i32) -> SimDate {
    SimDate::from_days(days)
}

/// Подразделение, каким его видит штаб: люди, танки, обеспеченность, усталость.
#[derive(Clone, Copy)]
struct Seen(i64, i64, f64, f64);

const FULL: Seen = Seen(PLACES, PLACES, 1.0, 0.0);

/// Штаб, который сегодня прочитал обо всех подчинённых. Они получают номера 1, 2, 3…
struct Case {
    rules: CommandRules,
    may: Vec<OrderKind>,
    seen: Vec<Seen>,
    reserve: BTreeMap<Item, i64>,
    orders: Vec<Directive>,
    /// У кого из подчинённых есть свой штаб.
    offices: Vec<FormationId>,
}

impl Case {
    fn new(seen: &[Seen]) -> Self {
        Self {
            rules: rules(),
            may: ALL.to_vec(),
            seen: seen.to_vec(),
            reserve: BTreeMap::new(),
            orders: Vec::new(),
            offices: Vec::new(),
        }
    }

    fn reserve(mut self, item: Item, count: i64) -> Self {
        self.reserve.insert(item, count);
        self
    }

    fn order(mut self, recipient: u32, order: Order, stage: Stage) -> Self {
        self.orders.push(Directive {
            id: DirectiveId(self.orders.len() as u32),
            issuer: HQ,
            recipient: FormationId(recipient),
            moves: order.items().to_vec(),
            order,
            stage,
            event: EventId(0),
        });
        self
    }

    /// Решения штаба в день 100. Сводки описывают вечер дня 99 и прочитаны без ошибки, но штаб
    /// этого не знает.
    fn review(&self) -> Vec<Decision> {
        let mut desk = Desk::default();
        let ids: Vec<FormationId> = (1..=self.seen.len() as u32).map(FormationId).collect();
        for (id, Seen(people, machines, supply, load)) in ids.iter().zip(&self.seen) {
            let count = |have| Count { have, norm: PLACES };
            let report = Report {
                about: *id,
                day: day(99),
                people: vec![count(*people)],
                machines: vec![count(*machines)],
                supply: *supply,
                load: *load,
            };
            desk.send(report, day(100));
        }
        let noise = RngRoot::new(1).family("command", day(100), "report");
        let noise = |id: FormationId| noise.stream(u64::from(id.0));
        desk.read(day(100), 100, &ids, &rules(), noise);
        let office = Office {
            rules: &self.rules,
            may: &self.may,
            desk: &desk,
            reserve: self.reserve.clone(),
            orders: self.orders.iter().collect(),
            supplied: &ids[..ids.len().min(3)],
            offices: &self.offices,
            date: day(100),
        };
        office.review()
    }

    /// Решения одного вида: кому и что.
    fn of(&self, kind: OrderKind) -> Vec<(u32, Order)> {
        let decisions = self.review().into_iter();
        let same = decisions.filter(|decision| decision.order.kind() == kind);
        same.map(|decision| (decision.recipient.0, decision.order))
            .collect()
    }
}

fn soldiers(count: i64) -> Order {
    Order::Replenish {
        items: vec![(SOLDIERS, count)],
    }
}

fn hand_over(to: u32, count: i64) -> Order {
    Order::HandOver {
        to: FormationId(to),
        items: vec![(SOLDIERS, count)],
    }
}

fn staffed(people: i64) -> Seen {
    Seen(people, PLACES, 1.0, 0.0)
}

/// Распоряжение, которое исполняли пять дней.
fn over(until: i32) -> Stage {
    Stage::Over {
        from: day(until - 5),
        until: day(until),
    }
}

fn refused(on: i32) -> Stage {
    Stage::Refused(day(on))
}

/// Резерв идёт самому слабому, пока его нехватка не закрыта, потом следующему.
#[test]
fn the_weakest_is_filled_first() {
    let case = Case::new(&[staffed(800), staffed(600), staffed(970)]).reserve(SOLDIERS, 500);
    assert_eq!(
        case.of(OrderKind::Replenish),
        [(1, soldiers(100)), (2, soldiers(400))]
    );
    let cause = case.review()[0].cause;
    assert_eq!(
        cause,
        CauseRef::Known {
            about: FormationId(1),
            day: day(99),
            factor: Factor::People,
            value: 800_000,
        }
    );
}

/// Люди и машины едут одним распоряжением.
#[test]
fn one_order_carries_everything() {
    let case = Case::new(&[Seen(600, 700, 1.0, 0.0), FULL])
        .reserve(SOLDIERS, 1000)
        .reserve(TANKS, 1000);
    let items = vec![(SOLDIERS, 400), (TANKS, 300)];
    assert_eq!(
        case.of(OrderKind::Replenish),
        [(1, Order::Replenish { items })]
    );
}

/// Штаб не отвечает на мелочь и на разницу, которую могла дать неточная сводка.
#[test]
fn small_and_doubtful_gaps_wait() {
    let mut case = Case::new(&[staffed(955), FULL]).reserve(SOLDIERS, 1000);
    assert!(case.review().is_empty(), "не хватает 4,5 %");
    case.seen[0] = staffed(930);
    assert_eq!(case.of(OrderKind::Replenish), [(1, soldiers(70))]);
    // Две средние ошибки сводки, которой один день, — 20 %.
    case.rules.error = 0.1;
    case.seen[0] = staffed(900);
    assert!(case.review().is_empty(), "не хватает 10 %");
}

/// Ради горстки людей распоряжение не пишут: резерв копится до 5 % штата.
#[test]
fn a_handful_is_not_sent() {
    let case = |reserve| Case::new(&[staffed(600), FULL]).reserve(SOLDIERS, reserve);
    assert!(case(49).of(OrderKind::Replenish).is_empty());
    assert_eq!(case(50).of(OrderKind::Replenish), [(1, soldiers(50))]);
}

/// Отправленное уже считается, поэтому второй раз то же самое не заказывают.
#[test]
fn what_is_on_the_way_counts() {
    let seen = [staffed(600), FULL];
    let sent = |stage| {
        let case = Case::new(&seen).reserve(SOLDIERS, 1000);
        case.order(1, soldiers(300), stage).of(OrderKind::Replenish)
    };
    let rest = [(1, soldiers(100))];
    assert_eq!(sent(Stage::Road(day(101))), rest);
    assert_eq!(sent(Stage::Running(day(98))), rest);
    // Закончено сегодня, а сводка описывает вчерашний вечер: пополнения в ней ещё нет.
    assert_eq!(sent(over(100)), rest);
    // Сводка моложе исполнения: в ней всё, что пришло.
    assert_eq!(sent(over(99)), [(1, soldiers(400))]);
}

/// Отдавший виден сразу, получивший только через дорогу. Ушедшее не вычитают дважды.
#[test]
fn both_ends_of_a_transfer_are_seen_apart() {
    let sent = |stage| {
        let case = Case::new(&[staffed(700), staffed(900)]).reserve(SOLDIERS, 1000);
        case.order(2, hand_over(1, 100), stage)
            .of(OrderKind::Replenish)
    };
    // Ещё не дошло: сосед отдаст сто человек, и его тоже придётся пополнить.
    let later = [(1, soldiers(200)), (2, soldiers(200))];
    assert_eq!(sent(Stage::Road(day(101))), later);
    // Уехали вчера: в сводке соседа их уже нет.
    let now = [(1, soldiers(200)), (2, soldiers(100))];
    assert_eq!(sent(Stage::Running(day(99))), now);
    let seen = [(1, soldiers(300)), (2, soldiers(100))];
    assert_eq!(sent(over(99)), seen);
}

/// Резерва нет, поэтому штаб просит сильного соседа поднять слабого до порога, но не ниже порога
/// у себя.
#[test]
fn a_strong_neighbour_is_asked() {
    let mut case = Case::new(&[staffed(700), staffed(870), staffed(950)]);
    assert_eq!(case.of(OrderKind::HandOver), [(3, hand_over(1, 100))]);
    let cause = case.review()[0].cause;
    let weak = matches!(
        cause,
        CauseRef::Known {
            about: FormationId(1),
            value: 700_000,
            ..
        }
    );
    assert!(weak, "причина — тот, кому не хватает");
    case.seen[2] = staffed(880);
    assert_eq!(case.of(OrderKind::HandOver), [(3, hand_over(1, 80))]);
    // Слабых нет: 80 % достаточно.
    case.seen[0] = staffed(800);
    assert!(case.of(OrderKind::HandOver).is_empty());
}

/// Возле порога людей не гоняют туда и обратно: и нехватка, и излишек должны быть больше того, что
/// могла дать неточная сводка. Здесь две её средние ошибки меньше 5 %, поэтому порог — 5 %.
#[test]
fn neighbours_do_not_trade_trifles() {
    let asked = |weak, strong| {
        let case = Case::new(&[staffed(weak), staffed(strong)]);
        case.of(OrderKind::HandOver)
    };
    assert!(asked(755, 1000).is_empty(), "до порога 4,5 %");
    assert!(asked(600, 845).is_empty(), "лишних 4,5 %");
    assert_eq!(asked(740, 860), [(2, hand_over(1, 60))]);
}

/// Штаб раздаёт своё подчинённым сам, поэтому просят у него только то, что сверх их общего штата.
#[test]
fn an_office_gives_only_what_nobody_needs() {
    let asked = |office| {
        let mut case = Case::new(&[staffed(600), staffed(office)]);
        case.offices = vec![FormationId(2)];
        case.of(OrderKind::HandOver)
    };
    assert!(asked(1000).is_empty());
    assert!(asked(1050).is_empty(), "столько могла дать ошибка сводки");
    assert_eq!(asked(1150), [(2, hand_over(1, 150))]);
}

/// Пока есть резерв, соседей не трогают.
#[test]
fn the_reserve_goes_before_neighbours() {
    let case = Case::new(&[staffed(700), staffed(950)]).reserve(SOLDIERS, 300);
    assert_eq!(case.review().len(), 1);
    assert_eq!(case.of(OrderKind::Replenish), [(1, soldiers(300))]);
}

/// Отказавшего месяц не просят, просят следующего.
#[test]
fn a_refusal_is_remembered_for_a_month() {
    let asked = |stage| {
        let case = Case::new(&[staffed(700), staffed(870), staffed(950)]);
        case.order(3, hand_over(1, 100), stage)
            .of(OrderKind::HandOver)
    };
    assert_eq!(asked(refused(90)), [(2, hand_over(1, 70))]);
    assert_eq!(asked(refused(72)), [(3, hand_over(1, 100))]);
    // Просьба ещё в силе: вторая не нужна.
    assert!(asked(Stage::Running(day(95))).is_empty());
}

/// На отдых уходит не больше трети подчинённых, самые уставшие первыми.
#[test]
fn the_tired_rest_in_turn() {
    let tired = |load| Seen(PLACES, PLACES, 1.0, load);
    let seen = [0.5, 0.2, 0.7, 0.6, 0.4, 0.0].map(tired);
    let case = Case::new(&seen);
    let rest = |id| (id, Order::Restore);
    assert_eq!(case.of(OrderKind::Restore), [rest(3), rest(4)]);
    let case = case.order(4, Order::Restore, Stage::Running(day(80)));
    assert_eq!(case.of(OrderKind::Restore), [rest(3)]);
    // Из двоих можно вывести одного, единственного нельзя.
    assert_eq!(Case::new(&seen[..2]).of(OrderKind::Restore), [rest(1)]);
    assert!(Case::new(&seen[..1]).review().is_empty());
}

/// Первым снабжают самого голодного из тех, кого штаб снабжает сам.
#[test]
fn the_hungriest_is_fed_first() {
    let fed = |supply| Seen(PLACES, PLACES, supply, 0.0);
    let seen = [0.7, 0.4, 0.9, 0.1, 1.0, 1.0].map(fed);
    let case = Case::new(&seen);
    assert_eq!(case.of(OrderKind::Priority), [(2, Order::Priority)]);
    let case = case.order(2, Order::Priority, Stage::Running(day(80)));
    assert!(case.of(OrderKind::Priority).is_empty(), "очередь занята");
}

/// Штаб не приказывает того, на что не имеет права.
#[test]
fn only_allowed_orders_are_given() {
    let seen = [Seen(500, 500, 0.2, 0.9), FULL, FULL, FULL];
    let mut case = Case::new(&seen).reserve(SOLDIERS, 100);
    let kinds: Vec<OrderKind> = case.review().iter().map(|d| d.order.kind()).collect();
    assert_eq!(
        kinds,
        [
            OrderKind::Replenish,
            OrderKind::HandOver,
            OrderKind::Restore,
            OrderKind::Priority
        ]
    );
    case.may.clear();
    assert!(case.review().is_empty());
}

/// Тому, кого штаб расформировывает, ничего не нужно, и просить у него нечего.
#[test]
fn a_leaving_formation_is_left_alone() {
    let into = FormationId(2);
    let case = Case::new(&[Seen(500, 1000, 0.2, 0.9), FULL])
        .reserve(SOLDIERS, 1000)
        .order(1, Order::Disband { into }, Stage::Running(day(98)));
    assert!(case.review().is_empty());
}

/// Стол, на котором о каждом подчинённом лежит сводка своего дня.
fn desk(days: &[i32]) -> Desk {
    let mut desk = Desk::default();
    let ids: Vec<FormationId> = (1..=days.len() as u32).map(FormationId).collect();
    for (id, on) in ids.iter().zip(days) {
        let report = Report {
            about: *id,
            day: day(*on),
            people: Vec::new(),
            machines: Vec::new(),
            supply: 1.0,
            load: 0.0,
        };
        desk.send(report, day(*on));
    }
    let noise = |_| RngRoot::new(1).family("a", day(1), "b").stream(1);
    desk.read(day(1000), 100, &ids, &rules(), noise);
    desk
}

/// Штаб докладывает наверх и о том, что ещё едет: иначе вышестоящий прислал бы это второй раз.
#[test]
fn a_headquarters_counts_what_is_under_way() {
    let count = |recipient: u32, order: Order, stage, days: &[i32]| {
        let case = Case::new(&[]).order(recipient, order, stage);
        let moves: Vec<(Item, i64)> = case.orders[0].in_transit(&desk(days)).collect();
        moves.iter().map(|(_, amount)| amount).sum::<i64>()
    };
    let sent = |stage, seen| count(1, soldiers(300), stage, &[seen]);
    assert_eq!(sent(Stage::Road(day(50)), 48), 0, "резерв ещё у штаба");
    assert_eq!(sent(Stage::Running(day(50)), 48), 300);
    assert_eq!(sent(over(55), 54), 300, "пришло, но сводки об этом нет");
    assert_eq!(sent(over(55), 55), 0);
    assert_eq!(sent(refused(50), 48), 0);

    // Второй отдаёт первому. Пока сводки обоих старые, люди числятся у второго.
    let lent = |stage, days: [i32; 2]| count(2, hand_over(1, 100), stage, &days);
    assert_eq!(lent(Stage::Running(day(50)), [49, 49]), 0);
    assert_eq!(lent(Stage::Running(day(50)), [49, 50]), 100);
    assert_eq!(lent(over(55), [54, 55]), 100);
    assert_eq!(lent(over(55), [55, 49]), -100, "видны у обоих");
    assert_eq!(lent(over(55), [55, 55]), 0);
}

/// Чего штаб ждёт и о чём ещё помнит.
#[test]
fn an_order_is_forgotten_when_the_report_shows_its_end() {
    let case = Case::new(&[]).order(1, hand_over(2, 10), over(50));
    let order = &case.orders[0];
    let one = desk(&[50, 49]);
    assert!(
        order.is_remembered(&one, day(60)),
        "о получателе ещё не читали"
    );
    let both = desk(&[50, 50]);
    assert!(!order.is_remembered(&both, day(60)));
    // Отказ помнят месяц, даже если сводка уже пришла.
    let case = Case::new(&[]).order(1, hand_over(2, 10), refused(50));
    assert!(case.orders[0].is_remembered(&both, day(77)));
    assert!(!case.orders[0].is_remembered(&both, day(78)));
}
