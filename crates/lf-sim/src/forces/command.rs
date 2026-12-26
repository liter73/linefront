//! Штабы внутри мира: кто кому докладывает и что из этого узнаёт.

use super::Forces;
use lf_core::date::SimDate;
use lf_core::id::{FormationId, Id, Table};
use lf_core::rng::RngRoot;
use lf_military::command::{CommandRules, Desk, Report};
use lf_military::org::Headquarters;
use serde::{Deserialize, Serialize};

/// Раздел состояния. У подразделения без штаба стол пуст.
#[derive(Serialize, Deserialize)]
struct State {
    desks: Table<FormationId, Desk>,
}

pub(super) struct Command {
    rules: CommandRules,
    state: State,
}

impl Command {
    pub fn new(rules: &CommandRules, formations: usize) -> Self {
        let desks = (0..formations).map(|_| Desk::default()).collect();
        Self {
            rules: rules.clone(),
            state: State { desks },
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        postcard::to_allocvec(&self.state).expect("состояние всегда можно записать")
    }

    /// `shape` — сколько в мире подразделений, видов людей и классов техники.
    pub fn restore(rules: &CommandRules, bytes: &[u8], shape: [usize; 3]) -> Result<Self, String> {
        let state: State = postcard::from_bytes(bytes).map_err(|e| e.to_string())?;
        let [formations, classes, equipment] = shape;
        let desks = state.desks.rows();
        let fits = |desk: &Desk| desk.fits(formations, classes, equipment);
        if desks.len() != formations || !desks.iter().all(fits) {
            return Err("сводки штабов не совпадают со сценарием".to_owned());
        }
        Ok(Self {
            rules: rules.clone(),
            state,
        })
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

    fn headquarters(&self, id: FormationId) -> Option<&Headquarters> {
        self.types[self.formation(id).kind].headquarters.as_ref()
    }

    pub(crate) fn encode_command(&self) -> Option<Vec<u8>> {
        self.command.as_ref().map(Command::encode)
    }

    /// P05: каждый докладывает о вчерашнем дне тому, кто им командует, затем штабы разбирают то,
    /// что до них дошло. Штаб докладывает то, что знал сам на вчерашний вечер.
    pub(crate) fn report(&mut self, date: SimDate, rng: &RngRoot) {
        let Some(mut command) = self.command.take() else {
            return;
        };
        let yesterday = date.add_days(-1);
        let desks = &mut command.state.desks;
        let report = |id: FormationId| {
            let chief = self.structure.chief(id)?;
            let staff = &self.norms.establishments[self.formation(id).establishment];
            let strength = &self.strengths[id.index()];
            let own = Report::of(id, yesterday, staff, strength, self.state(id));
            Some((chief, desks[id].summary(own)))
        };
        let reports: Vec<(FormationId, Report)> = self.ids().filter_map(report).collect();
        for (chief, report) in reports {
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
            desks[id].read(date, *capacity, juniors, &command.rules, noise);
        }
        self.command = Some(command);
    }
}
