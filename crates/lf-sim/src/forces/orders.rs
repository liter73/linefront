//! Распоряжения внутри мира: кто их отдаёт, что отвечает исполнитель и что от этого меняется.
//!
//! Правила описаны в docs/SIMULATION_RULES.md, раздел 8.2. Штаб решает по своим сводкам, а
//! исполнитель проверяет распоряжение по тому, что у него есть на самом деле.

use super::command::{Command, Shape};
use super::{Forces, account_of, context, holding, trigger};
use crate::scenario::{NewFormation, PlannedOrder};
use lf_core::book::{Asset, Book, BookError, Posting, PostingKind};
use lf_core::date::SimDate;
use lf_core::directive::{Item, Order, Outcome, Refusal, Verdict};
use lf_core::id::{DirectiveId, EventId, FormationId, GoodId, Id, PersonClassId};
use lf_core::journal::{CauseRef, EpisodeKind, EventKind, HoldingRef, Journal, Subject};
use lf_core::num::{Amount, Qty};
use lf_core::phase::Phase;
use lf_military::command::{Count, Desk, Report};
use lf_military::directive::{Decision, Directive, Office, Stage};
use lf_military::org::{CommandKind, Status};
use lf_military::state::{Arrival, administration};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Каждый штаб решает раз в столько дней. У разных штабов это разные дни.
const REVIEW_DAYS: i32 = 7;
/// Как бы плохо штаб ни работал, дорога не растягивается больше чем в четыре раза.
const SLOWEST: f64 = 0.25;
/// Приказанное исполнено, если доехала такая его часть: пока распоряжение идёт, кто-то успевает
/// уволиться.
const ENOUGH: f64 = 0.95;

/// День, в который отдают и исполняют распоряжения: книги и журнал.
pub(crate) struct Today<'a> {
    pub date: SimDate,
    pub goods: &'a mut Book<GoodId>,
    pub people: &'a mut Book<PersonClassId>,
    pub journal: &'a mut Journal,
}

/// Кого и что везут.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
struct Load {
    /// Вид людей, число и подготовка.
    people: Vec<(PersonClassId, i64, f64)>,
    /// Товар и число его наименьших долей.
    goods: Vec<(GoodId, i64)>,
}

/// Груз в дороге. Люди и техника лежат на счёте дороги, а здесь записано, чьи они.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Cargo {
    directive: DirectiveId,
    from: FormationId,
    to: FormationId,
    load: Load,
    /// Организованность, с которой люди придут.
    cohesion: f64,
    arrives: SimDate,
    /// Едет ли он уже не туда, куда приказано.
    turned: bool,
    /// Последняя запись журнала о нём.
    event: EventId,
}

impl Load {
    fn is_empty(&self) -> bool {
        self.people.is_empty() && self.goods.is_empty()
    }
}

impl Cargo {
    pub fn fits(&self, shape: &Shape) -> bool {
        let Load { people, goods } = &self.load;
        let known = |id: FormationId| id.index() < shape.formations;
        let class =
            |(id, count, _): &(PersonClassId, i64, f64)| id.index() < shape.classes && *count >= 0;
        let good = |(id, count): &(GoodId, i64)| id.index() < shape.goods && *count >= 0;
        known(self.from) && known(self.to) && people.iter().all(class) && goods.iter().all(good)
    }

    /// Прибавляет груз к тому, что должно лежать на счёте дороги.
    pub fn count_in(
        &self,
        people: &mut BTreeMap<PersonClassId, i64>,
        goods: &mut BTreeMap<GoodId, i64>,
    ) {
        for (class, count, _) in &self.load.people {
            *people.entry(*class).or_default() += count;
        }
        for (good, amount) in &self.load.goods {
            *goods.entry(*good).or_default() += amount;
        }
    }

    pub fn to(&self) -> FormationId {
        self.to
    }
}

/// Проводка между подразделением и дорогой.
fn shift<A: Asset>(
    book: &mut Book<A>,
    from: A::Account,
    to: A::Account,
    asset: A,
    amount: i64,
) -> Result<(), BookError> {
    let posting = Posting {
        kind: PostingKind::Transfer,
        from,
        to: Some(to),
        asset,
        amount: A::Amount::from_raw(amount),
    };
    book.post(context(Phase::Effect), &posting)
}

