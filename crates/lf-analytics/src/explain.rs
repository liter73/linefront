//! Ответы на вопросы «почему изменился остаток» и «почему изменилась готовность».

use crate::forces::{Unit, units};
use lf_core::book::{Asset, BookKind};
use lf_core::condition::{Factor, Term};
use lf_core::date::SimDate;
use lf_core::history::{Metric, SeriesKey};
use lf_core::id::{FormationId, GoodId, Id, SpeedId};
use lf_core::journal::{
    CauseLink, CauseRef, Episode, EpisodeKind, Event, EventKind, FlowRef, HoldingRef, Subject,
};
use lf_core::num::Share;
use lf_military::org::Formation;
use lf_military::state::Ability;
use lf_military::supply::Strength;
use lf_sim::Forces;
use lf_sim::scenario::{BookSetup, Scenario};
use lf_store::{SaveFile, StoreError};
use std::collections::BTreeSet;

/// Глубже цепочка не разворачивается, чтобы ответ оставался читаемым.
const MAX_DEPTH: usize = 40;

#[derive(Debug, thiserror::Error)]
pub enum ExplainError {
    #[error("мир ещё не посчитан ни на один день, объяснять пока нечего")]
    NotStarted,
    #[error("за период с {from} по {to} данных нет, в файле дни с {first} по {last}")]
    NoData {
        from: SimDate,
        to: SimDate,
        first: SimDate,
        last: SimDate,
    },
    #[error("для этого счёта и актива движение не ведётся")]
    NoSeries,
    #[error("«{name}» в это время не существует")]
    NoUnit { name: String },
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// Что меняло остаток.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Source {
    Flow(FlowRef),
    /// Подразделение получило от того, кто его снабжает.
    Supply,
    /// Подразделение выдало тем, кого снабжает.
    HandOut,
    /// Подразделение израсходовало.
    Use,
    /// Поломки и ремонт: исправные и неисправные машины считаются отдельно.
    Repair,
    /// У людей закончилась служба.
    Leave,
}

