//! Распоряжения: кто, кому и что приказал, что штаб при этом знал и чем всё кончилось.

use crate::forces::{ForcesError, exact_report};
use lf_core::condition::Factor;
use lf_core::date::SimDate;
use lf_core::directive::{Order, Outcome, Verdict};
use lf_core::id::{DirectiveId, FormationId};
use lf_core::journal::{CauseRef, Event, EventKind, Subject};
use lf_core::num::Share;
use lf_sim::Forces;
use lf_store::{SaveFile, StoreError};
use std::collections::BTreeMap;

/// Распоряжение от выдачи до конца.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Story {
    pub id: DirectiveId,
    pub date: SimDate,
    pub issuer: FormationId,
    pub recipient: FormationId,
    pub order: Order,
    /// Что привело к решению.
    pub cause: CauseRef,
    /// Что записано о нём дальше, по порядку.
    pub steps: Vec<Event>,
}

impl Story {
    /// Ответ исполнителя. Нет, пока распоряжение в пути.
    pub fn verdict(&self) -> Option<(SimDate, Verdict)> {
        self.steps.iter().find_map(|event| match event.kind {
            EventKind::DirectiveAssessed { verdict, .. } => Some((event.date, verdict)),
            _ => None,
        })
    }

    /// Нет, пока распоряжение исполняется, и у отклонённого.
    pub fn outcome(&self) -> Option<(SimDate, Outcome)> {
        self.steps.iter().find_map(|event| match event.kind {
            EventKind::DirectiveFinished { outcome, .. } => Some((event.date, outcome)),
            _ => None,
        })
    }

    /// День отказа или исхода.
    pub fn ended(&self) -> Option<SimDate> {
        let refused = self.verdict();
        let refused = refused.filter(|(_, verdict)| matches!(verdict, Verdict::Refused(_)));
        let outcome = self.outcome().map(|(day, _)| day);
        outcome.or(refused.map(|(day, _)| day))
    }

    /// Отдало ли подразделение это распоряжение, получило его или упомянуто в нём.
    pub fn touches(&self, unit: FormationId) -> bool {
        [self.issuer, self.recipient].contains(&unit) || self.order.others().contains(&unit)
    }
}

/// Все распоряжения мира по порядку.
pub fn orders(file: &SaveFile) -> Result<Vec<Story>, StoreError> {
    let mut stories = BTreeMap::new();
    for event in file.events(file.start()?, file.date())? {
        let Subject::Formation(subject) = event.subject else {
            continue;
        };
        match event.kind {
            EventKind::DirectiveIssued {
                id,
                recipient,
                order,
            } => {
                let story = Story {
                    id,
                    date: event.date,
                    issuer: subject,
                    recipient,
                    order,
                    cause: event
                        .causes
                        .first()
                        .map_or(CauseRef::Initial, |link| link.source),
                    steps: Vec::new(),
                };
                stories.insert(id, story);
            }
            EventKind::DirectiveAssessed { id, .. }
            | EventKind::DirectiveFinished { id, .. }
            | EventKind::CargoSent { id, .. }
            | EventKind::CargoArrived { id, .. }
            | EventKind::CargoTurned { id, .. } => {
                let story = stories.get_mut(&id);
                let lost = || StoreError::Corrupt("в журнале нет самого распоряжения".to_owned());
                story.ok_or_else(lost)?.steps.push(event);
            }
            _ => {}
        }
    }
    Ok(stories.into_values().collect())
}

/// На чём основано решение и как всё было на самом деле.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Basis {
    /// О ком сводка, вместе со всеми, кем он командует.
    pub about: FormationId,
    /// На конец какого дня были данные.
    pub day: SimDate,
    pub factor: Factor,
    /// Что штаб понял из сводки.
    pub known: f64,
    /// Что было вечером накануне решения.
    pub real: f64,
}

/// Нет у распоряжений сценария: их штаб не выбирал.
pub fn basis(
    file: &SaveFile,
    forces: &Forces,
    story: &Story,
) -> Result<Option<Basis>, ForcesError> {
    let CauseRef::Known {
        about,
        day,
        factor,
        value,
    } = story.cause
    else {
        return Ok(None);
    };
    let real = exact_report(file, forces, about, story.date)?;
    Ok(Some(Basis {
        about,
        day,
        factor,
        known: value as f64 / Share::SCALE as f64,
        real: real.value(factor),
    }))
}
