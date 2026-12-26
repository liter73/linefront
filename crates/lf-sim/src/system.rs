//! Потоки одной книги: план, дележ нехватки, проводки и причины.

use crate::flow::{FlowDef, phase_of};
use crate::scenario::BookSetup;
use lf_core::book::{
    Account, AccountKind, Asset, Book, BookError, BookKind, BookState, PostCtx, Posting,
    PostingKind,
};
use lf_core::date::SimDate;
use lf_core::history::{Metric, SeriesKey};
use lf_core::id::{EventId, FlowId, Id, Table};
use lf_core::journal::{
    CauseLink, CauseRef, CauseRole, EpisodeKind, EventKind, FlowRef, HoldingRef, Journal, Subject,
};
use lf_core::num::{Amount, Carry, NumError, allocate};
use lf_core::phase::{Module, Phase};
use lf_core::rng::RngRoot;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Изменяемое состояние потока.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct FlowState {
    /// Действующая норма, может отличаться от сценария после решения игрока.
    pub amount: i64,
    /// Идёт ли поток по расписанию сценария.
    pub running: bool,
    carry: Carry,
    /// Недопоставка последнего дня с планом.
    short: i64,
    /// Событие, которое остановило или сократило поток, и потерянная дневная величина.
    restricted: Option<(EventId, i64)>,
    /// Событие, которое запустило или увеличило поток, и добавленная дневная величина.
    boosted: Option<(EventId, i64)>,
}

/// Раздел состояния книги. Пишет его `System::encode`.
#[derive(Deserialize)]
#[serde(bound = "")]
struct State<A: Asset> {
    book: BookState<A>,
    flows: Vec<FlowState>,
}

/// Откуда и куда идёт поток: то, что нужно каждый день, без названий.
#[derive(Debug, Clone, Copy)]
struct Route<A: Asset> {
    id: FlowId,
    kind: PostingKind,
    from: A::Account,
    to: Option<A::Account>,
    asset: A,
    priority: u8,
    /// Источник внутри мира, и взять можно только то, что на нём есть.
    limited: bool,
}

/// Неизменяемые указатели, которые строятся из сценария.
#[derive(Debug, Clone)]
struct Index<A: Asset> {
    /// Потоки каждой фазы, упорядоченные по источнику, активу, приоритету и номеру.
    by_phase: BTreeMap<Phase, Arc<[Route<A>]>>,
    inflows: BTreeMap<(A::Account, A), Vec<FlowId>>,
    outflows: BTreeMap<(A::Account, A), Vec<FlowId>>,
    /// В какой день какие потоки начинаются или заканчиваются.
    schedule: BTreeMap<SimDate, Vec<FlowId>>,
    /// Пары «счёт, актив», для которых ведётся ряд остатков.
    holdings: Vec<(A::Account, A)>,
}

#[derive(Debug, Clone)]
pub(crate) struct System<A: Asset> {
    defs: Table<FlowId, FlowDef<A>>,
    pub book: Book<A>,
    pub flows: Vec<FlowState>,
    index: Index<A>,
    done: Vec<i64>,
    planned: Vec<i64>,
    /// Сколько могут сегодня принять счета, которые держат запас по норме. Больше этого входящие
    /// потоки не везут, и это не нехватка.
    pub ceilings: BTreeMap<(A::Account, A), i64>,
}

pub(crate) struct DayCtx<'a> {
    pub date: SimDate,
    pub rng: &'a RngRoot,
    pub journal: &'a mut Journal,
    /// Число людей на каждом счёте людей на начало фазы.
    pub headcount: &'a [i64],
}

/// Сколько потоков считает одна нить за раз.
const PART: usize = 1024;

/// План одного потока на день без случайного отклонения.
fn base_plan<A: Asset>(
    def: &FlowDef<A>,
    state: &mut FlowState,
    date: SimDate,
    headcount: &[i64],
) -> Result<i64, NumError> {
    if !state.running || state.amount == 0 {
        return Ok(0);
    }
    let carry = &mut state.carry;
    def.per.planned(state.amount, date, headcount, carry)
}

impl<A: Asset> System<A> {
    pub fn new(setup: &BookSetup<A>, start: SimDate) -> Result<Self, BookError> {
        let flows = setup
            .flows
            .iter()
            .map(|(_, def)| FlowState {
                amount: def.amount.raw(),
                running: def.runs_on(start),
                carry: Carry::default(),
                short: 0,
                restricted: None,
                boosted: None,
            })
            .collect();
        Ok(Self::assemble(setup, setup.open_book()?, flows))
    }

