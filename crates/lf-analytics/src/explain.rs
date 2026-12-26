//! Ответ на вопрос «почему изменился остаток».

use lf_core::book::{Asset, BookKind};
use lf_core::condition::Factor;
use lf_core::date::SimDate;
use lf_core::history::{Metric, SeriesKey};
use lf_core::id::{Id, SpeedId};
use lf_core::journal::{
    CauseLink, CauseRef, Episode, EpisodeKind, Event, FlowRef, HoldingRef, Subject,
};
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
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// Вклад одного потока за период.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub flow: FlowRef,
    /// Со знаком: поступление положительно.
    pub change: i64,
    /// Сколько поток должен был передать, без знака.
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

/// Раскладывает изменение остатка за дни [from, to] на потоки и причины.
pub fn explain(
    file: &SaveFile,
    scenario: &Scenario,
    holding: HoldingRef,
    from: SimDate,
    to: SimDate,
) -> Result<Explanation, ExplainError> {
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
        let total = |metric| -> Result<i64, StoreError> {
            let key = SeriesKey {
                subject: Subject::Flow(*flow),
                metric,
            };
            Ok(file.series(key, from, to)?.iter().map(|(_, v)| v).sum())
        };
        let (done, short) = (total(Metric::Done)?, total(Metric::Short)?);
        if done != 0 || short != 0 {
            parts.push(Part {
                flow: *flow,
                change: sign * done,
                planned: done + short,
            });
        }
    }
    parts.sort_by_key(|part| (part.change < 0, -part.change.abs(), part.flow));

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