impl Forces {
    /// P10: штабы отдают распоряжения. Сначала те, что задал сценарий, потом свои, раз в неделю.
    pub(crate) fn decide(&mut self, today: &mut Today<'_>) {
        let Some(mut command) = self.command.take() else {
            return;
        };
        let first = command.plan.partition_point(|plan| plan.date < today.date);
        let planned = command.plan[first..].iter();
        let planned = planned.take_while(|plan| plan.date == today.date);
        for plan in planned.cloned().collect::<Vec<PlannedOrder>>() {
            if let Some(new) = &plan.creates {
                self.found(&mut command, new, &plan, today);
            }
            let decision = Decision {
                recipient: plan.recipient,
                order: plan.order,
                cause: CauseRef::Initial,
            };
            self.issue(&mut command, plan.issuer, decision, today);
        }
        for id in self.ids() {
            let turn = (today.date.days() + id.0 as i32).rem_euclid(REVIEW_DAYS) == 0;
            if turn && self.structure.is_present(id) {
                for decision in self.review(&command, id, today) {
                    self.issue(&mut command, id, decision, today);
                }
            }
        }
        let state = &mut command.state;
        let desks = &state.desks;
        let remembered = |order: &Directive| order.is_remembered(&desks[order.issuer], today.date);
        state.directives.retain(remembered);
        self.command = Some(command);
    }

    /// Что штаб решил, глядя на свой стол.
    fn review(&self, command: &Command, id: FormationId, today: &Today<'_>) -> Vec<Decision> {
        let Some(headquarters) = self.headquarters(id) else {
            return Vec::new();
        };
        let orders = command.state.directives.iter();
        let orders: Vec<&Directive> = orders.filter(|order| order.issuer == id).collect();
        let reserve = self.items().filter_map(|item| {
            let promised = orders.iter().filter(|order| {
                matches!(order.order, Order::Replenish { .. })
                    && matches!(order.stage, Stage::Road(_))
            });
            let promised: i64 = promised.map(|order| order.order.amount(item)).sum();
            let free = self.spare(id, item, |places| places, today) - promised;
            (free > 0).then_some((item, free))
        });
        let juniors = self.structure.juniors(id).iter().copied();
        let offices = juniors.filter(|id| self.headquarters(*id).is_some());
        let offices: Vec<FormationId> = offices.collect();
        let office = Office {
            rules: &command.rules,
            may: &headquarters.may,
            desk: &command.state.desks[id],
            reserve: reserve.collect(),
            orders,
            supplied: self.structure.supplied(id),
            offices: &offices,
            date: today.date,
        };
        office.review()
    }

    /// Сколько дней распоряжение идёт от штаба до исполнителя.
    fn delay(&self, issuer: FormationId) -> i32 {
        let headquarters = self.headquarters(issuer);
        headquarters.map_or(1, |headquarters| headquarters.delay_days as i32)
    }

    /// Отправляет распоряжение.
    fn issue(
        &self,
        command: &mut Command,
        issuer: FormationId,
        decision: Decision,
        today: &mut Today<'_>,
    ) {
        let Decision {
            recipient,
            order,
            cause,
        } = decision;
        let state = &mut command.state;
        let id = DirectiveId(state.next);
        state.next += 1;
        let kind = EventKind::DirectiveIssued {
            id,
            recipient,
            order: order.clone(),
        };
        let event = today.journal.event(
            today.date,
            Phase::Decisions,
            kind,
            Subject::Formation(issuer),
            vec![trigger(cause)],
        );
        // Сколько привезут из расформированного подразделения, штаб судит по его последней сводке.
        let moves = match (&order, state.desks[issuer].known(recipient)) {
            (Order::Disband { .. }, Some(known)) => {
                let items = known.report.items();
                items
                    .map(|item| (item, known.report.count(item).have))
                    .collect()
            }
            _ => order.items().to_vec(),
        };
        state.desks[issuer].engage(event);
        state.directives.push(Directive {
            id,
            issuer,
            recipient,
            order,
            moves,
            stage: Stage::Road(today.date.add_days(self.delay(issuer))),
            event,
        });
    }