    /// `new` — счета, которых в сценарии нет: их открыли, когда мир уже жил.
    pub fn restore(setup: &BookSetup<A>, new: &[Account], bytes: &[u8]) -> Result<Self, String> {
        let state: State<A> = postcard::from_bytes(bytes).map_err(|e| e.to_string())?;
        if state.flows.len() != setup.flows.len() {
            return Err("число потоков не совпадает со сценарием".to_owned());
        }
        let mut accounts = setup.accounts.clone();
        for account in new {
            accounts.push(account.clone());
        }
        let book = Book::restore(accounts, state.book).map_err(|e| e.to_string())?;
        Ok(Self::assemble(setup, book, state.flows))
    }

    fn assemble(setup: &BookSetup<A>, book: Book<A>, flows: Vec<FlowState>) -> Self {
        let defs = setup.flows.clone();
        let mut by_phase: BTreeMap<Phase, Vec<Route<A>>> = BTreeMap::new();
        let mut index = Index {
            by_phase: BTreeMap::new(),
            inflows: BTreeMap::new(),
            outflows: BTreeMap::new(),
            schedule: BTreeMap::new(),
            holdings: Vec::new(),
        };
        for (id, def) in defs.iter() {
            by_phase.entry(phase_of(def.kind)).or_default().push(Route {
                id,
                kind: def.kind,
                from: def.from,
                to: def.to,
                asset: def.asset,
                priority: def.priority,
                limited: setup.accounts[def.from].kind == AccountKind::Internal,
            });
            let source = (def.from, def.asset);
            index
                .outflows
                .entry(source)
                .or_insert_with(Vec::new)
                .push(id);
            if let Some(to) = def.to {
                let target = (to, def.asset);
                index
                    .inflows
                    .entry(target)
                    .or_insert_with(Vec::new)
                    .push(id);
            }
            for day in [def.starts, def.stops].into_iter().flatten() {
                index.schedule.entry(day).or_insert_with(Vec::new).push(id);
            }
        }
        for (phase, mut routes) in by_phase {
            routes.sort_by_key(|route| (route.from, route.asset, route.priority, route.id));
            index.by_phase.insert(phase, routes.into());
        }
        index.holdings = setup
            .opening
            .iter()
            .map(|(account, asset, _)| (*account, *asset))
            .chain(index.inflows.keys().copied())
            .chain(index.outflows.keys().copied())
            .filter(|(account, _)| setup.accounts[*account].kind == AccountKind::Internal)
            .collect();
        index.holdings.sort_unstable();
        index.holdings.dedup();
        let count = defs.len();
        Self {
            defs,
            book,
            flows,
            index,
            done: vec![0; count],
            planned: vec![0; count],
            ceilings: BTreeMap::new(),
        }
    }

    pub fn has_inflow(&self, holding: (A::Account, A)) -> bool {
        self.index.inflows.contains_key(&holding)
    }

    /// Сколько потоки принесли на счёт за последний день.
    pub fn received(&self, account: A::Account, asset: A) -> i64 {
        let ids = self.index.inflows.get(&(account, asset));
        let ids = ids.into_iter().flatten();
        ids.map(|id| self.done[id.index()]).sum()
    }

    /// Двоичный вид состояния. Одинаковые состояния дают одинаковые байты.
    pub fn encode(&self) -> Vec<u8> {
        let error = "состояние всегда можно записать";
        // Запись структуры в postcard равна записям её полей подряд, см. `State`.
        let (mut book, flows) = rayon::join(
            || postcard::to_allocvec(self.book.state()).expect(error),
            || postcard::to_allocvec(&self.flows).expect(error),
        );
        book.extend(flows);
        book
    }

    fn subject(id: FlowId) -> Subject {
        Subject::Flow(FlowRef {
            book: A::BOOK,
            flow: id,
        })
    }

    fn holding(account: A::Account, asset: A) -> Subject {
        Subject::Holding(HoldingRef {
            book: A::BOOK,
            account: account.index() as u32,
            asset: asset.index() as u32,
        })
    }

    pub fn series(&self) -> Vec<SeriesKey> {
        let balances = self
            .index
            .holdings
            .iter()
            .map(|(account, asset)| SeriesKey {
                subject: Self::holding(*account, *asset),
                metric: Metric::Balance,
            });
        let flows = self.defs.iter().flat_map(|(id, _)| {
            [Metric::Done, Metric::Short].map(|metric| SeriesKey {
                subject: Self::subject(id),
                metric,
            })
        });
        balances.chain(flows).collect()
    }

