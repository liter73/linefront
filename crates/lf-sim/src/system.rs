//! Потоки одной книги: план, дележ нехватки, проводки и причины.

use crate::flow::{FlowDef, phase_of};
use crate::scenario::BookSetup;
use lf_core::book::{AccountKind, Asset, Book, BookError, BookKind, BookState, PostCtx, Posting};
use lf_core::date::SimDate;
use lf_core::history::{Metric, SeriesKey};
use lf_core::id::{EventId, FlowId, Id, Table};
use lf_core::journal::{
    CauseLink, CauseRef, CauseRole, EpisodeKind, EventKind, FlowRef, HoldingRef, Journal, Subject,
};
use lf_core::num::{Amount, Carry, NumError, allocate};
use lf_core::phase::{Module, Phase};
use lf_core::rng::{Family, RngRoot};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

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

#[derive(Serialize)]
#[serde(bound = "")]
struct StateRef<'a, A: Asset> {
    book: &'a BookState<A>,
    flows: &'a [FlowState],
}

#[derive(Deserialize)]
#[serde(bound = "")]
struct StateOwned<A: Asset> {
    book: BookState<A>,
    flows: Vec<FlowState>,
}

/// Неизменяемые указатели, которые строятся из сценария.
#[derive(Debug, Clone)]
struct Index<A: Asset> {
    /// Потоки каждой фазы, упорядоченные по источнику, активу, приоритету и номеру.
    by_phase: BTreeMap<Phase, Vec<FlowId>>,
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
}