    /// Вносит новое подразделение: запись, счета и стол. Жить оно начнёт в день, когда распоряжение
    /// дойдёт.
    fn found(
        &mut self,
        command: &mut Command,
        new: &NewFormation,
        plan: &PlannedOrder,
        today: &mut Today<'_>,
    ) {
        let first = today.date.add_days(self.delay(plan.issuer));
        let mut formation = new.formation(self.formation(plan.recipient), first);
        let account = account_of(&formation);
        formation.people = today.people.add_account(account.clone());
        formation.goods = today.goods.add_account(account);

        let organization = &mut self.state.organization;
        let senior = [(CommandKind::Administrative, plan.recipient)];
        let made = organization.create(&self.types, formation.clone(), &senior, first);
        if made.is_err() {
            // Того, кто должен был его собирать, уже нет. Номер занят, но собирать некому.
            let id = organization.create(&self.types, formation, &[], first);
            let id = id.expect("без вышестоящих проверять нечего");
            let done = organization.finish_disband(id, first);
            done.expect("у нового подразделения нет подчинённых");
        }
        command.state.desks.push(Desk::default());
        self.grow();
        self.structure = self.state.organization.structure(today.date);
    }

    /// P15: грузы приходят, распоряжения доходят до исполнителей, законченные снимаются.
    pub(crate) fn carry_out(&mut self, today: &mut Today<'_>) -> Result<(), BookError> {
        self.joined.clear();
        let Some(mut command) = self.command.take() else {
            return Ok(());
        };
        let result = self.work(&mut command, today);
        self.command = Some(command);
        result
    }

    fn work(&mut self, command: &mut Command, today: &mut Today<'_>) -> Result<(), BookError> {
        let cargo = &mut command.state.cargo;
        let due = cargo.extract_if(.., |cargo| cargo.arrives <= today.date);
        for cargo in due.collect::<Vec<Cargo>>() {
            self.unload(command, cargo, today)?;
        }
        for index in 0..command.state.directives.len() {
            match command.state.directives[index].stage {
                Stage::Road(day) if day <= today.date => self.receive(command, index, today)?,
                Stage::Running(from) => self.watch(command, index, from, today),
                _ => {}
            }
        }
        Ok(())
    }

    /// Исполнитель получает распоряжение, отвечает и берётся за дело.
    fn receive(
        &mut self,
        command: &mut Command,
        index: usize,
        today: &mut Today<'_>,
    ) -> Result<(), BookError> {
        let mut directive = command.state.directives[index].clone();
        let Directive {
            id,
            issuer,
            recipient,
            ..
        } = directive;
        let answer = self.consider(command, &directive, today);
        let verdict = match &answer {
            Ok(moves) if is_enough(directive.order.items(), moves) => Verdict::Accepted,
            Ok(_) => Verdict::InPart,
            Err(refusal) => Verdict::Refused(*refusal),
        };
        let event = today.journal.event(
            today.date,
            Phase::Effect,
            EventKind::DirectiveAssessed { id, verdict },
            Subject::Formation(recipient),
            vec![trigger(CauseRef::Event(directive.event))],
        );
        directive.event = event;
        directive.stage = match answer {
            Ok(_) => Stage::Running(today.date),
            Err(_) => Stage::Refused(today.date),
        };
        if self.headquarters(recipient).is_some() {
            command.state.desks[recipient].engage(event);
        }
        if let Ok(moves) = answer
            && !moves.is_empty()
        {
            directive.moves = moves;
        }
        let accepted = matches!(directive.stage, Stage::Running(_));
        let (order, moves) = (directive.order.clone(), directive.moves.clone());
        command.state.directives[index] = directive;
        if !accepted {
            if let Order::Form { formation } = order {
                self.dissolve(formation, today);
            }
            return Ok(());
        }

        let kept = command.rules.kept * self.state(recipient).cohesion;
        match order {
            Order::Replenish { .. } => {
                let load = self.pick(issuer, &moves);
                self.send(command, index, [issuer, recipient], load, 0.0, today)?;
            }
            Order::HandOver { to, .. } => {
                let load = self.pick(recipient, &moves);
                self.send(command, index, [recipient, to], load, kept, today)?;
            }
            Order::Disband { into } => {
                let load = self.everything(recipient, today);
                if load.is_empty() {
                    self.dissolve(recipient, today);
                    self.conclude(command, index, Outcome::Done, event, today);
                } else {
                    self.send(command, index, [recipient, into], load, kept, today)?;
                }
            }
            Order::Restore => {
                let organization = &mut self.state.organization;
                organization.set_status(recipient, Status::Restoring);
            }
            Order::Reassign { .. } => {
                self.conclude(command, index, Outcome::Done, event, today);
            }
            Order::Priority | Order::Form { .. } | Order::Group { .. } => {}
        }
        Ok(())
    }

