//! Дневной шаг: порядок фаз, действия игрока, хеш и разделы состояния.

use crate::forces::{Forces, ForcesError, Today};
use crate::scenario::{Scenario, ScenarioError};
use crate::space::{Space, SpaceError};
use crate::system::{DayCtx, System};
use lf_core::book::{Account, BookError, BookKind};
use lf_core::date::SimDate;
use lf_core::history::{DayRecord, Hash, Section, SeriesKey};
use lf_core::id::{CurrencyId, FlowId, GoodId, Id, InputId, PersonClassId};
use lf_core::journal::{CauseRef, Episode, FlowRef, Journal};
use lf_core::num::{Amount, NumError};
use lf_core::phase::Phase;
use lf_core::picture::Frame;
use lf_core::rng::RngRoot;
use serde::{Deserialize, Serialize};

/// Почему день не посчитан.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum DayError {
    #[error(transparent)]
    Book(#[from] BookError),
    #[error("линия фронта: {0}")]
    Space(#[from] SpaceError),
    #[error("войска: {0}")]
    Forces(#[from] ForcesError),
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum SimError {
    #[error("сценарий: {0}")]
    Scenario(#[from] ScenarioError),
    #[error("{date}: день остановлен, {source}")]
    Day { date: SimDate, source: DayError },
    #[error("симуляция остановлена ошибкой и не может продолжаться")]
    Stopped,
    #[error("раздел «{name}»: {message}")]
    Section { name: String, message: String },
    #[error("действие отклонено: {0}")]
    Input(String),
}

/// Действие игрока.
///
/// Временная форма этапа 1: прямое изменение потока. С появлением институтов действие станет
/// предложением, которое проходит согласование.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum InputAction {
    ChangeFlow {
        flow: FlowRef,
        /// Новая норма в долях единицы, 0 останавливает поток.
        amount: i64,
        effective: SimDate,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayerInput {
    pub id: InputId,
    /// Дата мира, при которой действие введено.
    pub queued: SimDate,
    pub action: InputAction,
}

#[derive(Serialize, Deserialize)]
struct CoreState {
    date: SimDate,
    seed: u64,
    journal: Journal,
}

/// Разделы состояния, которые отдаёт `sections`. `FIELD` и `SITES` есть только у мира с картой,
/// `FORCES` только у мира с войсками, `COMMAND` — если сценарий описывает их штабы.
pub const SECTIONS: [&str; 9] = [
    CORE, INPUTS, GOODS, MONEY, PEOPLE, FIELD, SITES, FORCES, COMMAND,
];

const CORE: &str = "core";
const INPUTS: &str = "inputs";
const GOODS: &str = "goods";
const MONEY: &str = "money";
const PEOPLE: &str = "people";
const FIELD: &str = "field";
const SITES: &str = "sites";
const FORCES: &str = "forces";
const COMMAND: &str = "command";
const SECTION_VERSION: u32 = 1;

pub struct Simulation {
    core: CoreState,
    /// Журнал действий игрока: вход симуляции, а не её состояние, поэтому в хеш дня не входит.
    inputs: Vec<PlayerInput>,
    goods: System<GoodId>,
    money: System<CurrencyId>,
    people: System<PersonClassId>,
    space: Option<Space>,
    forces: Option<Forces>,
    stopped: bool,
}

impl Simulation {
    pub fn new(scenario: &Scenario, seed: u64) -> Result<Self, SimError> {
        scenario.validate()?;
        let start = scenario.start;
        let opening = |e: BookError| SimError::Scenario(e.into());
        let space = scenario
            .world
            .as_ref()
            .map(|world| Space::new(world, start).map_err(ScenarioError::World))
            .transpose()?;
        let goods = System::new(&scenario.goods, start).map_err(opening)?;
        let people = System::new(&scenario.people, start).map_err(opening)?;
        let forces = scenario.forces.as_ref().map(|setup| {
            let command = scenario.command.as_ref();
            Forces::new(setup, command, start, &goods.book, &people.book)
        });
        Ok(Self {
            core: CoreState {
                date: start,
                seed,
                journal: Journal::default(),
            },
            inputs: Vec::new(),
            goods,
            money: System::new(&scenario.money, start).map_err(opening)?,
            people,
            space,
            forces,
            stopped: false,
        })
    }

    pub fn restore(scenario: &Scenario, sections: &[Section]) -> Result<Self, SimError> {
        let bytes = |name: &str| {
            let section = sections.iter().find(|section| section.name == name);
            match section {
                Some(section) if section.version == SECTION_VERSION => Ok(&section.bytes[..]),
                Some(section) => Err(SimError::Section {
                    name: name.to_owned(),
                    message: format!("неизвестная версия {}", section.version),
                }),
                None => Err(SimError::Section {
                    name: name.to_owned(),
                    message: "раздела нет в файле".to_owned(),
                }),
            }
        };
        let named = |name: &'static str| {
            move |message: String| SimError::Section {
                name: name.to_owned(),
                message,
            }
        };
        scenario.validate()?;
        let space = match &scenario.world {
            Some(world) => {
                let restored = Space::restore(world, bytes(FIELD)?, bytes(SITES)?);
                Some(restored.map_err(named(FIELD))?)
            }
            None => None,
        };
        let core: CoreState =
            postcard::from_bytes(bytes(CORE)?).map_err(|e| named(CORE)(e.to_string()))?;
        // Распоряжения могли создать подразделения, а значит, и счета, которых в сценарии нет.
        let new = match &scenario.forces {
            Some(setup) => Forces::new_accounts(setup, bytes(FORCES)?).map_err(named(FORCES))?,
            None => Vec::new(),
        };
        let goods = System::restore(&scenario.goods, &new, bytes(GOODS)?);
        let goods = goods.map_err(named(GOODS))?;
        let people = System::restore(&scenario.people, &new, bytes(PEOPLE)?);
        let people = people.map_err(named(PEOPLE))?;
        let money = System::restore(&scenario.money, &[], bytes(MONEY)?);
        let money = money.map_err(named(MONEY))?;
        let forces = match &scenario.forces {
            Some(setup) => {
                let command = match &scenario.command {
                    Some(command) => Some((command, bytes(COMMAND)?)),
                    None => None,
                };
                let (state, date) = (bytes(FORCES)?, core.date);
                let (goods, people) = (&goods.book, &people.book);
                let kinds = scenario.goods.assets.len();
                let restored = Forces::restore(setup, command, state, date, goods, people, kinds);
                Some(restored.map_err(named(FORCES))?)
            }
            None => None,
        };
        Ok(Self {
            core,
            inputs: postcard::from_bytes(bytes(INPUTS)?)
                .map_err(|e| named(INPUTS)(e.to_string()))?,
            goods,
            money,
            people,
            space,
            forces,
            stopped: false,
        })
    }

    pub fn date(&self) -> SimDate {
        self.core.date
    }

    pub fn seed(&self) -> u64 {
        self.core.seed
    }

    pub fn inputs(&self) -> &[PlayerInput] {
        &self.inputs
    }

    /// Карта и линия фронта. У мира без географии их нет.
    pub fn space(&self) -> Option<&Space> {
        self.space.as_ref()
    }

    /// Войска. Если сценарий их не описывает, их нет.
    pub fn forces(&self) -> Option<&Forces> {
        self.forces.as_ref()
    }

    pub fn open_episodes(&self) -> impl Iterator<Item = &Episode> {
        self.core.journal.open_episodes()
    }

    /// Счета книги по порядку номеров, вместе с теми, что открыты уже после начала мира.
    pub fn accounts(&self, book: BookKind) -> &[Account] {
        match book {
            BookKind::Goods => self.goods.book.accounts().rows(),
            BookKind::Money => self.money.book.accounts().rows(),
            BookKind::People => self.people.book.accounts().rows(),
        }
    }

    /// Остаток в наименьших долях.
    pub fn balance(&self, book: BookKind, account: u32, asset: u32) -> i64 {
        fn read<A: lf_core::book::Asset>(system: &System<A>, account: u32, asset: u32) -> i64 {
            let account = A::Account::from_index(account as usize);
            system
                .book
                .balance(account, A::from_index(asset as usize))
                .raw()
        }
        match book {
            BookKind::Goods => read(&self.goods, account, asset),
            BookKind::Money => read(&self.money, account, asset),
            BookKind::People => read(&self.people, account, asset),
        }
    }

    /// Порядок значений в `DayRecord::row`. Ряды подразделений, созданных распоряжениями, стоят в
    /// конце, поэтому новые ряды не сдвигают старых.
    pub fn series(&self) -> Vec<SeriesKey> {
        let mut keys = self.goods.series();
        keys.extend(self.money.series());
        keys.extend(self.people.series());
        keys.extend(self.space.iter().flat_map(Space::series));
        keys.extend(self.forces.iter().flat_map(|forces| forces.series(0)));
        keys
    }

    pub fn row(&self) -> Vec<i64> {
        let mut row = Vec::new();
        self.goods.write_row(&mut row);
        self.money.write_row(&mut row);
        self.people.write_row(&mut row);
        if let Some(space) = &self.space {
            space.write_row(&mut row);
        }
        if let Some(forces) = &self.forces {
            let (goods, people) = (&self.goods.book, &self.people.book);
            forces.write_row(self.core.date, goods, people, &mut row);
        }
        row
    }

    pub fn sections(&self) -> Vec<Section> {
        let error = "состояние всегда можно записать";
        let space = self.space.iter();
        let space = space.flat_map(|s| [(FIELD, s.field_bytes()), (SITES, s.site_bytes())]);
        let forces = self.forces.iter().flat_map(|forces| {
            let command = forces.encode_command().map(|bytes| (COMMAND, bytes));
            [(FORCES, forces.encode())].into_iter().chain(command)
        });
        [
            (CORE, postcard::to_allocvec(&self.core).expect(error)),
            (INPUTS, postcard::to_allocvec(&self.inputs).expect(error)),
            (GOODS, self.goods.encode()),
            (MONEY, self.money.encode()),
            (PEOPLE, self.people.encode()),
        ]
        .into_iter()
        .chain(space)
        .chain(forces)
        .map(|(name, bytes)| Section {
            name: name.to_owned(),
            version: SECTION_VERSION,
            bytes,
        })
        .collect()
    }

    pub fn hashes(&self) -> Vec<(String, Hash)> {
        self.sections()
            .into_iter()
            .filter(|section| section.name != INPUTS)
            .map(|section| (section.name, *blake3::hash(&section.bytes).as_bytes()))
            .collect()
    }

    /// Ставит действие в очередь. Дата вступления обязана быть позже текущей, а поток в этот день
    /// обязан идти по расписанию сценария: иначе действие ничего бы не изменило.
    pub fn queue_input(&mut self, action: InputAction) -> Result<InputId, SimError> {
        let InputAction::ChangeFlow {
            flow,
            amount,
            effective,
        } = action;
        let reject = |text: String| Err(SimError::Input(text));
        if effective <= self.core.date {
            return reject(format!(
                "дата {effective} уже наступила, сейчас {}",
                self.core.date
            ));
        }
        if amount < 0 {
            return reject("норма не может быть отрицательной".to_owned());
        }
        let schedule = match flow.book {
            BookKind::Goods => self.goods.schedule(flow.flow),
            BookKind::Money => self.money.schedule(flow.flow),
            BookKind::People => self.people.schedule(flow.flow),
        };
        let Some((starts, stops)) = schedule else {
            return reject("такого потока нет".to_owned());
        };
        if let Some(day) = starts.filter(|day| *day > effective) {
            return reject(format!(
                "по сценарию поток начинается {day}, на {effective} менять нечего"
            ));
        }
        if let Some(day) = stops.filter(|day| *day <= effective) {
            return reject(format!(
                "по сценарию поток идёт по {}, на {effective} менять нечего",
                day.add_days(-1)
            ));
        }
        let id = InputId::from_index(self.inputs.len());
        self.inputs.push(PlayerInput {
            id,
            queued: self.core.date,
            action,
        });
        Ok(id)
    }

    /// Считает следующий день. После ошибки состояние считается испорченным и дальше не идёт.
    pub fn step(&mut self) -> Result<DayRecord, SimError> {
        if self.stopped {
            return Err(SimError::Stopped);
        }
        let date = self.core.date.next();
        let before = self.forces.as_ref().map_or(0, Forces::count);
        let frame = self.run_phases(date).map_err(|source| {
            self.stopped = true;
            SimError::Day { date, source }
        })?;
        self.core.date = date;
        let forces = self.forces.iter();
        let added = forces.flat_map(|forces| forces.series(before)).collect();
        let (events, closed) = self.core.journal.drain();
        let (hashes, row) = rayon::join(|| self.hashes(), || self.row());
        Ok(DayRecord {
            date,
            hashes,
            events,
            closed,
            row,
            added,
            frame,
        })
    }

    /// Возвращает, как за день изменилась картина поля контроля.
    fn run_phases(&mut self, date: SimDate) -> Result<Option<Frame>, DayError> {
        let rng = RngRoot::new(self.core.seed);
        if let Some(forces) = &self.forces {
            self.goods.ceilings = forces.ceilings(&self.goods);
        }
        self.open(date, &rng)?;
        self.settle(Phase::Open, date, &rng)?;
        if let Some(forces) = &mut self.forces {
            forces.open_day(date);
            forces.report(date, &rng, &mut self.core.journal);
            let mut today = Today {
                date,
                goods: &mut self.goods.book,
                people: &mut self.people.book,
                journal: &mut self.core.journal,
            };
            forces.decide(&mut today);
            forces.carry_out(&mut today)?;
            forces.discharge(&mut self.people.book)?;
            let journal = &mut self.core.journal;
            forces.plan(date, &self.goods.book, &self.people.book, journal);
        }
        self.settle(Phase::Logistics, date, &rng)?;
        if let Some(forces) = &mut self.forces {
            forces.hand_out(&mut self.goods.book)?;
        }
        self.settle(Phase::Consumption, date, &rng)?;
        if let Some(forces) = &mut self.forces {
            forces.consume(date, &mut self.goods, &mut self.core.journal)?;
            forces.live(&self.people);
            forces.wear(&mut self.goods.book)?;
            forces.close_day(&self.goods.book, &self.people.book)?;
        }
        let frame = match &mut self.space {
            Some(space) => Some(space.advance(date, &mut self.core.journal)?),
            None => None,
        };

        self.goods.close_day(date, &mut self.core.journal);
        self.money.close_day(date, &mut self.core.journal);
        self.people.close_day(date, &mut self.core.journal);
        self.goods.book.verify()?;
        self.money.book.verify()?;
        self.people.book.verify()?;
        Ok(frame)
    }

    /// Начало дня: расписание сценария и решения игрока с наступившей датой.
    fn open(&mut self, date: SimDate, rng: &RngRoot) -> Result<(), BookError> {
        let headcount = self.headcount()?;
        let mut ctx = DayCtx {
            date,
            rng,
            journal: &mut self.core.journal,
            headcount: &headcount,
        };
        self.goods.open_day(&mut ctx);
        self.money.open_day(&mut ctx);
        self.people.open_day(&mut ctx);
        for input in &self.inputs {
            let InputAction::ChangeFlow {
                flow: FlowRef { book, flow },
                amount,
                effective,
            } = input.action;
            if effective == date {
                let source = CauseRef::Input(input.id);
                match book {
                    BookKind::Goods => self.goods.change_amount(flow, amount, source, &mut ctx),
                    BookKind::Money => self.money.change_amount(flow, amount, source, &mut ctx),
                    BookKind::People => self.people.change_amount(flow, amount, source, &mut ctx),
                }
            }
        }
        Ok(())
    }

    /// Исполняет потоки всех книг, которые идут в этой фазе.
    fn settle(&mut self, phase: Phase, date: SimDate, rng: &RngRoot) -> Result<(), BookError> {
        let headcount = self.headcount()?;
        let mut ctx = DayCtx {
            date,
            rng,
            journal: &mut self.core.journal,
            headcount: &headcount,
        };
        self.goods.settle(phase, &mut ctx)?;
        self.money.settle(phase, &mut ctx)?;
        self.people.settle(phase, &mut ctx)
    }

    fn headcount(&self) -> Result<Vec<i64>, BookError> {
        let book = &self.people.book;
        book.accounts()
            .iter()
            .map(|(id, account)| {
                let total: i128 = book
                    .holdings(id)
                    .iter()
                    .map(|(_, people)| i128::from(people.raw()))
                    .sum();
                i64::try_from(total).map_err(|_| BookError::Number {
                    book: BookKind::People,
                    account: account.key.clone(),
                    source: NumError::Overflow,
                })
            })
            .collect()
    }

    pub fn flow_ref(book: BookKind, index: usize) -> FlowRef {
        FlowRef {
            book,
            flow: FlowId::from_index(index),
        }
    }
}