    pub fn write_row(&self, row: &mut Vec<i64>) {
        for (account, asset) in &self.index.holdings {
            row.push(self.book.balance(*account, *asset).raw());
        }
        for (done, planned) in self.done.iter().zip(&self.planned) {
            row.extend([*done, planned - done]);
        }
    }

    /// Начало дня: расписание сценария запускает и останавливает потоки.
    pub fn open_day(&mut self, ctx: &mut DayCtx<'_>) {
        self.done.fill(0);
        self.planned.fill(0);
        let due = self.index.schedule.get(&ctx.date).cloned();
        for id in due.unwrap_or_default() {
            let def = &self.defs[id];
            let running = def.runs_on(ctx.date);
            let state = &mut self.flows[id.index()];
            if running == state.running {
                continue;
            }
            state.running = running;
            if state.amount == 0 {
                continue;
            }
            let size = def.per.daily_average(state.amount, ctx.date, ctx.headcount);
            let cause = CauseLink {
                source: CauseRef::Initial,
                role: CauseRole::Trigger,
                weight: size,
            };
            let kind = if running {
                EventKind::FlowStarted
            } else {
                EventKind::FlowStopped
            };
            self.apply_event(id, kind, size, cause, ctx);
        }
    }

    /// Первый день потока и первый день без него. Нет, если потока с таким номером нет.
    pub fn schedule(&self, id: FlowId) -> Option<(Option<SimDate>, Option<SimDate>)> {
        (id.index() < self.defs.len()).then(|| (self.defs[id].starts, self.defs[id].stops))
    }

    /// Решение игрока меняет норму потока, который сейчас идёт.
    pub fn change_amount(
        &mut self,
        id: FlowId,
        amount: i64,
        source: CauseRef,
        ctx: &mut DayCtx<'_>,
    ) {
        let state = &mut self.flows[id.index()];
        let before = std::mem::replace(&mut state.amount, amount);
        if before == amount {
            return;
        }
        let average = |value| {
            self.defs[id]
                .per
                .daily_average(value, ctx.date, ctx.headcount)
        };
        let size = (average(amount) - average(before)).abs();
        let kind = match (before, amount) {
            (0, _) => EventKind::FlowStarted,
            (_, 0) => EventKind::FlowStopped,
            (from, to) => EventKind::FlowChanged { from, to },
        };
        let cause = CauseLink {
            source,
            role: CauseRole::Trigger,
            weight: size,
        };
        self.apply_event(id, kind, size, cause, ctx);
    }

    fn apply_event(
        &mut self,
        id: FlowId,
        kind: EventKind,
        size: i64,
        cause: CauseLink,
        ctx: &mut DayCtx<'_>,
    ) {
        let subject = Self::subject(id);
        let grew = match kind {
            EventKind::FlowStarted => true,
            EventKind::FlowChanged { from, to } => to > from,
            _ => false,
        };
        let event = ctx
            .journal
            .event(ctx.date, Phase::Open, kind, subject, vec![cause]);
        let def = &self.defs[id];
        let baseline = def.amount.raw();
        // Запас по норме ещё предстоит восстановить: до тех пор остановка остаётся причиной.
        let refills = def
            .to
            .is_some_and(|to| self.ceilings.contains_key(&(to, def.asset)));
        let state = &mut self.flows[id.index()];
        if grew {
            state.boosted = Some((event, size));
            if state.amount >= baseline && !refills {
                state.restricted = None;
            }
        } else {
            state.restricted = Some((event, size));
            if state.amount <= baseline {
                state.boosted = None;
            }
        }
        if !state.running || state.amount == 0 {
            state.short = 0;
            ctx.journal
                .close(EpisodeKind::FlowShortfall, subject, ctx.date);
        }
    }