    /// Можно ли исполнить распоряжение и сколько людей и машин тогда поедет. Подчинение меняется
    /// сразу.
    fn consider(
        &mut self,
        command: &Command,
        directive: &Directive,
        today: &Today<'_>,
    ) -> Result<Vec<(Item, i64)>, Refusal> {
        let (issuer, recipient) = (directive.issuer, directive.recipient);
        let (date, rules) = (today.date, &command.rules);
        let organization = &mut self.state.organization;
        let mut involved = std::iter::once(&recipient).chain(directive.order.others());
        if !involved.all(|id| organization.is_alive(*id, date)) {
            return Err(Refusal::Disbanded);
        }
        let itself = matches!(directive.order, Order::Form { .. } | Order::Group { .. });
        let commands = self.structure.chiefs(recipient).any(|id| id == issuer);
        if !commands && !(itself && issuer == recipient) {
            return Err(Refusal::NotMyHeadquarters);
        }
        let state = |id: FormationId| self.state.organization.formations()[id].state;
        let place = |to: FormationId| to != recipient && state(to) == state(recipient);

        match &directive.order {
            Order::Replenish { items } => {
                let (mut moves, mut empty) = (Vec::new(), false);
                for (item, asked) in items {
                    let need = self.shortage(command, recipient, *item, today);
                    let free = self.spare(issuer, *item, |places| places, today);
                    let amount = need.min(free).min(*asked);
                    empty |= need > 0 && free == 0;
                    if amount > 0 {
                        moves.push((*item, amount));
                    }
                }
                match (moves.is_empty(), empty) {
                    (false, _) => Ok(moves),
                    (true, true) => Err(Refusal::NothingInReserve),
                    (true, false) => Err(Refusal::NotNeeded),
                }
            }
            Order::HandOver { to, .. } if !place(*to) => Err(Refusal::NotAllowed),
            Order::HandOver { to, items } => {
                let office = self.headquarters(recipient).is_some();
                // Подразделение, созданное из этого, берёт из него столько, сколько приказано.
                let split = self.formation(*to).origin.contains(&recipient);
                let keep = |places: i64| match (split, office) {
                    (true, _) => 0,
                    (false, true) => places,
                    (false, false) => (rules.floor * places as f64).ceil() as i64,
                };
                let moves = items.iter().map(|(item, asked)| {
                    let free = self.spare(recipient, *item, keep, today);
                    (*item, free.min(*asked))
                });
                let moves: Vec<(Item, i64)> = moves.filter(|(_, amount)| *amount > 0).collect();
                match (moves.is_empty(), office) {
                    (false, _) => Ok(moves),
                    (true, true) => Err(Refusal::NothingInReserve),
                    (true, false) => Err(Refusal::TooWeakMyself),
                }
            }
            Order::Restore => {
                let busy = self.formation(recipient).status != Status::Active;
                let report = self.summary(command, recipient, today);
                if busy || is_rested(command, &report) {
                    return Err(Refusal::NotNeeded);
                }
                Ok(Vec::new())
            }
            Order::Priority => {
                let report = self.summary(command, recipient, today);
                if command.urgent().contains(&recipient) || report.supply >= rules.fed {
                    return Err(Refusal::NotNeeded);
                }
                Ok(Vec::new())
            }
            Order::Form { formation } => {
                let chief = self.structure.chief(*formation);
                if chief == Some(recipient) {
                    Ok(Vec::new())
                } else {
                    Err(Refusal::NotAllowed)
                }
            }
            Order::Disband { into } if !place(*into) => Err(Refusal::NotAllowed),
            Order::Disband { .. } => {
                let organization = &mut self.state.organization;
                let begun = organization.begin_disband(recipient, date);
                begun.map_err(|_| Refusal::NotAllowed)?;
                let present = self.present(recipient, today);
                Ok(present.filter(|(_, count)| *count > 0).collect())
            }
            Order::Reassign { kind, senior } => {
                let organization = &mut self.state.organization;
                let done =
                    organization.reassign(&self.types, recipient, *kind, Some(*senior), date);
                done.map_err(|_| Refusal::NotAllowed)?;
                self.structure = organization.structure(date);
                Ok(Vec::new())
            }
            Order::Group { members, until } => {
                let organization = &mut self.state.organization;
                let done = organization.group(&self.types, recipient, members, date, *until);
                done.map_err(|_| Refusal::NotAllowed)?;
                self.structure = organization.structure(date);
                Ok(Vec::new())
            }
        }
    }