pub(crate) struct DayCtx<'a> {
    pub date: SimDate,
    pub rng: &'a RngRoot,
    pub journal: &'a mut Journal,
    /// Число людей на каждом счёте людей на начало фазы.
    pub headcount: &'a [i64],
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

    pub fn restore(setup: &BookSetup<A>, bytes: &[u8]) -> Result<Self, String> {
        let state: StateOwned<A> = postcard::from_bytes(bytes).map_err(|e| e.to_string())?;
        if state.flows.len() != setup.flows.len() {
            return Err("число потоков не совпадает со сценарием".to_owned());
        }
        let book = Book::restore(setup.accounts.clone(), state.book).map_err(|e| e.to_string())?;
        Ok(Self::assemble(setup, book, state.flows))
    }

    fn assemble(setup: &BookSetup<A>, book: Book<A>, flows: Vec<FlowState>) -> Self {
        let defs = setup.flows.clone();
        let mut index = Index {
            by_phase: BTreeMap::new(),
            inflows: BTreeMap::new(),
            outflows: BTreeMap::new(),
            schedule: BTreeMap::new(),
            holdings: Vec::new(),
        };
        for (id, def) in defs.iter() {
            let phase = phase_of(def.kind);
            index
                .by_phase
                .entry(phase)
                .or_insert_with(Vec::new)
                .push(id);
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
        for ids in index.by_phase.values_mut() {
            ids.sort_by_key(|id| {
                let def = &defs[*id];
                (def.from, def.asset, def.priority, *id)
            });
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
        }
    }

    /// Двоичный вид состояния. Одинаковые состояния дают одинаковые байты.
    pub fn encode(&self, buffer: Vec<u8>) -> Vec<u8> {
        let state = StateRef {
            book: self.book.state(),
            flows: &self.flows,
        };
        postcard::to_extend(&state, buffer).expect("состояние всегда можно записать")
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
        let event = ctx
            .journal
            .event(ctx.date, Phase::Open, kind, subject, vec![cause]);
        let grew = match kind {
            EventKind::FlowStarted => true,
            EventKind::FlowStopped => false,
            EventKind::FlowChanged { from, to } => to > from,
        };
        let baseline = self.defs[id].amount.raw();
        let state = &mut self.flows[id.index()];
        if grew {
            state.boosted = Some((event, size));
            if state.amount >= baseline {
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

    fn plan(&mut self, id: FlowId, ctx: &DayCtx<'_>, jitter: &Family) -> Result<i64, NumError> {
        let def = &self.defs[id];
        let state = &mut self.flows[id.index()];
        if !state.running || state.amount == 0 {
            return Ok(0);
        }
        let base = def
            .per
            .planned(state.amount, ctx.date, ctx.headcount, &mut state.carry)?;
        if def.jitter == 0 || base == 0 {
            return Ok(base);
        }
        let limit = i64::from(def.jitter);
        let shift = jitter.stream(u64::from(id.0)).between(-limit, limit);
        let planned = i128::from(base) * i128::from(1000 + shift) / 1000;
        i64::try_from(planned).map_err(|_| NumError::Overflow)
    }

    /// Исполняет потоки одной фазы.
    ///
    /// Доступное количество считается по остаткам на начало фазы, поэтому полученное в этой же
    /// фазе не раздаётся дальше, а порядок обхода не влияет на результат.
    pub fn settle(&mut self, phase: Phase, ctx: &mut DayCtx<'_>) -> Result<(), BookError> {
        let Some(ids) = self.index.by_phase.get(&phase).cloned() else {
            return Ok(());
        };
        let system = match A::BOOK {
            BookKind::Goods => "flow.goods",
            BookKind::Money => "flow.money",
            BookKind::People => "flow.people",
        };
        let jitter = ctx.rng.family(system, ctx.date, "jitter");
        for id in &ids {
            let planned = self
                .plan(*id, ctx, &jitter)
                .map_err(|source| BookError::Number {
                    book: A::BOOK,
                    account: self.defs[*id].key.clone(),
                    source,
                })?;
            self.planned[id.index()] = planned;
        }
        let source = |id: &FlowId| (self.defs[*id].from, self.defs[*id].asset);
        let groups: Vec<&[FlowId]> = ids.chunk_by(|a, b| source(a) == source(b)).collect();
        for group in &groups {
            self.grant(group)?;
        }
        for id in &ids {
            let def = &self.defs[*id];
            let amount = self.done[id.index()];
            if amount > 0 {
                let posting = Posting {
                    kind: def.kind,
                    from: def.from,
                    to: def.to,
                    asset: def.asset,
                    amount: A::Amount::from_raw(amount),
                };
                let who = PostCtx {
                    module: Module::Core,
                    phase,
                };
                self.book.post(who, &posting)?;
            }
        }
        for group in &groups {
            self.record_shortfalls(group, ctx);
        }
        Ok(())
    }

    /// Делит остаток источника между потоками: сначала по приоритету, внутри него по плану.
    fn grant(&mut self, group: &[FlowId]) -> Result<(), BookError> {
        let first = &self.defs[group[0]];
        let (from, asset) = (first.from, first.asset);
        if self.book.accounts()[from].kind == AccountKind::Boundary {
            for id in group {
                self.done[id.index()] = self.planned[id.index()];
            }
            return Ok(());
        }
        let mut left = self.book.balance(from, asset).raw();
        for class in group.chunk_by(|a, b| self.defs[*a].priority == self.defs[*b].priority) {
            let wanted: Vec<i64> = class.iter().map(|id| self.planned[id.index()]).collect();
            let total: i128 = wanted.iter().map(|w| i128::from(*w)).sum();
            let shares = if total <= i128::from(left) {
                wanted
            } else {
                allocate(left, &wanted).map_err(|source| BookError::Number {
                    book: A::BOOK,
                    account: self.book.accounts()[from].key.clone(),
                    source,
                })?
            };
            for (id, share) in class.iter().zip(shares) {
                self.done[id.index()] = share;
                left -= share;
            }
        }
        Ok(())
    }

    fn record_shortfalls(&mut self, group: &[FlowId], ctx: &mut DayCtx<'_>) {
        let missing =
            |system: &Self, id: FlowId| system.planned[id.index()] - system.done[id.index()];
        let total: i128 = group.iter().map(|id| i128::from(missing(self, *id))).sum();
        let deficit = (total > 0).then(|| {
            let def = &self.defs[group[0]];
            let amount = i64::try_from(total).unwrap_or(i64::MAX);
            let causes = self.deficit_causes(def.from, def.asset, amount, ctx.journal);
            ctx.journal.report(
                EpisodeKind::AccountDeficit,
                Self::holding(def.from, def.asset),
                ctx.date,
                amount,
                &causes,
            )
        });
        for id in group {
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

    /// Почему на счёте не хватает актива: смотрим на входящие и исходящие потоки.
    fn deficit_causes(
        &self,
        account: A::Account,
        asset: A,
        missing: i64,
        journal: &Journal,
    ) -> Vec<CauseLink> {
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
        if causes.is_empty() {
            causes.push(CauseLink {
                source: CauseRef::Initial,
                role: CauseRole::Limit,
                weight: missing,
            });
        }
        causes
    }

    /// Конец дня: дефицит счёта закрыт, когда ни один его исходящий поток не страдает.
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
                let ids = self.index.outflows.get(&key).map_or(&[][..], Vec::as_slice);
                !ids.iter().any(|id| {
                    journal
                        .open_episode(EpisodeKind::FlowShortfall, Self::subject(*id))
                        .is_some()
                })
            })
            .map(|(_, subject)| subject)
            .collect();
        for subject in healed {
            journal.close(EpisodeKind::AccountDeficit, subject, date);
        }
    }
}