    /// Планы всех потоков фазы.
    ///
    /// План зависит только от самого потока, поэтому части списка считаются одновременно, а итог
    /// от числа нитей процессора не зависит.
    fn plan(&mut self, phase: Phase, ctx: &DayCtx<'_>) -> Result<(), BookError> {
        let system = match A::BOOK {
            BookKind::Goods => "flow.goods",
            BookKind::Money => "flow.money",
            BookKind::People => "flow.people",
        };
        let jitter = ctx.rng.family(system, ctx.date, "jitter");
        let (date, headcount) = (ctx.date, ctx.headcount);
        let parts = self.defs.rows().par_chunks(PART);
        let parts = parts.zip(self.flows.par_chunks_mut(PART));
        let parts = parts.zip(self.planned.par_chunks_mut(PART)).enumerate();
        let errors = parts.map(|(part, ((defs, states), planned))| {
            let rows = defs.iter().zip(states).zip(planned);
            for (row, ((def, state), planned)) in rows.enumerate() {
                if phase_of(def.kind) != phase {
                    continue;
                }
                let failed = |source| (def, source);
                let base = base_plan(def, state, date, headcount).map_err(failed)?;
                *planned = if def.jitter == 0 || base == 0 {
                    base
                } else {
                    let limit = i64::from(def.jitter);
                    let shift = jitter.between((part * PART + row) as u64, -limit, limit);
                    let shifted = i128::from(base) * i128::from(1000 + shift) / 1000;
                    i64::try_from(shifted).map_err(|_| failed(NumError::Overflow))?
                };
            }
            Ok(())
        });
        let errors: Vec<Result<(), (&FlowDef<A>, NumError)>> = errors.collect();
        for part in errors {
            part.map_err(|(def, source)| BookError::Number {
                book: A::BOOK,
                account: def.key.clone(),
                source,
            })?;
        }
        Ok(())
    }

    /// Уменьшает планы потоков туда, где запас уже почти полон.
    fn cap(&mut self, phase: Phase) -> Result<(), BookError> {
        for (holding, ceiling) in &self.ceilings {
            let ids = self.index.inflows.get(holding).into_iter().flatten();
            let ids: Vec<FlowId> = ids
                .copied()
                .filter(|id| phase_of(self.defs[*id].kind) == phase)
                .collect();
            let planned: Vec<i64> = ids.iter().map(|id| self.planned[id.index()]).collect();
            let total: i128 = planned.iter().copied().map(i128::from).sum();
            if total <= i128::from(*ceiling) {
                continue;
            }
            let shares = allocate(*ceiling, &planned).map_err(|source| BookError::Number {
                book: A::BOOK,
                account: self.book.accounts()[holding.0].key.clone(),
                source,
            })?;
            for (id, share) in ids.into_iter().zip(shares) {
                self.planned[id.index()] = share;
                let state = &mut self.flows[id.index()];
                if state.amount >= self.defs[id].amount.raw() {
                    state.restricted = None;
                }
            }
        }
        Ok(())
    }

    /// Исполняет потоки одной фазы.
    ///
    /// Доступное количество считается по остаткам на начало фазы, поэтому полученное в этой же
    /// фазе не раздаётся дальше, а порядок обхода не влияет на результат.
    pub fn settle(&mut self, phase: Phase, ctx: &mut DayCtx<'_>) -> Result<(), BookError> {
        let Some(routes) = self.index.by_phase.get(&phase).cloned() else {
            return Ok(());
        };
        self.plan(phase, ctx)?;
        self.cap(phase)?;
        let groups = || routes.chunk_by(|a, b| (a.from, a.asset) == (b.from, b.asset));
        for group in groups() {
            self.grant(group)?;
        }
        for route in routes.iter() {
            let amount = self.done[route.id.index()];
            if amount > 0 {
                let posting = Posting {
                    kind: route.kind,
                    from: route.from,
                    to: route.to,
                    asset: route.asset,
                    amount: A::Amount::from_raw(amount),
                };
                let who = PostCtx {
                    module: Module::Core,
                    phase,
                };
                self.book.post(who, &posting)?;
            }
        }
        for group in groups() {
            self.record_shortfalls(group, ctx);
        }
        Ok(())
    }

    /// Делит остаток источника между потоками: сначала по приоритету, внутри него по плану.
    fn grant(&mut self, group: &[Route<A>]) -> Result<(), BookError> {
        let Route { from, asset, .. } = group[0];
        if !group[0].limited {
            for route in group {
                self.done[route.id.index()] = self.planned[route.id.index()];
            }
            return Ok(());
        }
        let mut left = self.book.balance(from, asset).raw();
        for class in group.chunk_by(|a, b| a.priority == b.priority) {
            let wanted = class.iter().map(|route| self.planned[route.id.index()]);
            let total: i128 = wanted.clone().map(i128::from).sum();
            if total <= i128::from(left) {
                for route in class {
                    let share = self.planned[route.id.index()];
                    self.done[route.id.index()] = share;
                    left -= share;
                }
                continue;
            }
            let shares = allocate(left, &wanted.collect::<Vec<_>>());
            let shares = shares.map_err(|source| BookError::Number {
                book: A::BOOK,
                account: self.book.accounts()[from].key.clone(),
                source,
            })?;
            for (route, share) in class.iter().zip(shares) {
                self.done[route.id.index()] = share;
                left -= share;
            }
        }
        Ok(())
    }

