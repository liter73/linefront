//! Чтение сценария из содержимого файлов. Обращения к диску здесь нет.
//!
//! `scenario.toml` описывает мир и происхождение остальных файлов. Книги лежат в таблицах
//! `goods_accounts.csv`, `goods_opening.csv`, `goods_flows.csv` и так же для money и people.
//! Файлы карты перечислены в `lf_world`, файлы войск — в `parse_forces.rs`.

use super::parse_forces::{self, ForcesEntry};
use super::{AssetInfo, BookSetup, Scenario, ScenarioError};
use crate::flow::{FlowDef, Per};
use lf_core::book::{Account, AccountKind, Asset, PostingKind};
use lf_core::date::SimDate;
use lf_core::id::{PeopleAccountId, Table};
use lf_core::num::Amount;
use lf_world::table::{Files, Loader, MAIN, TableEntry, TableError, file_error, keys, text};
use lf_world::{StateEntry, TheatreEntry, World};
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MainFile {
    key: String,
    name: String,
    start: String,
    #[serde(default)]
    good: Vec<AssetEntry>,
    #[serde(default)]
    currency: Vec<AssetEntry>,
    #[serde(default)]
    person_class: Vec<AssetEntry>,
    /// Размер карты. Без него в мире нет географии.
    theatre: Option<TheatreEntry>,
    #[serde(default)]
    state: Vec<StateEntry>,
    forces: Option<ForcesEntry>,
    #[serde(default)]
    table: Vec<TableEntry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AssetEntry {
    key: String,
    name: String,
    unit: String,
}

fn assets<A: Asset>(entries: Vec<AssetEntry>) -> Table<A, AssetInfo> {
    entries
        .into_iter()
        .map(|entry| AssetInfo {
            key: entry.key,
            name: entry.name,
            unit: entry.unit,
        })
        .collect()
}

/// Заполняет книги из таблиц.
struct Books<'a, 'f>(&'a mut Loader<'f>);

impl Books<'_, '_> {
    fn accounts<A: Asset>(
        &mut self,
        book: &str,
        setup: &mut BookSetup<A>,
    ) -> Result<(), TableError> {
        let columns = ["key", "name", "kind"];
        let Some(sheet) = self.0.sheet(&format!("{book}_accounts.csv"), &columns)? else {
            return Ok(());
        };
        let mut seen = BTreeMap::new();
        for row in sheet.rows() {
            let key = row.required("key")?;
            if let Some(first) = seen.insert(key.to_owned(), row.line) {
                return Err(row.error(format!("счёт «{key}» уже описан в строке {first}")));
            }
            setup.accounts.push(Account {
                key: key.to_owned(),
                name: row.required("name")?.to_owned(),
                kind: match row.required("kind")? {
                    "internal" => AccountKind::Internal,
                    "boundary" => AccountKind::Boundary,
                    other => {
                        return Err(row.error(format!(
                            "вид счёта «{other}» неизвестен, допустимы internal и boundary"
                        )));
                    }
                },
            });
        }
        Ok(())
    }

    fn opening<A: Asset>(
        &mut self,
        book: &str,
        setup: &mut BookSetup<A>,
    ) -> Result<(), TableError> {
        let columns = ["account", "asset", "amount"];
        let Some(sheet) = self.0.sheet(&format!("{book}_opening.csv"), &columns)? else {
            return Ok(());
        };
        let accounts = keys(&setup.accounts, |a| &a.key);
        let assets = keys(&setup.assets, |a| &a.key);
        let mut seen = BTreeMap::new();
        for row in sheet.rows() {
            let account = row.lookup("счёт", row.required("account")?, &accounts)?;
            let asset = row.lookup("актив", row.required("asset")?, &assets)?;
            if let Some(first) = seen.insert((account, asset), row.line) {
                return Err(row.error(format!("этот остаток уже задан в строке {first}")));
            }
            let amount: A::Amount = row.amount("amount")?;
            if amount < A::Amount::ZERO && setup.accounts[account].kind == AccountKind::Internal {
                return Err(row.error("остаток внутреннего счёта не может быть отрицательным"));
            }
            setup.opening.push((account, asset, amount));
        }
        Ok(())
    }

    fn flows<A: Asset>(
        &mut self,
        book: &str,
        setup: &mut BookSetup<A>,
        people: &BTreeMap<String, PeopleAccountId>,
    ) -> Result<(), TableError> {
        let columns = [
            "key", "name", "from", "to", "asset", "amount", "per", "people", "starts", "stops",
            "priority", "jitter",
        ];
        let Some(sheet) = self.0.sheet(&format!("{book}_flows.csv"), &columns)? else {
            return Ok(());
        };
        let accounts = keys(&setup.accounts, |a| &a.key);
        let assets = keys(&setup.assets, |a| &a.key);
        let mut seen = BTreeMap::new();
        for row in sheet.rows() {
            let key = row.required("key")?;
            if let Some(first) = seen.insert(key.to_owned(), row.line) {
                return Err(row.error(format!("поток «{key}» уже описан в строке {first}")));
            }
            let from = row.lookup("счёт", row.required("from")?, &accounts)?;
            let to = row
                .optional("to")
                .map(|key| row.lookup("счёт", key, &accounts))
                .transpose()?;
            let kind_of = |id| setup.accounts[id].kind;
            let kind = match (kind_of(from), to.map(kind_of)) {
                (AccountKind::Boundary, _) => PostingKind::Import,
                (_, Some(AccountKind::Boundary)) => PostingKind::Export,
                (_, Some(AccountKind::Internal)) => PostingKind::Transfer,
                (_, None) => PostingKind::Consume,
            };
            let crowd = row
                .optional("people")
                .map(|key| row.lookup("счёт людей", key, people))
                .transpose()?;
            let per = match (row.required("per")?, crowd) {
                ("day", None) => Per::Day,
                ("week", None) => Per::Week,
                ("month", None) => Per::Month,
                ("thousand", Some(account)) => Per::ThousandPeople(account),
                ("thousand", None) => {
                    return Err(row.error("для нормы на тысячу человек заполните столбец «people»"));
                }
                ("day" | "week" | "month", Some(_)) => {
                    return Err(row.error("столбец «people» нужен только для per = thousand"));
                }
                (other, _) => {
                    return Err(row.error(format!(
                        "срок нормы «{other}» неизвестен, допустимы day, week, month, thousand"
                    )));
                }
            };
            let priority = row.optional("priority").unwrap_or("5");
            let jitter = row.optional("jitter").unwrap_or("0");
            setup.flows.push(FlowDef {
                key: key.to_owned(),
                name: row.required("name")?.to_owned(),
                kind,
                from,
                to,
                asset: row.lookup("актив", row.required("asset")?, &assets)?,
                amount: row.amount("amount")?,
                per,
                starts: row.date("starts")?,
                stops: row.date("stops")?,
                priority: priority.parse().map_err(|_| {
                    row.error(format!("приоритет «{priority}» не целое число от 0 до 255"))
                })?,
                jitter: jitter
                    .parse()
                    .ok()
                    .filter(|value| *value <= 1000)
                    .ok_or_else(|| {
                        row.error(format!(
                            "отклонение «{jitter}» не целое число от 0 до 1000 (тысячные доли)"
                        ))
                    })?,
            });
        }
        Ok(())
    }
}

impl Scenario {
    /// Собирает сценарий из содержимого файлов.
    pub fn from_files(files: &Files) -> Result<Self, ScenarioError> {
        let main: MainFile = toml::from_str(text(files, MAIN)?)
            .map_err(|e| file_error(MAIN, e.to_string().trim().to_owned()))?;
        let start =
            SimDate::parse(&main.start).map_err(|e| file_error(MAIN, format!("start: {e}")))?;
        let mut loader = Loader::new(files, main.table)?;
        let mut goods = BookSetup {
            assets: assets(main.good),
            ..BookSetup::default()
        };
        let mut money = BookSetup {
            assets: assets(main.currency),
            ..BookSetup::default()
        };
        let mut people = BookSetup {
            assets: assets(main.person_class),
            ..BookSetup::default()
        };
        let mut books = Books(&mut loader);
        books.accounts("goods", &mut goods)?;
        books.accounts("money", &mut money)?;
        books.accounts("people", &mut people)?;
        books.opening("goods", &mut goods)?;
        books.opening("money", &mut money)?;
        books.opening("people", &mut people)?;
        let world = match main.theatre {
            Some(theatre) => Some(World::read(&theatre, main.state, &mut loader)?),
            None if main.state.is_empty() => None,
            None => {
                let message = "страны описаны, а раздела [theatre] с размером карты нет";
                return Err(file_error(MAIN, message).into());
            }
        };
        let forces = main.forces.map(|entry| {
            parse_forces::read(
                entry,
                world.as_ref(),
                start,
                &mut goods,
                &mut people,
                &mut loader,
            )
        });
        let (forces, command) = forces.transpose()?.unzip();
        // Потоки читаются последними: они могут вести на счета войск.
        let mut books = Books(&mut loader);
        let crowds = keys(&people.accounts, |a| &a.key);
        books.flows("goods", &mut goods, &crowds)?;
        books.flows("money", &mut money, &crowds)?;
        books.flows("people", &mut people, &crowds)?;
        let scenario = Self {
            key: main.key,
            name: main.name,
            start,
            provenance: loader.finish()?,
            goods,
            money,
            people,
            world,
            forces,
            command: command.flatten(),
        };
        scenario.validate()?;
        Ok(scenario)
    }
}
