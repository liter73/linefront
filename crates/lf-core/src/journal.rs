//! Журнал причин. Причина записывается в момент расчёта, а не восстанавливается позже.
//!
//! Событие — разовое изменение. Эпизод — длящееся состояние: он открывается один раз, копит
//! итог и закрывается, поэтому тысяча дней дефицита даёт одну запись.

use crate::book::BookKind;
use crate::condition::{Factor, Focus};
use crate::date::SimDate;
use crate::directive::{Order, Outcome, Verdict};
use crate::geo::Side;
use crate::id::{
    DirectiveId, EpisodeId, EventId, FlowId, FormationId, InputId, SiteId, SpeedId, StateId,
};
use crate::phase::Phase;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct FlowRef {
    pub book: BookKind,
    pub flow: FlowId,
}

/// Остаток одного актива на одном счёте.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct HoldingRef {
    pub book: BookKind,
    pub account: u32,
    pub asset: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Subject {
    Flow(FlowRef),
    Holding(HoldingRef),
    // Новые варианты дописываются в конец: номер варианта хранится в файлах.
    Site(SiteId),
    State(StateId),
    /// Источник скорости линии фронта.
    Speed(SpeedId),
    World,
    Formation(FormationId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum CauseRef {
    Event(EventId),
    Episode(EpisodeId),
    Input(InputId),
    /// Так мир устроен с самого начала: расход больше поступления.
    Initial,
    /// Источник скорости линии фронта.
    Speed(SpeedId),
    /// Состояние того же подразделения, о котором событие.
    Factor(Factor),
    /// Что штаб знал о подразделении, когда решал.
    Known {
        about: FormationId,
        /// На конец какого дня были его данные.
        day: SimDate,
        factor: Factor,
        /// Значение, каким его видел штаб, миллионные доли.
        value: i64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CauseRole {
    /// Причина запустила изменение.
    Trigger,
    /// Причина не даёт достичь нужного уровня.
    Limit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CauseLink {
    pub source: CauseRef,
    pub role: CauseRole,
    /// Величина вклада в день, когда причина замечена. Доли считаются от суммы весов.
    pub weight: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum EventKind {
    FlowStarted,
    FlowStopped,
    FlowChanged {
        from: i64,
        to: i64,
    },
    /// Владелец больше не контролирует объект уверенно.
    SiteContested,
    SiteTaken {
        side: Side,
    },
    /// Линия дошла до края карты, дальше она не считается.
    LineAtEdge,
    /// Подразделение выбрало другое главное дело.
    FocusChanged {
        to: Focus,
    },
    /// Штаб отдал распоряжение. Предмет события — штаб.
    DirectiveIssued {
        id: DirectiveId,
        recipient: FormationId,
        order: Order,
    },
    /// Исполнитель получил распоряжение и ответил. Предмет — исполнитель.
    DirectiveAssessed {
        id: DirectiveId,
        verdict: Verdict,
    },
    /// Предмет — исполнитель.
    DirectiveFinished {
        id: DirectiveId,
        outcome: Outcome,
    },
    /// По распоряжению уехали люди и имущество. Предмет — отправитель.
    CargoSent {
        id: DirectiveId,
        to: FormationId,
        /// Остатки отправителя и насколько они уменьшились.
        items: Vec<(HoldingRef, i64)>,
    },
    /// Груз принят. Предмет — получатель.
    CargoArrived {
        id: DirectiveId,
        from: FormationId,
        /// Остатки получателя и насколько они выросли.
        items: Vec<(HoldingRef, i64)>,
    },
    /// Получателя уже нет или мест у него не хватило, остаток едет к другому. Предмет — тот, кому
    /// его везли.
    CargoTurned {
        id: DirectiveId,
        to: FormationId,
        /// Остатки на счёте дороги и сколько из них едет дальше.
        items: Vec<(HoldingRef, i64)>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub id: EventId,
    pub date: SimDate,
    pub phase: Phase,
    pub kind: EventKind,
    pub subject: Subject,
    pub causes: Vec<CauseLink>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum EpisodeKind {
    /// На счёте не хватает актива на все заявки.
    AccountDeficit,
    /// Поток исполнен не полностью.
    FlowShortfall,
    /// Штаб не успевает прочитать сводки и разобрать распоряжения.
    Overload,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Episode {
    pub id: EpisodeId,
    pub kind: EpisodeKind,
    pub subject: Subject,
    pub opened: SimDate,
    pub closed: Option<SimDate>,
    /// Накопленная нехватка в долях единицы.
    pub integral: i128,
    pub causes: Vec<CauseLink>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Journal {
    next_event: u32,
    next_episode: u32,
    open: BTreeMap<(EpisodeKind, Subject), Episode>,
    /// Записи текущего дня, ещё не отданные в историю.
    #[serde(skip)]
    events: Vec<Event>,
    #[serde(skip)]
    closed: Vec<Episode>,
}

impl Journal {
    pub fn event(
        &mut self,
        date: SimDate,
        phase: Phase,
        kind: EventKind,
        subject: Subject,
        causes: Vec<CauseLink>,
    ) -> EventId {
        let id = EventId(self.next_event);
        self.next_event += 1;
        self.events.push(Event {
            id,
            date,
            phase,
            kind,
            subject,
            causes,
        });
        id
    }

    /// Открывает эпизод или продолжает открытый: прибавляет нехватку и новые причины.
    pub fn report(
        &mut self,
        kind: EpisodeKind,
        subject: Subject,
        date: SimDate,
        amount: i64,
        causes: &[CauseLink],
    ) -> EpisodeId {
        let next = &mut self.next_episode;
        let episode = self.open.entry((kind, subject)).or_insert_with(|| {
            let id = EpisodeId(*next);
            *next += 1;
            Episode {
                id,
                kind,
                subject,
                opened: date,
                closed: None,
                integral: 0,
                causes: Vec::new(),
            }
        });
        episode.integral += i128::from(amount);
        for cause in causes {
            if !episode.causes.iter().any(|c| c.source == cause.source) {
                episode.causes.push(*cause);
            }
        }
        episode.id
    }

    /// Закрывает эпизод, если он открыт. `date` — первый день без нехватки.
    pub fn close(&mut self, kind: EpisodeKind, subject: Subject, date: SimDate) {
        if let Some(mut episode) = self.open.remove(&(kind, subject)) {
            episode.closed = Some(date);
            self.closed.push(episode);
        }
    }

    pub fn open_episode(&self, kind: EpisodeKind, subject: Subject) -> Option<&Episode> {
        self.open.get(&(kind, subject))
    }

    pub fn open_episodes(&self) -> impl Iterator<Item = &Episode> {
        self.open.values()
    }

    /// Отдаёт события и закрытые эпизоды, накопленные с прошлого вызова.
    pub fn drain(&mut self) -> (Vec<Event>, Vec<Episode>) {
        (
            std::mem::take(&mut self.events),
            std::mem::take(&mut self.closed),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOLDING: Subject = Subject::Holding(HoldingRef {
        book: BookKind::Goods,
        account: 1,
        asset: 0,
    });

    fn link(event: u32) -> CauseLink {
        CauseLink {
            source: CauseRef::Event(EventId(event)),
            role: CauseRole::Trigger,
            weight: 5,
        }
    }

    #[test]
    fn long_deficit_is_one_episode() {
        let kind = EpisodeKind::AccountDeficit;
        let mut journal = Journal::default();
        let day = SimDate::from_days;
        let first = journal.report(kind, HOLDING, day(10), 3, &[link(1)]);
        let second = journal.report(kind, HOLDING, day(11), 4, &[link(1), link(2)]);
        assert_eq!(first, second);
        journal.close(kind, HOLDING, day(12));
        journal.close(kind, HOLDING, day(13));
        let (events, closed) = journal.drain();
        assert!(events.is_empty());
        assert_eq!(closed.len(), 1);
        assert_eq!(closed[0].integral, 7);
        assert_eq!(closed[0].causes, [link(1), link(2)]);
        assert_eq!(
            (closed[0].opened, closed[0].closed),
            (day(10), Some(day(12)))
        );

        let third = journal.report(kind, HOLDING, day(20), 1, &[]);
        assert_ne!(first, third);
        assert_eq!(journal.drain(), (vec![], vec![]));
    }
}