    fn record_shortfalls(&mut self, group: &[Route<A>], ctx: &mut DayCtx<'_>) {
        let missing =
            |system: &Self, id: FlowId| system.planned[id.index()] - system.done[id.index()];
        let all = group
            .iter()
            .map(|route| i128::from(missing(self, route.id)));
        let total: i128 = all.sum();
        let deficit = (total > 0).then(|| {
            let Route { from, asset, .. } = group[0];
            let amount = i64::try_from(total).unwrap_or(i64::MAX);
            let causes = self.deficit_causes(from, asset, amount, ctx.journal);
            ctx.journal.report(
                EpisodeKind::AccountDeficit,
                Self::holding(from, asset),
                ctx.date,
                amount,
                &causes,
            )
        });
        for Route { id, .. } in group {
            // День без плана ничего не говорит о потоке: открытый эпизод остаётся открытым.
            if self.planned[id.index()] == 0 {
                continue;
            }
            let short = missing(self, *id);
            let before = std::mem::replace(&mut self.flows[id.index()].short, short);
            match deficit {
                Some(deficit) if short > 0 => {
                    let cause = CauseLink {
                        source: CauseRef::Episode(deficit),
                        role: CauseRole::Limit,
                        weight: short,
                    };
                    ctx.journal.report(
                        EpisodeKind::FlowShortfall,
                        Self::subject(*id),
                        ctx.date,
                        short,
                        &[cause],
                    );
                }
                // Эпизод открыт только у потока, который недодал в прошлый раз.
                _ if before > 0 => {
                    ctx.journal
                        .close(EpisodeKind::FlowShortfall, Self::subject(*id), ctx.date);
                }
                _ => {}
            }
        }
    }

    /// Почему на счёте не хватает актива.
    fn deficit_causes(
        &self,
        account: A::Account,
        asset: A,
        missing: i64,
        journal: &Journal,
    ) -> Vec<CauseLink> {
        let mut causes = self.flow_causes(account, asset, journal);
        if causes.is_empty() {
            causes.push(CauseLink {
                source: CauseRef::Initial,
                role: CauseRole::Limit,
                weight: missing,
            });
        }
        causes
    }

    /// Какие входящие и исходящие потоки счёта могли вызвать нехватку.
    pub fn flow_causes(&self, account: A::Account, asset: A, journal: &Journal) -> Vec<CauseLink> {
        let mut causes = Vec::new();
        let ids = |map: &BTreeMap<(A::Account, A), Vec<FlowId>>| {
            map.get(&(account, asset)).cloned().unwrap_or_default()
        };
        for id in ids(&self.index.inflows) {
            let state = &self.flows[id.index()];
            let episode = journal.open_episode(EpisodeKind::FlowShortfall, Self::subject(id));
            if let Some(episode) = episode {
                causes.push(CauseLink {
                    source: CauseRef::Episode(episode.id),
                    role: CauseRole::Limit,
                    weight: state.short,
                });
            }
            if let Some((event, weight)) = state.restricted {
                causes.push(CauseLink {
                    source: CauseRef::Event(event),
                    role: CauseRole::Trigger,
                    weight,
                });
            }
        }
        for id in ids(&self.index.outflows) {
            if let Some((event, weight)) = self.flows[id.index()].boosted {
                causes.push(CauseLink {
                    source: CauseRef::Event(event),
                    role: CauseRole::Trigger,
                    weight,
                });
            }
        }
        causes
    }

    /// Конец дня: дефицит счёта закрыт, когда ни один его исходящий поток не страдает. Дефицит
    /// счёта без исходящих потоков открыл другой модуль, он его и закроет.
    pub fn close_day(&self, date: SimDate, journal: &mut Journal) {
        let healed: Vec<Subject> = journal
            .open_episodes()
            .filter(|episode| episode.kind == EpisodeKind::AccountDeficit)
            .filter_map(|episode| match episode.subject {
                Subject::Holding(holding) if holding.book == A::BOOK => {
                    Some((holding, episode.subject))
                }
                _ => None,
            })
            .filter(|(holding, _)| {
                let key = (
                    A::Account::from_index(holding.account as usize),
                    A::from_index(holding.asset as usize),
                );
                let suffers = |id: &FlowId| {
                    let kind = EpisodeKind::FlowShortfall;
                    journal.open_episode(kind, Self::subject(*id)).is_some()
                };
                let outflows = self.index.outflows.get(&key);
                outflows.is_some_and(|ids| !ids.iter().any(suffers))
            })
            .map(|(_, subject)| subject)
            .collect();
        for subject in healed {
            journal.close(EpisodeKind::AccountDeficit, subject, date);
        }
    }
}
