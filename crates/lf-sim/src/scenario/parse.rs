//! Чтение сценария из текстов файлов. Обращения к диску здесь нет.
//!
//! `scenario.toml` описывает мир и происхождение таблиц, а таблицы лежат в CSV с именами
//! `goods_accounts.csv`, `goods_opening.csv`, `goods_flows.csv` и так же для money и people.

use super::{AssetInfo, BookSetup, Confidence, Provenance, Scenario, ScenarioError};
use crate::flow::{FlowDef, Per};
use lf_core::book::{Account, AccountKind, Asset, PostingKind};
use lf_core::date::SimDate;
use lf_core::id::{PeopleAccountId, Table};
use lf_core::num::{Amount, NumError};
use serde::Deserialize;
use std::collections::BTreeMap;

const MAIN: &str = "scenario.toml";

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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TableEntry {
    file: String,
    source: String,
    as_of: String,
    license: String,
    confidence: Confidence,
}

struct Sheet {
    file: String,
    columns: BTreeMap<String, usize>,
    rows: Vec<(u64, csv::StringRecord)>,
}

struct Row<'a> {
    sheet: &'a Sheet,
    line: u64,
    record: &'a csv::StringRecord,
}

fn file_error(file: &str, message: impl Into<String>) -> ScenarioError {
    ScenarioError::File {
        file: file.to_owned(),
        message: message.into(),
    }
}

impl Sheet {
    fn read(file: &str, text: &str, expected: &[&str]) -> Result<Self, ScenarioError> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut reader = csv::ReaderBuilder::new()
            .trim(csv::Trim::All)
            .from_reader(text.as_bytes());
        let header = reader
            .headers()
            .map_err(|e| file_error(file, e.to_string()))?
            .clone();
        if header.len() == 1 && header[0].contains(';') {
            return Err(file_error(
                file,
                "столбцы разделены точкой с запятой, а нужна запятая. В Excel выберите \
                 «CSV UTF-8 (разделители — запятые)» или замените «;» на «,»",
            ));
        }
        let mut columns = BTreeMap::new();
        for (index, name) in header.iter().enumerate() {
            if !expected.contains(&name) {
                let known = expected.join(", ");
                return Err(file_error(
                    file,
                    format!("неизвестный столбец «{name}», допустимы: {known}"),
                ));
            }
            if columns.insert(name.to_owned(), index).is_some() {
                return Err(file_error(file, format!("столбец «{name}» указан дважды")));
            }
        }
        if let Some(missing) = expected.iter().find(|name| !columns.contains_key(**name)) {
            return Err(file_error(file, format!("нет столбца «{missing}»")));
        }
        let mut rows = Vec::new();
        for record in reader.records() {
            let record = record.map_err(|error| {
                let line = error.position().map_or(0, csv::Position::line);
                let message = match error.kind() {
                    csv::ErrorKind::UnequalLengths {
                        expected_len, len, ..
                    } => format!("в строке {len} значений, а столбцов {expected_len}"),
                    _ => error.to_string(),
                };
                ScenarioError::Row {
                    file: file.to_owned(),
                    line,
                    message,
                }
            })?;
            let line = record.position().map_or(0, csv::Position::line);
            rows.push((line, record));
        }
        Ok(Self {
            file: file.to_owned(),
            columns,
            rows,
        })
    }

    fn rows(&self) -> impl Iterator<Item = Row<'_>> {
        self.rows.iter().map(|(line, record)| Row {
            sheet: self,
            line: *line,
            record,
        })
    }
}

impl Row<'_> {
    fn error(&self, message: impl Into<String>) -> ScenarioError {
        ScenarioError::Row {
            file: self.sheet.file.clone(),
            line: self.line,
            message: message.into(),
        }
    }

    /// Пустая ячейка означает «не задано».
    fn optional(&self, column: &str) -> Option<&str> {
        let text = &self.record[self.sheet.columns[column]];
        (!text.is_empty()).then_some(text)
    }

    fn required(&self, column: &str) -> Result<&str, ScenarioError> {
        self.optional(column)
            .ok_or_else(|| self.error(format!("столбец «{column}» не заполнен")))
    }

    fn amount<T: Amount>(&self, column: &str) -> Result<T, ScenarioError> {
        T::parse(self.required(column)?).map_err(|e| self.number(column, &e))
    }

    fn number(&self, column: &str, error: &NumError) -> ScenarioError {
        self.error(format!("столбец «{column}»: {error}"))
    }

    fn date(&self, column: &str) -> Result<Option<SimDate>, ScenarioError> {
        self.optional(column)
            .map(|text| SimDate::parse(text).map_err(|e| self.error(e.to_string())))
            .transpose()
    }

    fn lookup<I: Copy>(
        &self,
        what: &str,
        key: &str,
        known: &BTreeMap<String, I>,
    ) -> Result<I, ScenarioError> {
        known.get(key).copied().ok_or_else(|| {
            let hint = closest(key, known.keys().map(String::as_str))
                .map_or_else(String::new, |near| format!(", возможно, «{near}»"));
            self.error(format!("неизвестный {what} «{key}»{hint}"))
        })
    }
}

/// Самый похожий ключ, если он отличается не больше чем на треть.
pub fn closest<'a>(key: &str, known: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let limit = key.chars().count().div_ceil(3);
    known
        .map(|candidate| (distance(key, candidate), candidate))
        .min()
        .filter(|(distance, _)| *distance <= limit)
        .map(|(_, candidate)| candidate)
}