    /// Следит за тем, что исполняется дольше дня. Грузы сюда не входят: их конец — приезд.
    fn watch(&mut self, command: &mut Command, index: usize, from: SimDate, today: &mut Today<'_>) {
        let directive = &command.state.directives[index];
        let (issuer, recipient) = (directive.issuer, directive.recipient);
        let event = directive.event;
        let alive = |id: FormationId| self.state.organization.is_alive(id, today.date);
        let lasts = today.date < from.add_days(command.rules.patience_days as i32);
        // Чего не удалось добиться за отведённое время, того больше не ждут.
        let reached = |done: bool| match (done, lasts) {
            (true, _) => Some(Outcome::Done),
            (false, true) => None,
            (false, false) => Some(Outcome::InPart),
        };
        let outcome = match &directive.order {
            Order::Restore | Order::Priority => {
                let commands = self.structure.chiefs(recipient).any(|id| id == issuer);
                if !commands || !alive(recipient) {
                    Some(Outcome::Cancelled)
                } else {
                    let report = self.summary(command, recipient, today);
                    reached(match directive.order {
                        Order::Restore => is_rested(command, &report),
                        _ => report.supply >= command.rules.fed,
                    })
                }
            }
            Order::Form { formation } if !alive(*formation) => Some(Outcome::Cancelled),
            Order::Form { formation } => {
                let report = self.summary(command, *formation, today);
                reached(report.manning() >= command.rules.floor)
            }
            Order::Group { until, .. } => (today.date >= *until).then_some(Outcome::Done),
            _ => None,
        };
        if let Some(outcome) = outcome {
            self.conclude(command, index, outcome, event, today);
        }
    }

    /// Записывает, чем закончилось распоряжение, которое исполнялось.
    fn conclude(
        &mut self,
        command: &mut Command,
        index: usize,
        outcome: Outcome,
        cause: EventId,
        today: &mut Today<'_>,
    ) {
        let directive = &mut command.state.directives[index];
        let Stage::Running(from) = directive.stage else {
            return;
        };
        directive.stage = Stage::Over {
            from,
            until: today.date,
        };
        let id = directive.id;
        directive.event = today.journal.event(
            today.date,
            Phase::Effect,
            EventKind::DirectiveFinished { id, outcome },
            Subject::Formation(directive.recipient),
            vec![trigger(CauseRef::Event(cause))],
        );
        let (busy, during) = match directive.order {
            Order::Restore => (directive.recipient, Status::Restoring),
            Order::Form { formation } => (formation, Status::Forming),
            _ => return,
        };
        if self.formation(busy).status == during {
            let organization = &mut self.state.organization;
            organization.set_status(busy, Status::Active);
        }
    }

    /// Подразделения больше нет. Нехватка на его счетах заканчивается вместе с ним.
    fn dissolve(&mut self, id: FormationId, today: &mut Today<'_>) {
        let organization = &mut self.state.organization;
        if organization.finish_disband(id, today.date).is_err() {
            return;
        }
        self.structure = organization.structure(today.date);
        let account = self.formation(id).goods;
        for stock in &self.norms.stocks {
            let subject = Subject::Holding(holding(account, stock.good));
            let kind = EpisodeKind::AccountDeficit;
            today.journal.close(kind, subject, today.date);
        }
        let (kind, subject) = (EpisodeKind::Overload, Subject::Formation(id));
        today.journal.close(kind, subject, today.date);
    }

    /// Отправляет груз: со счёта отправителя он переходит на счёт дороги.
    fn send(
        &mut self,
        command: &mut Command,
        index: usize,
        [from, to]: [FormationId; 2],
        load: Load,
        cohesion: f64,
        today: &mut Today<'_>,
    ) -> Result<(), BookError> {
        // Срок считается до отправки: потом командиры уже в дороге.
        let arrives = today.date.add_days(self.travel(command, from, today));
        let road = command.transit[self.army_of(from)];
        let sender = self.formation(from);
        let mut items: Vec<(HoldingRef, i64)> = Vec::new();
        for (class, count, _) in &load.people {
            shift(today.people, sender.people, road.people, *class, *count)?;
            items.push((holding(sender.people, *class), *count));
        }
        for (good, amount) in &load.goods {
            shift(today.goods, sender.goods, road.goods, *good, *amount)?;
            items.push((holding(sender.goods, *good), *amount));
        }
        let directive = &command.state.directives[index];
        let id = directive.id;
        let event = today.journal.event(
            today.date,
            Phase::Effect,
            EventKind::CargoSent { id, to, items },
            Subject::Formation(from),
            vec![trigger(CauseRef::Event(directive.event))],
        );
        command.state.cargo.push(Cargo {
            directive: id,
            from,
            to,
            load,
            cohesion,
            arrives,
            turned: false,
            event,
        });
        Ok(())
    }

