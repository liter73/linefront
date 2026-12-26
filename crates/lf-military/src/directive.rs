//! Распоряжения: что штаб решает по сводкам и сколько он о своих решениях помнит.
//!
//! Правила описаны в docs/SIMULATION_RULES.md, раздел 8.2. Истинного состояния подчинённых здесь
//! нет: штаб видит только свой стол.

use crate::command::{CommandRules, Desk, Known};
use lf_core::condition::Factor;
use lf_core::date::SimDate;
use lf_core::directive::{Item, Order, OrderKind};
use lf_core::id::{DirectiveId, EventId, FormationId};
use lf_core::journal::CauseRef;
use lf_core::num::Share;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::BTreeMap;

/// Сколько дней штаб помнит отказ и не просит о том же.
const GRUDGE_DAYS: i32 = 28;
/// На отдыхе и вне очереди на складе бывает не больше одного подчинённого из стольких.
const TURNS: usize = 3;

/// Распоряжение, о котором ещё кто-то помнит.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Directive {
    pub id: DirectiveId,
    pub issuer: FormationId,
    pub recipient: FormationId,
    pub order: Order,
    pub stage: Stage,
    /// Последняя запись журнала о нём. На неё сошлётся следующая.
    pub event: EventId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Stage {
    /// Идёт к исполнителю и дойдёт в этот день.
    Road(SimDate),
    /// Исполняется с этого дня.
    Running(SimDate),
    /// Закончилось в этот день.
    Over { day: SimDate, refused: bool },
}

impl Directive {
    /// Рассчитывает ли штаб на исполнение. О том, что всё закончилось, он узнаёт из сводок тех,
    /// кого распоряжение касается.
    pub fn is_awaited(&self, desk: &Desk) -> bool {
        let Stage::Over { day, .. } = self.stage else {
            return true;
        };
        let mut touched = std::iter::once(&self.recipient).chain(self.order.others());
        touched.any(|id| desk.known(*id).is_some_and(|known| known.report.day < day))
    }

    /// Был ли недавно отказ.
    fn is_refused(&self, date: SimDate) -> bool {
        matches!(self.stage, Stage::Over { day, refused: true } if date < day.add_days(GRUDGE_DAYS))
    }

    pub fn is_remembered(&self, desk: &Desk, date: SimDate) -> bool {
        self.is_awaited(desk) || self.is_refused(date)
    }

    /// Сколько людей или машин подразделение получит, а если отдаёт, то потеряет.
    fn change(&self, id: FormationId, item: Item) -> i64 {
        let amount = self.order.amount(item);
        match self.order {
            Order::Replenish { .. } if self.recipient == id => amount,
            Order::HandOver { to, .. } if to == id => amount,
            Order::HandOver { .. } if self.recipient == id => -amount,
            _ => 0,
        }
    }
}

/// Решение штаба и то, что к нему привело.
#[derive(Debug, Clone, PartialEq)]
pub struct Decision {
    pub recipient: FormationId,
    pub order: Order,
    pub cause: CauseRef,
}

/// Штаб в день, когда он решает.
pub struct Office<'a> {
    pub rules: &'a CommandRules,
    /// Что ему разрешено приказывать.
    pub may: &'a [OrderKind],
    pub desk: &'a Desk,
    /// Люди и исправные машины сверх своего штата, ещё никому не обещанные.
    pub reserve: BTreeMap<Item, i64>,
    /// Его распоряжения, в том числе недавние отказы.
    pub orders: Vec<&'a Directive>,
    /// Кого он снабжает сам.
    pub supplied: &'a [FormationId],
    pub date: SimDate,
}

/// Чего не хватает подчинённому, если верить сводкам и уже отданным распоряжениям.
struct Need {
    id: FormationId,
    have: i64,
    norm: i64,
}

impl Need {
    fn share(&self) -> f64 {
        self.have as f64 / self.norm as f64
    }
}

/// Кому что отправить. Всё, что едет одной дорогой, входит в одно распоряжение.
type Parcels<K> = BTreeMap<K, Vec<(Item, i64)>>;

