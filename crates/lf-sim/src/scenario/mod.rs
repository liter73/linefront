//! Сценарий: описание начального мира. После проверки ссылки внутри него всегда верны.

mod forces;
mod parse;
mod parse_forces;

pub use forces::{
    Activity, Army, CommandSetup, ForcesSetup, NewFormation, Opening, PlannedOrder, Transit,
};
pub use lf_world::table::{Confidence, Files, Provenance, closest};

use crate::flow::FlowDef;
use lf_core::book::{Account, AccountKind, Asset, Book, BookError, BookKind, PostingKind};
use lf_core::date::SimDate;
use lf_core::history::Section;
use lf_core::id::{CurrencyId, FlowId, GoodId, Id, PersonClassId, Table};
use lf_core::num::Amount;
use lf_world::World;
use lf_world::table::{TableError, file_error};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Описание актива: товара, валюты или группы людей.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetInfo {
    pub key: String,
    pub name: String,
    pub unit: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(bound = "")]
pub struct BookSetup<A: Asset> {
    pub assets: Table<A, AssetInfo>,
    pub accounts: Table<A::Account, Account>,
    pub opening: Vec<(A::Account, A, A::Amount)>,
    pub flows: Table<FlowId, FlowDef<A>>,
}

impl<A: Asset> Default for BookSetup<A> {
    fn default() -> Self {
        Self {
            assets: Table::default(),
            accounts: Table::default(),
            opening: Vec::new(),
            flows: Table::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Scenario {
    pub key: String,
    pub name: String,
    /// День, на конец которого заданы начальные остатки.
    pub start: SimDate,
    pub provenance: Vec<Provenance>,
    pub goods: BookSetup<GoodId>,
    pub money: BookSetup<CurrencyId>,
    pub people: BookSetup<PersonClassId>,
    /// Карта. У мира без географии её нет.
    pub world: Option<World>,
    pub forces: Option<ForcesSetup>,
    /// Как командуют штабы. Без этой части подразделения живут сами по себе.
    ///
    /// Новые части сценария стоят последними: так переход со старой версии раздела дописывает их
    /// в конец.
    pub command: Option<CommandSetup>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ScenarioError {
    #[error(transparent)]
    Table(#[from] TableError),
    #[error("карта: {0}")]
    World(String),
    #[error("войска: {0}")]
    Forces(String),
    #[error("{book}: {message}")]
    Rule { book: BookKind, message: String },
    #[error("начальные остатки: {0}")]
    Opening(#[from] BookError),
}

impl Scenario {
    /// Имя раздела, под которым сценарий хранится в файле сохранения.
    pub const SECTION: &'static str = "scenario";
    const VERSION: u32 = 4;
    /// Так записано отсутствие необязательной части.
    const ABSENT: u8 = 0;

    /// Переход раздела с версии 1: карты в ней не было.
    pub fn upgrade_from_1(bytes: &[u8]) -> Result<Vec<u8>, String> {
        Ok([bytes, &[Self::ABSENT]].concat())
    }

    /// Переход раздела с версии 2: в ней не было войск.
    pub fn upgrade_from_2(bytes: &[u8]) -> Result<Vec<u8>, String> {
        Ok([bytes, &[Self::ABSENT]].concat())
    }

    /// Переход раздела с версии 3: войска в ней жили без штабов.
    pub fn upgrade_from_3(bytes: &[u8]) -> Result<Vec<u8>, String> {
        Ok([bytes, &[Self::ABSENT]].concat())
    }

    pub fn to_section(&self) -> Section {
        Section {
            name: Self::SECTION.to_owned(),
            version: Self::VERSION,
            bytes: postcard::to_allocvec(self).expect("сценарий всегда можно записать"),
        }
    }

    pub fn from_section(section: &Section) -> Result<Self, ScenarioError> {
        let unreadable = |message: String| file_error(Self::SECTION, message);
        if section.version != Self::VERSION {
            return Err(unreadable(format!("неизвестная версия {}", section.version)).into());
        }
        let scenario: Self =
            postcard::from_bytes(&section.bytes).map_err(|e| unreadable(e.to_string()))?;
        scenario.validate()?;
        Ok(scenario)
    }

    pub fn validate(&self) -> Result<(), ScenarioError> {
        let people = self.people.accounts.len();
        self.goods.validate(people)?;
        self.money.validate(people)?;
        self.people.validate(people)?;
        self.goods.open_book()?.verify()?;
        self.money.open_book()?.verify()?;
        self.people.open_book()?.verify()?;
        self.world
            .iter()
            .try_for_each(World::validate)
            .map_err(ScenarioError::World)?;
        self.forces
            .iter()
            .try_for_each(|forces| forces.validate(self))
            .map_err(ScenarioError::Forces)?;
        self.command
            .iter()
            .try_for_each(|command| command.validate(self))
            .map_err(ScenarioError::Forces)
    }
}

impl<A: Asset> BookSetup<A> {
    pub fn open_book(&self) -> Result<Book<A>, BookError> {
        let mut book = Book::new(self.accounts.clone());
        for (account, asset, amount) in &self.opening {
            book.open_balance(*account, *asset, *amount)?;
        }
        Ok(book)
    }

    fn validate(&self, people_accounts: usize) -> Result<(), ScenarioError> {
        let rule = |message: String| {
            Err(ScenarioError::Rule {
                book: A::BOOK,
                message,
            })
        };
        let unique = |what: &str, keys: Vec<&String>| {
            let mut seen = BTreeSet::new();
            match keys.into_iter().find(|key| !seen.insert(*key)) {
                Some(key) => rule(format!("{what} «{key}» описан дважды")),
                None => Ok(()),
            }
        };
        unique("актив", self.assets.iter().map(|(_, a)| &a.key).collect())?;
        unique("счёт", self.accounts.iter().map(|(_, a)| &a.key).collect())?;
        unique("поток", self.flows.iter().map(|(_, f)| &f.key).collect())?;

        let mut opened = BTreeSet::new();
        for (account, asset, _) in &self.opening {
            if account.index() >= self.accounts.len() || asset.index() >= self.assets.len() {
                return rule(
                    "начальный остаток ссылается на неизвестный счёт или актив".to_owned(),
                );
            }
            if !opened.insert((*account, *asset)) {
                let key = &self.accounts[*account].key;
                return rule(format!(
                    "остаток счёта «{key}» задан дважды для одного актива"
                ));
            }
        }
        for (_, flow) in self.flows.iter() {
            let key = &flow.key;
            let known = |id: A::Account| id.index() < self.accounts.len();
            let people_known = match flow.per {
                crate::flow::Per::ThousandPeople(id) => id.index() < people_accounts,
                _ => true,
            };
            if !known(flow.from)
                || !flow.to.is_none_or(known)
                || flow.asset.index() >= self.assets.len()
                || !people_known
            {
                return rule(format!(
                    "поток «{key}» ссылается на неизвестный счёт или актив"
                ));
            }
            if flow.amount < A::Amount::ZERO {
                return rule(format!("поток «{key}»: норма не может быть отрицательной"));
            }
            if flow.jitter > 1000 {
                return rule(format!("поток «{key}»: отклонение больше 100 %"));
            }
            if let (Some(starts), Some(stops)) = (flow.starts, flow.stops)
                && stops <= starts
            {
                return rule(format!(
                    "поток «{key}» заканчивается раньше, чем начинается"
                ));
            }
            let from = self.accounts[flow.from].kind;
            let to = flow.to.map(|id| self.accounts[id].kind);
            let (inside, border) = (AccountKind::Internal, AccountKind::Boundary);
            let fits = match flow.kind {
                PostingKind::Import => from == border && to == Some(inside),
                PostingKind::Export => from == inside && to == Some(border),
                PostingKind::Transfer => {
                    from == inside && to == Some(inside) && flow.to != Some(flow.from)
                }
                PostingKind::Consume => {
                    from == inside && to.is_none() && A::BOOK == BookKind::Goods
                }
                // Поток возит один вид актива, превратить его в другой он не может.
                PostingKind::Transform => false,
            };
            if !fits {
                return rule(format!(
                    "поток «{key}»: {} невозможен между такими счетами",
                    flow.kind
                ));
            }
        }
        Ok(())
    }
}