/// Вклад одного источника за период.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub source: Source,
    /// Со знаком: поступление положительно.
    pub change: i64,
    /// Сколько поток должен был передать, без знака. У остальных источников столько же, сколько
    /// в `change`.
    pub planned: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CauseNode {
    pub node: Node,
    /// Доля среди причин того же следствия, проценты. Нет, если причина одна.
    pub percent: Option<u32>,
    pub causes: Vec<CauseNode>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node {
    Event(Event),
    Episode(Episode),
    /// Действие игрока.
    Input(u32),
    /// Источник скорости линии фронта.
    Speed(SpeedId),
    /// Условие, от которого способность подразделения зависит сильнее всего.
    Factor(Factor),
    /// Так задано сценарием.
    Initial,
    /// Причина уже показана выше.
    Repeated,
    /// Цепочка длиннее, чем показано.
    Deeper,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Explanation {
    pub holding: HoldingRef,
    pub from: SimDate,
    pub to: SimDate,
    /// Остаток на конец дня перед `from`.
    pub opening: i64,
    pub closing: i64,
    pub parts: Vec<Part>,
    pub causes: Vec<CauseNode>,
}

/// Почему изменилась способность подразделения за дни [from, to].
#[derive(Debug, Clone, PartialEq)]
pub struct AbilityChange {
    pub unit: FormationId,
    pub from: SimDate,
    pub to: SimDate,
    pub before: Ability,
    pub after: Ability,
    /// Вклад каждого множителя, от самого заметного. Сумма равна изменению способности.
    pub parts: Vec<(Factor, f64)>,
    /// Из чего сложилось изменение подготовки, организованности и запаса сил.
    pub terms: Vec<(Term, f64)>,
    /// Сколько людей пришло и ушло.
    pub arrived: i64,
    pub left: i64,
    /// Сколько машин исправно и сколько в ремонте, до и после.
    pub machines: [[i64; 2]; 2],
    /// Чего не хватало, от самой большой нехватки.
    pub short: Vec<GoodId>,
    /// Среднее участие в боевых действиях.
    pub activity: f64,
    /// Когда подразделение меняло главное дело.
    pub tasks: Vec<Event>,
    /// Откуда взялась нехватка.
    pub causes: Vec<CauseNode>,
}

/// Дни периода, которые есть в файле.
fn period(file: &SaveFile, from: SimDate, to: SimDate) -> Result<(SimDate, SimDate), ExplainError> {
    let first = file.start()?.next();
    let last = file.date();
    if last < first {
        return Err(ExplainError::NotStarted);
    }
    let (asked_from, asked_to) = (from, to);
    let (from, to) = (from.max(first), to.min(last));
    if from > to {
        return Err(ExplainError::NoData {
            from: asked_from,
            to: asked_to,
            first,
            last,
        });
    }
    Ok((from, to))
}

/// Сумма ряда за дни [from, to].
fn total(
    file: &SaveFile,
    subject: Subject,
    metric: Metric,
    (from, to): (SimDate, SimDate),
) -> Result<i64, StoreError> {
    let days = file.series(SeriesKey { subject, metric }, from, to)?;
    Ok(days.iter().map(|(_, value)| value).sum())
}

/// Раскладывает изменение остатка за дни [from, to] на источники и причины.
pub fn explain(
    file: &SaveFile,
    scenario: &Scenario,
    forces: Option<&Forces>,
    holding: HoldingRef,
    from: SimDate,
    to: SimDate,
) -> Result<Explanation, ExplainError> {
    let first = file.start()?.next();
    let (from, to) = period(file, from, to)?;
    let balance = SeriesKey {
        subject: Subject::Holding(holding),
        metric: Metric::Balance,
    };
    let values = file.series(balance, from.add_days(-1), to)?;
    let (Some(opening), Some(closing)) = (values.first(), values.last()) else {
        return Err(ExplainError::NoSeries);
    };

    let touching = match holding.book {
        BookKind::Goods => touching(&scenario.goods, holding),
        BookKind::Money => touching(&scenario.money, holding),
        BookKind::People => touching(&scenario.people, holding),
    };
    let mut parts = Vec::new();
    for (flow, sign) in &touching {
        let total = |metric| total(file, Subject::Flow(*flow), metric, (from, to));
        let (done, short) = (total(Metric::Done)?, total(Metric::Short)?);
        if done != 0 || short != 0 {
            parts.push(Part {
                source: Source::Flow(*flow),
                change: sign * done,
                planned: done + short,
            });
        }
    }
    if let Some(forces) = forces {
        let flows: i64 = parts.iter().map(|part| part.change).sum();
        let rest = closing.1 - opening.1 - flows;
        parts.extend(unit_parts(file, forces, holding, (from, to), rest)?);
    }
    parts.sort_by_key(|part| (part.change < 0, -part.change.abs(), part.source));

    let mut tree = Tree {
        file,
        shown: BTreeSet::new(),
    };
    let mut causes = Vec::new();
    let mut root = |source: CauseRef| -> Result<(), ExplainError> {
        if !tree.shown.contains(&source) {
            causes.push(tree.node(source, None, 0)?);
        }
        Ok(())
    };
    for episode in file.episodes_of(Subject::Holding(holding), from, to)? {
        if episode.kind == EpisodeKind::AccountDeficit {
            root(CauseRef::Episode(episode.id))?;
        }
    }
    for (flow, sign) in &touching {
        let subject = Subject::Flow(*flow);
        if *sign > 0 {
            for episode in file.episodes_of(subject, from, to)? {
                root(CauseRef::Episode(episode.id))?;
            }
        }
        // Поток, остановленный до начала периода, тоже объясняет, почему поступлений нет.
        let events = file.events_of(subject, first, to)?;
        let earlier = events.iter().rfind(|event| event.date < from);
        let within = events.iter().filter(|event| event.date >= from);
        for event in earlier.into_iter().chain(within) {
            root(CauseRef::Event(event.id))?;
        }
    }
    Ok(Explanation {
        holding,
        from,
        to,
        opening: opening.1,
        closing: closing.1,
        parts,
        causes,
    })
}

/// Перемены на счёте подразделения, которые идут мимо потоков. `rest` — сколько потоки не
/// объяснили.
fn unit_parts(
    file: &SaveFile,
    forces: &Forces,
    holding: HoldingRef,
    days: (SimDate, SimDate),
    rest: i64,
) -> Result<Vec<Part>, StoreError> {
    let owner = |formation: &Formation| match holding.book {
        BookKind::Goods => formation.goods.0 == holding.account,
        BookKind::People => formation.people.0 == holding.account,
        BookKind::Money => false,
    };
    let formations = forces.organization().formations();
    if !formations.iter().any(|(_, formation)| owner(formation)) {
        return Ok(Vec::new());
    }
    let mut stocks = forces.norms().stocks.iter();
    let parts = if holding.book == BookKind::People {
        vec![(Source::Leave, rest)]
    } else if stocks.any(|stock| stock.good.0 == holding.asset) {
        let total = |metric| total(file, Subject::Holding(holding), metric, days);
        let (received, used) = (total(Metric::Received)?, total(Metric::Used)?);
        vec![
            (Source::Supply, received),
            (Source::Use, -used),
            (Source::HandOut, rest - received + used),
        ]
    } else {
        vec![(Source::Repair, rest)]
    };
    let parts = parts.into_iter().filter(|(_, change)| *change != 0);
    let part = |(source, change): (Source, i64)| Part {
        source,
        change,
        planned: change.abs(),
    };
    Ok(parts.map(part).collect())
}

/// Раскладывает изменение способности подразделения за дни [from, to] на множители и причины.
pub fn explain_unit(
    file: &SaveFile,
    forces: &Forces,
    unit: FormationId,
    from: SimDate,
    to: SimDate,
) -> Result<AbilityChange, ExplainError> {
    let formation = &forces.organization().formations()[unit];
    let (from, to) = period(file, from, to)?;
    let from = formation.formed.map_or(from, |day| from.max(day.next()));
    let to = formation
        .disbanded
        .map_or(to, |end| to.min(end.add_days(-1)));
    if from > to {
        let name = formation.name.clone();
        return Err(ExplainError::NoUnit { name });
    }
    let look = |date| units(file, forces, &[unit], date).map(|mut units| units.remove(0));
    let (before, after) = (look(from.add_days(-1))?, look(to)?);
    let rules = forces.rules();
    let parts = rules.contributions(&before.ability.factors, &after.ability.factors);
    let mut parts: Vec<(Factor, f64)> = Factor::ALL.into_iter().zip(parts).collect();
    parts.sort_by(|a, b| b.1.abs().total_cmp(&a.1.abs()));

    let subject = Subject::Formation(unit);
    let sum = |metric| total(file, subject, metric, (from, to));
    let share = |metric| Ok::<f64, StoreError>(sum(metric)? as f64 / Share::SCALE as f64);
    let terms = Term::ALL.into_iter();
    let terms = terms.map(|term| Ok((term, share(Metric::Term(term))?)));
    let arrived = sum(Metric::Arrived)?;
    let people = |unit: &Unit| unit.strength.people.iter().sum::<i64>();
    let machines = |unit: &Unit| {
        let Strength { ready, broken, .. } = &unit.strength;
        [ready, broken].map(|counts| counts.iter().sum::<i64>())
    };

    let mut tree = Tree {
        file,
        shown: BTreeSet::new(),
    };
    let mut shortages = Vec::new();
    for stock in &forces.norms().stocks {
        let holding = Subject::Holding(HoldingRef {
            book: GoodId::BOOK,
            account: formation.goods.0,
            asset: stock.good.0,
        });
        let mut episodes = file.episodes_of(holding, from, to)?;
        episodes.retain(|episode| episode.kind == EpisodeKind::AccountDeficit);
        let missing: i128 = episodes.iter().map(|episode| episode.integral).sum();
        if missing > 0 {
            shortages.push((missing, stock.good, episodes));
        }
    }
    shortages.sort_by_key(|(missing, good, _)| (std::cmp::Reverse(*missing), *good));
    let mut causes = Vec::new();
    for episode in shortages.iter().flat_map(|(_, _, episodes)| episodes) {
        causes.push(tree.node(CauseRef::Episode(episode.id), None, 0)?);
    }
    let mut tasks = file.events_of(subject, from, to)?;
    tasks.retain(|event| matches!(event.kind, EventKind::FocusChanged { .. }));
    Ok(AbilityChange {
        unit,
        from,
        to,
        parts,
        terms: terms.collect::<Result<_, StoreError>>()?,
        arrived,
        left: arrived - (people(&after) - people(&before)),
        machines: [machines(&before), machines(&after)],
        short: shortages.into_iter().map(|(_, good, _)| good).collect(),
        activity: share(Metric::Activity)? / f64::from(to.days() - from.days() + 1),
        tasks,
        causes,
        before: before.ability,
        after: after.ability,
    })
}

/// Потоки, которые меняют остаток, и знак изменения.
fn touching<A: Asset>(setup: &BookSetup<A>, holding: HoldingRef) -> Vec<(FlowRef, i64)> {
    let account = A::Account::from_index(holding.account as usize);
    setup
        .flows
        .iter()
        .filter(|(_, def)| def.asset.index() == holding.asset as usize)
        .filter_map(|(flow, def)| {
            let sign = if def.to == Some(account) {
                1
            } else if def.from == account {
                -1
            } else {
                return None;
            };
            let book = A::BOOK;
            Some((FlowRef { book, flow }, sign))
        })
        .collect()
}

struct Tree<'a> {
    file: &'a SaveFile,
    shown: BTreeSet<CauseRef>,
}

impl Tree<'_> {
    fn node(
        &mut self,
        source: CauseRef,
        percent: Option<u32>,
        depth: usize,
    ) -> Result<CauseNode, ExplainError> {
        let leaf = |node| CauseNode {
            node,
            percent,
            causes: Vec::new(),
        };
        if let CauseRef::Initial = source {
            return Ok(leaf(Node::Initial));
        }
        if !self.shown.insert(source) {
            return Ok(leaf(Node::Repeated));
        }
        if depth >= MAX_DEPTH {
            return Ok(leaf(Node::Deeper));
        }
        let lost = || StoreError::Corrupt("в журнале нет записи о причине".to_owned());
        let (node, links) = match source {
            CauseRef::Event(id) => {
                let event = self.file.event(id)?.ok_or_else(lost)?;
                let links = event.causes.clone();
                (Node::Event(event), links)
            }
            CauseRef::Episode(id) => {
                let episode = self.file.episode(id)?.ok_or_else(lost)?;
                let links = episode.causes.clone();
                (Node::Episode(episode), links)
            }
            CauseRef::Input(id) => return Ok(leaf(Node::Input(id.0))),
            CauseRef::Speed(id) => return Ok(leaf(Node::Speed(id))),
            CauseRef::Factor(factor) => return Ok(leaf(Node::Factor(factor))),
            CauseRef::Initial => return Ok(leaf(Node::Initial)),
        };
        let causes = links
            .iter()
            .zip(percents(&links))
            .map(|(link, percent)| self.node(link.source, percent, depth + 1))
            .collect::<Result<_, _>>()?;
        Ok(CauseNode {
            node,
            percent,
            causes,
        })
    }
}

/// Доли причин в процентах по их весам.
fn percents(links: &[CauseLink]) -> Vec<Option<u32>> {
    let total: i128 = links.iter().map(|link| i128::from(link.weight)).sum();
    links
        .iter()
        .map(|link| {
            (links.len() > 1 && total > 0)
                .then(|| u32::try_from(i128::from(link.weight) * 100 / total).unwrap_or(0))
        })
        .collect()
}