impl Office<'_> {
    pub fn review(&self) -> Vec<Decision> {
        let mut decisions = Vec::new();
        let sent = self.replenish(&mut decisions);
        self.hand_over(&sent, &mut decisions);
        self.restore(&mut decisions);
        self.prioritize(&mut decisions);
        decisions.retain(|decision| self.may.contains(&decision.order.kind()));
        decisions
    }

    /// Подчинённые, о которых стоит заботиться: тех, кого он сам расформировывает, штаб не считает.
    fn juniors(&self) -> impl Iterator<Item = (FormationId, &Known)> {
        let leaves = |id: FormationId| self.has(id, OrderKind::Disband);
        self.desk.picture().filter(move |(id, _)| !leaves(*id))
    }

    /// Ждёт ли штаб от подчинённого исполнения такого распоряжения.
    fn has(&self, id: FormationId, kind: OrderKind) -> bool {
        let mut orders = self.awaited();
        orders.any(|order| order.recipient == id && order.order.kind() == kind)
    }

    fn awaited(&self) -> impl Iterator<Item = &Directive> {
        let orders = self.orders.iter().copied();
        orders.filter(|order| order.is_awaited(self.desk))
    }

    fn decide(
        &self,
        recipient: FormationId,
        order: Order,
        about: FormationId,
        factor: Factor,
    ) -> Decision {
        let known = self.desk.known(about);
        let (day, value) = known.map_or((self.date, 0.0), |known| {
            (known.report.day, known.value(factor))
        });
        Decision {
            recipient,
            order,
            cause: CauseRef::Known {
                about,
                day,
                factor,
                value: (value * Share::SCALE as f64).round() as i64,
            },
        }
    }

    fn need(&self, id: FormationId, known: &Known, item: Item) -> Need {
        let count = known.report.count(item);
        let expected: i64 = self.awaited().map(|order| order.change(id, item)).sum();
        Need {
            id,
            have: count.have + expected,
            norm: count.norm,
        }
    }

    /// Чего не хватает, от самого слабого. Мелочь и то, что могла дать неточность сводки, штаб
    /// пропускает.
    fn needs(&self, item: Item) -> Vec<Need> {
        let noticed = |(id, known): (FormationId, &Known)| {
            let need = self.need(id, known, item);
            let doubt = self.rules.gap.max(2.0 * known.error(self.rules, self.date));
            let missing = (need.norm - need.have) as f64;
            (missing > doubt * need.norm as f64).then_some(need)
        };
        let mut needs: Vec<Need> = self.juniors().filter_map(noticed).collect();
        needs.sort_by(|a, b| a.share().total_cmp(&b.share()).then(a.id.cmp(&b.id)));
        needs
    }

    /// Раздаёт резерв: сначала самому слабому, пока его нехватка не закрыта. Возвращает, что кому
    /// отправлено.
    fn replenish(&self, decisions: &mut Vec<Decision>) -> Parcels<FormationId> {
        let mut parcels = Parcels::new();
        if !self.may.contains(&OrderKind::Replenish) {
            return parcels;
        }
        for (item, reserve) in &self.reserve {
            let mut left = *reserve;
            for need in self.needs(*item) {
                let missing = need.norm - need.have;
                let amount = missing.min(left);
                // Ради горстки людей распоряжение не пишут.
                if amount > 0 && amount as f64 >= self.rules.gap * missing as f64 {
                    left -= amount;
                    parcels
                        .entry(need.id)
                        .or_insert_with(Vec::new)
                        .push((*item, amount));
                }
            }
        }
        for (id, items) in &parcels {
            let order = Order::Replenish {
                items: items.clone(),
            };
            decisions.push(self.decide(*id, order, *id, scarce(items)));
        }
        parcels
    }

    /// Резерва не хватило: сильный сосед поднимает самого слабого до порога боеспособности.
    fn hand_over(&self, sent: &Parcels<FormationId>, decisions: &mut Vec<Decision>) {
        let Some((_, first)) = self.juniors().next() else {
            return;
        };
        let floor = |norm: i64| (self.rules.floor * norm as f64).ceil() as i64;
        let coming = |id: FormationId, item: Item| {
            let items = sent.get(&id).into_iter().flatten();
            items
                .filter(|(other, _)| *other == item)
                .map(|(_, amount)| amount)
                .sum::<i64>()
        };
        let mut parcels: Parcels<(FormationId, FormationId)> = Parcels::new();
        for item in first.report.items() {
            let needs = self.needs(item).into_iter();
            let missing = |need: &Need| floor(need.norm) - need.have - coming(need.id, item);
            let Some(weak) = needs.max_by_key(|need| (missing(need), Reverse(need.id))) else {
                continue;
            };
            let spare = |(id, known): (FormationId, &Known)| {
                let need = self.need(id, known, item);
                let refused = |order: &&&Directive| {
                    order.recipient == id
                        && order.order.kind() == OrderKind::HandOver
                        && order.is_refused(self.date)
                };
                let asked = self.orders.iter().find(refused);
                let spare = need.have - floor(need.norm);
                (id != weak.id && asked.is_none()).then_some((spare, Reverse(id)))
            };
            let Some((spare, Reverse(donor))) = self.juniors().filter_map(spare).max() else {
                continue;
            };
            let (missing, amount) = (missing(&weak), missing(&weak).min(spare));
            if amount > 0 && amount as f64 >= self.rules.gap * missing as f64 {
                parcels
                    .entry((donor, weak.id))
                    .or_default()
                    .push((item, amount));
            }
        }
        for ((donor, to), items) in parcels {
            let factor = scarce(&items);
            decisions.push(self.decide(donor, Order::HandOver { to, items }, to, factor));
        }
    }

    /// Выводит на отдых самых уставших.
    fn restore(&self, decisions: &mut Vec<Decision>) {
        let tired = self
            .juniors()
            .filter(|(_, known)| known.report.load >= self.rules.tired);
        let tired = tired.map(|(id, known)| (id, known.report.load)).collect();
        for id in self.in_turn(OrderKind::Restore, self.juniors().count(), tired) {
            decisions.push(self.decide(id, Order::Restore, id, Factor::Freshness));
        }
    }

    /// Самых голодных из тех, кого штаб снабжает сам, он снабжает вне очереди.
    fn prioritize(&self, decisions: &mut Vec<Decision>) {
        let own = |id: &FormationId| self.supplied.contains(id);
        let supplied = || self.juniors().filter(|(id, _)| own(id));
        let hungry = supplied().filter(|(_, known)| known.report.supply < self.rules.hungry);
        let hungry = hungry
            .map(|(id, known)| (id, 1.0 - known.report.supply))
            .collect();
        for id in self.in_turn(OrderKind::Priority, supplied().count(), hungry) {
            decisions.push(self.decide(id, Order::Priority, id, Factor::Supply));
        }
    }

    /// Выбирает тех, кому хуже всех, чтобы вместе с уже выбранными их было не больше трети. Из двоих
    /// можно выбрать одного, единственного нельзя.
    fn in_turn(
        &self,
        kind: OrderKind,
        count: usize,
        mut candidates: Vec<(FormationId, f64)>,
    ) -> Vec<FormationId> {
        let taken = self
            .awaited()
            .filter(|order| order.order.kind() == kind)
            .count();
        let room = (count / TURNS).max(usize::from(count > 1));
        candidates.retain(|(id, _)| !self.has(*id, kind));
        candidates.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        candidates.truncate(room.saturating_sub(taken));
        candidates.into_iter().map(|(id, _)| id).collect()
    }
}

/// Чего не хватает прежде всего: людей, если они в списке есть.
fn scarce(items: &[(Item, i64)]) -> Factor {
    if items
        .iter()
        .any(|(item, _)| matches!(item, Item::People(_)))
    {
        Factor::People
    } else {
        Factor::Equipment
    }
}