    /// Груз приехал. Бригада берёт столько, на сколько у неё есть мест, штаб — всё. Остальное
    /// возвращается, а если возвращаться некуда, едет в резерв ближайшего штаба.
    fn unload(
        &mut self,
        command: &mut Command,
        mut cargo: Cargo,
        today: &mut Today<'_>,
    ) -> Result<(), BookError> {
        let (id, to, sent) = (cargo.directive, cargo.to, cargo.event);
        let alive = self.state.organization.is_alive(to, today.date);
        let road = command.transit[self.army_of(to)];
        let taken = if alive {
            self.take(&mut cargo.load, to, today)
        } else {
            Load::default()
        };
        let receiver = self.formation(to);
        let mut last = sent;
        if !taken.is_empty() {
            let mut items: Vec<(HoldingRef, i64)> = Vec::new();
            for (class, count, _) in &taken.people {
                shift(today.people, road.people, receiver.people, *class, *count)?;
                items.push((holding(receiver.people, *class), *count));
            }
            for (good, amount) in &taken.goods {
                shift(today.goods, road.goods, receiver.goods, *good, *amount)?;
                items.push((holding(receiver.goods, *good), *amount));
            }
            let from = cargo.from;
            last = today.journal.event(
                today.date,
                Phase::Effect,
                EventKind::CargoArrived { id, from, items },
                Subject::Formation(to),
                vec![trigger(CauseRef::Event(sent))],
            );
            let classes = self.rules.recruits.len();
            let joined = self.joined.entry(to);
            let joined = joined.or_insert_with(|| vec![Arrival::default(); classes]);
            for (class, count, training) in &taken.people {
                joined[class.index()].join(Arrival {
                    count: *count,
                    training: *training,
                    cohesion: cargo.cohesion,
                });
            }
        }

        // Первый приезд заканчивает распоряжение, даже если часть груза поедет дальше.
        let directives = &mut command.state.directives;
        let index = directives.iter().position(|order| order.id == id);
        if let Some(index) = index.filter(|_| !cargo.turned) {
            let directive = &mut directives[index];
            let recipient = directive.recipient;
            let moved = std::mem::replace(&mut directive.moves, self.counted(&taken));
            // Расформированное подразделение обязано передать всё, что у него было.
            let whole = matches!(directive.order, Order::Disband { .. });
            let wanted = if whole {
                &moved
            } else {
                directive.order.items()
            };
            let outcome = if is_enough(wanted, &directive.moves) {
                Outcome::Done
            } else if directive.moves.is_empty() && !whole {
                Outcome::Cancelled
            } else {
                Outcome::InPart
            };
            if whole {
                self.dissolve(recipient, today);
            }
            self.conclude(command, index, outcome, last, today);
        }
        if !cargo.load.is_empty() {
            self.turn(command, cargo, last, today);
        }
        Ok(())
    }

    /// Отправляет остаток груза дальше. Если принять его некому, он ждёт на дороге.
    fn turn(&self, command: &mut Command, cargo: Cargo, cause: EventId, today: &mut Today<'_>) {
        let Some(refuge) = self.refuge(&cargo, today.date) else {
            command.state.cargo.push(Cargo {
                arrives: today.date.next(),
                turned: true,
                ..cargo
            });
            return;
        };
        let road = command.transit[self.army_of(cargo.to)];
        let people = cargo.load.people.iter();
        let people = people.map(|(class, count, _)| (holding(road.people, *class), *count));
        let goods = cargo.load.goods.iter();
        let goods = goods.map(|(good, amount)| (holding(road.goods, *good), *amount));
        let kind = EventKind::CargoTurned {
            id: cargo.directive,
            to: refuge,
            items: people.chain(goods).collect(),
        };
        let subject = Subject::Formation(cargo.to);
        let causes = vec![trigger(CauseRef::Event(cause))];
        let event = today
            .journal
            .event(today.date, Phase::Effect, kind, subject, causes);
        let days = self.travel(command, refuge, today);
        command.state.cargo.push(Cargo {
            from: cargo.to,
            to: refuge,
            arrives: today.date.add_days(days),
            turned: true,
            event,
            ..cargo
        });
    }