/// Расстояние Левенштейна.
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.chars().enumerate() {
        let mut corner = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let cost = corner + usize::from(x != *y);
            corner = row[j + 1];
            row[j + 1] = cost.min(corner + 1).min(row[j] + 1);
        }
    }
    row[b.len()]
}

fn keys<I: lf_core::id::Id, T>(table: &Table<I, T>, key: fn(&T) -> &String) -> BTreeMap<String, I> {
    table
        .iter()
        .map(|(id, row)| (key(row).clone(), id))
        .collect()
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

struct Loader<'a> {
    files: &'a BTreeMap<String, String>,
    provenance: Vec<Provenance>,
    declared: BTreeMap<String, TableEntry>,
}

impl Loader<'_> {
    /// Читает таблицу. Отсутствующий файл означает пустую таблицу.
    fn sheet(&mut self, file: &str, columns: &[&str]) -> Result<Option<Sheet>, ScenarioError> {
        let Some(text) = self.files.get(file) else {
            return Ok(None);
        };
        let Some(entry) = self.declared.remove(file) else {
            return Err(file_error(
                file,
                format!("не указано происхождение данных, добавьте [[table]] в {MAIN}"),
            ));
        };
        for (field, value) in [
            ("source", &entry.source),
            ("as_of", &entry.as_of),
            ("license", &entry.license),
        ] {
            if value.trim().is_empty() {
                return Err(file_error(MAIN, format!("{file}: поле «{field}» пусто")));
            }
        }
        let sheet = Sheet::read(file, text, columns)?;
        self.provenance.push(Provenance {
            table: entry.file,
            source: entry.source,
            as_of: entry.as_of,
            license: entry.license,
            confidence: entry.confidence,
            rows: u32::try_from(sheet.rows.len())
                .map_err(|_| file_error(file, "слишком много строк"))?,
        });
        Ok(Some(sheet))
    }

    fn accounts<A: Asset>(
        &mut self,
        book: &str,
        setup: &mut BookSetup<A>,
    ) -> Result<(), ScenarioError> {
        let columns = ["key", "name", "kind"];
        let Some(sheet) = self.sheet(&format!("{book}_accounts.csv"), &columns)? else {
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
    ) -> Result<(), ScenarioError> {
        let columns = ["account", "asset", "amount"];
        let Some(sheet) = self.sheet(&format!("{book}_opening.csv"), &columns)? else {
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
    ) -> Result<(), ScenarioError> {
        let columns = [
            "key", "name", "from", "to", "asset", "amount", "per", "people", "starts", "stops",
            "priority", "jitter",
        ];
        let Some(sheet) = self.sheet(&format!("{book}_flows.csv"), &columns)? else {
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
    /// Собирает сценарий из текстов файлов: имя файла → содержимое.
    pub fn from_files(files: &BTreeMap<String, String>) -> Result<Self, ScenarioError> {
        let text = files
            .get(MAIN)
            .ok_or_else(|| file_error(MAIN, "файл не найден"))?;
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let main: MainFile =
            toml::from_str(text).map_err(|e| file_error(MAIN, e.to_string().trim().to_owned()))?;
        let start =
            SimDate::parse(&main.start).map_err(|e| file_error(MAIN, format!("start: {e}")))?;

        let mut declared = BTreeMap::new();
        for entry in main.table {
            let file = entry.file.clone();
            if declared.insert(file.clone(), entry).is_some() {
                return Err(file_error(MAIN, format!("таблица «{file}» описана дважды")));
            }
        }
        let mut loader = Loader {
            files,
            provenance: Vec::new(),
            declared,
        };
        let mut scenario = Self {
            key: main.key,
            name: main.name,
            start,
            provenance: Vec::new(),
            goods: BookSetup {
                assets: assets(main.good),
                ..BookSetup::default()
            },
            money: BookSetup {
                assets: assets(main.currency),
                ..BookSetup::default()
            },
            people: BookSetup {
                assets: assets(main.person_class),
                ..BookSetup::default()
            },
        };
        loader.accounts("goods", &mut scenario.goods)?;
        loader.accounts("money", &mut scenario.money)?;
        loader.accounts("people", &mut scenario.people)?;
        loader.opening("goods", &mut scenario.goods)?;
        loader.opening("money", &mut scenario.money)?;
        loader.opening("people", &mut scenario.people)?;
        let people = keys(&scenario.people.accounts, |a| &a.key);
        loader.flows("goods", &mut scenario.goods, &people)?;
        loader.flows("money", &mut scenario.money, &people)?;
        loader.flows("people", &mut scenario.people, &people)?;

        if let Some(file) = loader.declared.keys().next() {
            let message = if files.contains_key(file) {
                "такая таблица не используется, проверьте имя файла"
            } else {
                "таблица описана, но файла нет"
            };
            return Err(file_error(file, message));
        }
        let used = |name: &String| loader.provenance.iter().any(|p| p.table == *name);
        if let Some(extra) = files
            .keys()
            .find(|name| name.ends_with(".csv") && !used(name))
        {
            return Err(file_error(extra, "лишний файл, проверьте его имя"));
        }
        scenario.provenance = loader.provenance;
        scenario.validate()?;
        Ok(scenario)
    }
}
