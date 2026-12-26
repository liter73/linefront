//! Штабы внутри мира: кто кому докладывает и что из этого узнаёт.

use super::orders::Cargo;
use super::{Forces, trigger};
use crate::scenario::{CommandSetup, PlannedOrder, Transit};
use lf_core::date::SimDate;
use lf_core::directive::{Item, Order};
use lf_core::id::{FormationId, Id, StateId, Table};
use lf_core::journal::{CauseRef, EpisodeKind, Journal, Subject};
use lf_core::rng::RngRoot;
use lf_military::command::{CommandRules, Desk, Report};
use lf_military::directive::{Directive, Stage};
use lf_military::org::{Formation, Headquarters};
use lf_military::supply::Strength;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Раздел состояния. У подразделения без штаба стол пуст.
#[derive(Serialize, Deserialize)]
pub(super) struct State {
    pub desks: Table<FormationId, Desk>,
    /// Распоряжения, о которых ещё кто-то помнит, по порядку номеров.
    pub directives: Vec<Directive>,
    pub cargo: Vec<Cargo>,
    /// Номер следующего распоряжения.
    pub next: u32,
}

pub(super) struct Command {
    pub rules: CommandRules,
    pub transit: Vec<Transit>,
    /// Распоряжения сценария по порядку дат.
    pub plan: Vec<PlannedOrder>,
    pub state: State,
}

/// Сколько чего есть в мире. Номера из файла не могут быть больше.
pub(super) struct Shape {
    pub formations: usize,
    pub classes: usize,
    pub equipment: usize,
    pub goods: usize,
}

impl Command {
    pub fn new(setup: &CommandSetup, formations: usize) -> Self {
        Self::assemble(
            setup,
            State {
                desks: (0..formations).map(|_| Desk::default()).collect(),
                directives: Vec::new(),
                cargo: Vec::new(),
                next: 0,
            },
        )
    }

    fn assemble(setup: &CommandSetup, state: State) -> Self {
        Self {
            rules: setup.rules.clone(),
            transit: setup.transit.clone(),
            plan: setup.orders.clone(),
            state,
        }
    }

    /// Кого приказано снабжать раньше остальных.
    pub fn urgent(&self) -> BTreeSet<FormationId> {
        let orders = self.state.directives.iter().filter(|order| {
            order.order == Order::Priority && matches!(order.stage, Stage::Running(_))
        });
        orders.map(|order| order.recipient).collect()
    }

    pub fn encode(&self) -> Vec<u8> {
        postcard::to_allocvec(&self.state).expect("состояние всегда можно записать")
    }

    pub fn restore(setup: &CommandSetup, bytes: &[u8], shape: &Shape) -> Result<Self, String> {
        let state: State = postcard::from_bytes(bytes).map_err(|e| e.to_string())?;
        let desks = state.desks.rows();
        let fits = |desk: &Desk| desk.fits(shape.formations, shape.classes, shape.equipment);
        if desks.len() != shape.formations || !desks.iter().all(fits) {
            return Err("сводки штабов не совпадают со сценарием".to_owned());
        }
        let formation = |id: &FormationId| id.index() < shape.formations;
        let item = |(item, count): &(Item, i64)| {
            *count >= 0
                && match item {
                    Item::People(id) => id.index() < shape.classes,
                    Item::Equipment(id) => id.index() < shape.equipment,
                }
        };
        let known = |directive: &Directive| {
            let Directive {
                issuer,
                recipient,
                order,
                moves,
                ..
            } = directive;
            let mut ids = [issuer, recipient].into_iter().chain(order.others());
            ids.all(formation) && order.items().iter().chain(moves).all(item)
        };
        if !state.directives.iter().all(known) || !state.cargo.iter().all(|cargo| cargo.fits(shape))
        {
            return Err("распоряжения ссылаются на то, чего в мире нет".to_owned());
        }
        Ok(Self::assemble(setup, state))
    }
}