    /// Кому отдать то, что не принял получатель: сначала тому, кто отправил, потом тем, кто ими
    /// командует, потом любому штабу страны. Штаб принимает всё.
    fn refuge(&self, cargo: &Cargo, date: SimDate) -> Option<FormationId> {
        let sender = (!cargo.turned).then_some(cargo.from);
        let chiefs = [cargo.from, cargo.to].map(|id| self.structure.chief(id));
        let army = self.army_of(cargo.to);
        let offices = self.ids().filter(|id| self.army_of(*id) == army);
        let mut all = sender
            .into_iter()
            .chain(chiefs.into_iter().flatten().chain(offices).filter(|id| {
                let office = self.headquarters(*id);
                office.is_some()
            }));
        all.find(|id| *id != cargo.to && self.state.organization.is_alive(*id, date))
    }

    /// Отделяет от груза то, на что у получателя есть места.
    fn take(&self, load: &mut Load, to: FormationId, today: &Today<'_>) -> Load {
        if self.headquarters(to).is_some() {
            return std::mem::take(load);
        }
        let room = |item: Item| {
            let present = self.present_of(to, item, today);
            (self.places(to, item) - present).max(0)
        };
        let mut taken = Load::default();
        for (class, count, training) in &mut load.people {
            let part = room(Item::People(*class)).min(*count);
            taken.people.push((*class, part, *training));
            *count -= part;
        }
        let machines = |good: GoodId| {
            let mut classes = self.norms.equipment.iter();
            classes.find(|(_, class)| class.ready == good || class.broken == good)
        };
        let mut left: BTreeMap<Item, i64> = BTreeMap::new();
        for (good, amount) in &mut load.goods {
            let part = match machines(*good) {
                Some((class, _)) => {
                    let item = Item::Equipment(class);
                    let left = left.entry(item).or_insert_with(|| room(item) * Qty::ONE);
                    let part = (*left).min(*amount);
                    *left -= part;
                    part
                }
                None => *amount,
            };
            taken.goods.push((*good, part));
            *amount -= part;
        }
        for load in [&mut taken, load] {
            load.people.retain(|(_, count, _)| *count > 0);
            load.goods.retain(|(_, amount)| *amount > 0);
        }
        taken
    }

    /// Груз из людей и исправных машин.
    fn pick(&self, from: FormationId, moves: &[(Item, i64)]) -> Load {
        let mut load = Load::default();
        for (item, count) in moves {
            match item {
                Item::People(class) => {
                    let training = self.state(from).training[class.index()];
                    load.people.push((*class, *count, training));
                }
                Item::Equipment(class) => {
                    let good = self.norms.equipment[*class].ready;
                    load.goods.push((good, count * Qty::ONE));
                }
            }
        }
        load
    }

    /// Всё, что есть у подразделения.
    fn everything(&self, id: FormationId, today: &Today<'_>) -> Load {
        let formation = self.formation(id);
        let training = &self.state(id).training;
        let people = today.people.holdings(formation.people).iter();
        let people = people.map(|(class, count)| (*class, count.raw(), training[class.index()]));
        let goods = today.goods.holdings(formation.goods).iter();
        let goods = goods.map(|(good, amount)| (*good, amount.raw()));
        Load {
            people: people.filter(|(_, count, _)| *count > 0).collect(),
            goods: goods.filter(|(_, amount)| *amount > 0).collect(),
        }
    }

    /// Груз в людях и машинах, как его считают штабы.
    fn counted(&self, load: &Load) -> Vec<(Item, i64)> {
        let people = load.people.iter();
        let people = people.map(|(class, count, _)| (Item::People(*class), *count));
        let machines = self.norms.equipment.iter().map(|(id, class)| {
            let goods = load.goods.iter();
            let same = goods.filter(|(good, _)| [class.ready, class.broken].contains(good));
            let amount: i64 = same.map(|(_, amount)| amount).sum();
            (Item::Equipment(id), amount / Qty::ONE)
        });
        let all = people.chain(machines);
        all.filter(|(_, count)| *count > 0).collect()
    }

    /// Все виды людей и классы техники.
    fn items(&self) -> impl Iterator<Item = Item> {
        let machines = self.norms.equipment.iter().map(|(class, _)| class);
        let people = self.classes().map(Item::People);
        people.chain(machines.map(Item::Equipment))
    }

    /// Сколько положено по штату.
    fn places(&self, id: FormationId, item: Item) -> i64 {
        let staff = &self.norms.establishments[self.formation(id).establishment];
        let found = match item {
            Item::People(class) => staff
                .people
                .iter()
                .find(|(id, _)| *id == class)
                .map(|r| r.1),
            Item::Equipment(class) => {
                let mut rows = staff.equipment.iter();
                rows.find(|(id, _)| *id == class).map(|row| row.1)
            }
        };
        found.unwrap_or(0)
    }

    /// Сколько есть сейчас, вместе с техникой в ремонте.
    fn present_of(&self, id: FormationId, item: Item, today: &Today<'_>) -> i64 {
        let formation = self.formation(id);
        match item {
            Item::People(class) => today.people.balance(formation.people, class).raw(),
            Item::Equipment(class) => {
                let class = &self.norms.equipment[class];
                let count = |good: GoodId| today.goods.balance(formation.goods, good).units();
                count(class.ready) + count(class.broken)
            }
        }
    }

    /// Всё, что есть у подразделения, по видам людей и классам техники.
    fn present<'a>(
        &'a self,
        id: FormationId,
        today: &'a Today<'_>,
    ) -> impl Iterator<Item = (Item, i64)> + 'a {
        let items = self.items();
        items.map(move |item| (item, self.present_of(id, item, today)))
    }

    /// Сколько людей или исправных машин можно отдать, если оставить себе `keep` от числа мест.
    fn spare(
        &self,
        id: FormationId,
        item: Item,
        keep: impl Fn(i64) -> i64,
        today: &Today<'_>,
    ) -> i64 {
        let all = self.present_of(id, item, today);
        let ready = match item {
            Item::People(_) => all,
            Item::Equipment(class) => {
                let good = self.norms.equipment[class].ready;
                today.goods.balance(self.formation(id).goods, good).units()
            }
        };
        ready.min(all - keep(self.places(id, item))).max(0)
    }

    /// Сколько ещё нужно исполнителю на самом деле, если считать и то, что к нему уже едет.
    fn shortage(&self, command: &Command, id: FormationId, item: Item, today: &Today<'_>) -> i64 {
        let Count { have, norm } = self.summary(command, id, today).count(item);
        let coming = command.state.cargo.iter().filter(|cargo| cargo.to == id);
        let coming = coming.flat_map(|cargo| self.counted(&cargo.load));
        let coming: i64 = coming
            .filter(|(other, _)| *other == item)
            .map(|(_, count)| count)
            .sum();
        norm - have - coming
    }

    /// Что подразделение знает о себе сейчас, а штаб и обо всех, кем командует.
    fn summary(&self, command: &Command, id: FormationId, today: &Today<'_>) -> Report {
        let desk = &command.state.desks[id];
        let strength = self.strength(id, today.goods, today.people);
        let mut report = self.own_report(desk, id, today.date, &strength);
        let orders = command.state.directives.iter();
        for order in orders.filter(|order| order.issuer == id) {
            for (item, count) in order.in_transit(desk) {
                report.add(item, count);
            }
        }
        report
    }

    /// Сколько дней едет груз. Чем хуже управляется тот, кто его везёт, тем дольше.
    fn travel(&self, command: &Command, id: FormationId, today: &Today<'_>) -> i32 {
        let overload = command.state.desks[id].overload();
        let (commanders, places) = match self.rules.commanders.map(Item::People) {
            Some(item) => (self.present_of(id, item, today), self.places(id, item)),
            None => (0, 0),
        };
        let pace = administration(commanders, places, overload).max(SLOWEST);
        (f64::from(command.rules.transfer_days) / pace).ceil() as i32
    }

    /// Порядковый номер армии, к которой относится подразделение.
    pub(super) fn army_of(&self, id: FormationId) -> usize {
        let state = self.formation(id).state;
        let place = self.armies.iter().position(|army| army.state == state);
        place.expect("у каждой страны с войсками есть запись об армии")
    }
}

/// Доехало ли приказанное, если не считать мелочи.
fn is_enough(asked: &[(Item, i64)], moved: &[(Item, i64)]) -> bool {
    asked.iter().all(|(item, asked)| {
        let mut moved = moved.iter();
        let amount = moved.find(|(other, _)| other == item);
        amount.map_or(0, |(_, amount)| *amount) as f64 >= ENOUGH * *asked as f64
    })
}

/// Восстановилось ли подразделение: силы вернулись и людей достаточно.
fn is_rested(command: &Command, report: &Report) -> bool {
    report.load <= command.rules.rested && report.manning() >= command.rules.floor
}