impl Forces {
    /// Что лежит на столе у штаба. Нет, если у подразделения нет штаба или сценарий не описывает
    /// командование.
    pub fn desk(&self, id: FormationId) -> Option<&Desk> {
        self.headquarters(id)?;
        let command = self.command.as_ref()?;
        Some(&command.state.desks[id])
    }

    /// Счета, на которых лежит то, что в пути. У каждой страны с войсками свои.
    pub fn roads(&self) -> impl Iterator<Item = (StateId, Transit)> {
        let roads = self.command.iter().flat_map(|command| &command.transit);
        self.armies
            .iter()
            .map(|army| army.state)
            .zip(roads.copied())
    }

    pub(super) fn headquarters(&self, id: FormationId) -> Option<&Headquarters> {
        self.types[self.formation(id).kind].headquarters.as_ref()
    }

    pub(crate) fn encode_command(&self) -> Option<Vec<u8>> {
        self.command.as_ref().map(Command::encode)
    }

    /// Что подразделение доложит о себе, а штаб и обо всех, кем он командует. Того, что едет к его
    /// подчинённым, здесь ещё нет.
    pub(super) fn own_report(
        &self,
        desk: &Desk,
        id: FormationId,
        day: SimDate,
        strength: &Strength,
    ) -> Report {
        let formation = self.formation(id);
        let Formation {
            establishment,
            status,
            ..
        } = formation;
        let staff = self.norms.staff(*establishment, *status);
        desk.summary(Report::of(id, day, staff, strength, self.state(id)))
    }

    /// P05: каждый докладывает о вчерашнем дне тому, кто им командует, затем штабы разбирают то,
    /// что до них дошло. Штаб докладывает то, что знал сам на вчерашний вечер.
    pub(crate) fn report(&mut self, date: SimDate, rng: &RngRoot, journal: &mut Journal) {
        let Some(mut command) = self.command.take() else {
            return;
        };
        let yesterday = date.add_days(-1);
        let State {
            desks, directives, ..
        } = &mut command.state;
        let report = |id: FormationId| {
            let chief = self.structure.chief(id)?;
            let strength = &self.strengths[id.index()];
            Some((chief, self.own_report(&desks[id], id, yesterday, strength)))
        };
        let mut reports: Vec<Option<(FormationId, Report)>> = self.ids().map(report).collect();
        for directive in directives.iter() {
            if let Some((_, report)) = &mut reports[directive.issuer.index()] {
                for (item, count) in directive.in_transit(&desks[directive.issuer]) {
                    report.add(item, count);
                }
            }
        }
        for (chief, report) in reports.into_iter().flatten() {
            let headquarters = self.headquarters(chief);
            let delay = headquarters.expect("командует только штаб").delay_days;
            desks[chief].send(report, yesterday.add_days(delay as i32));
        }
        let noise = rng.family("command", date, "report");
        for id in self.ids() {
            let Some(Headquarters { capacity, .. }) = self.headquarters(id) else {
                continue;
            };
            let pair = |junior: FormationId| u64::from(id.0) << 32 | u64::from(junior.0);
            let noise = |junior: FormationId| noise.stream(pair(junior));
            let juniors = self.structure.juniors(id);
            let desk = &mut desks[id];
            desk.read(date, *capacity, juniors, &command.rules, noise);
            note_overload(desk, id, juniors.len() >= *capacity as usize, date, journal);
        }
        self.command = Some(command);
    }
}

/// Записывает, что штаб не успевает. Одна запись длится, пока он не проживёт неделю без спешки.
fn note_overload(
    desk: &Desk,
    id: FormationId,
    crowded: bool,
    date: SimDate,
    journal: &mut Journal,
) {
    let (kind, subject) = (EpisodeKind::Overload, Subject::Formation(id));
    if desk.left() > 0 {
        // Подчинённых слишком много само по себе или к сводкам добавились распоряжения.
        let task = desk.task().filter(|_| !crowded);
        let cause = trigger(task.map_or(CauseRef::Initial, CauseRef::Event));
        journal.report(kind, subject, date, i64::from(desk.left()), &[cause]);
    } else if desk.is_calm() {
        journal.close(kind, subject, date);
    }
}
