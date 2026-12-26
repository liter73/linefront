//! Чтение таблиц и фигур сценария из содержимого файлов. Обращения к диску здесь нет.

use lf_core::date::SimDate;
use lf_core::id::{Id, Table};
use lf_core::num::{Amount, NumError};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Главный файл сценария: описание мира и происхождение остальных файлов.
pub const MAIN: &str = "scenario.toml";

/// Содержимое файлов сценария по именам.
pub type Files = BTreeMap<String, Vec<u8>>;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TableError {
    #[error("{file}, строка {line}: {message}")]
    Row {
        file: String,
        line: u64,
        message: String,
    },
    #[error("{file}, фигура {number}: {message}")]
    Shape {
        file: String,
        number: usize,
        message: String,
    },
    #[error("{file}: {message}")]
    File { file: String, message: String },
}

pub fn file_error(file: &str, message: impl Into<String>) -> TableError {
    TableError::File {
        file: file.to_owned(),
        message: message.into(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Confidence {
    Confirmed,
    Estimated,
    Assumption,
}

/// Откуда взят файл сценария.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Provenance {
    pub table: String,
    pub source: String,
    pub as_of: String,
    pub license: String,
    pub confidence: Confidence,
    /// Строк в таблице или фигур в файле.
    pub rows: u32,
}

/// Запись `[[table]]` главного файла.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TableEntry {
    file: String,
    source: String,
    as_of: String,
    license: String,
    confidence: Confidence,
}

pub struct Sheet {
    file: String,
    columns: BTreeMap<String, usize>,
    rows: Vec<(u64, csv::StringRecord)>,
}

pub struct Row<'a> {
    sheet: &'a Sheet,
    pub line: u64,
    record: &'a csv::StringRecord,
}

impl Sheet {
    fn read(file: &str, text: &str, expected: &[&str]) -> Result<Self, TableError> {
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
                TableError::Row {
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

    pub fn rows(&self) -> impl Iterator<Item = Row<'_>> {
        self.rows.iter().map(|(line, record)| Row {
            sheet: self,
            line: *line,
            record,
        })
    }
}

impl Row<'_> {
    pub fn error(&self, message: impl Into<String>) -> TableError {
        TableError::Row {
            file: self.sheet.file.clone(),
            line: self.line,
            message: message.into(),
        }
    }

    /// Пустая ячейка означает «не задано».
    pub fn optional(&self, column: &str) -> Option<&str> {
        let text = &self.record[self.sheet.columns[column]];
        (!text.is_empty()).then_some(text)
    }

    pub fn required(&self, column: &str) -> Result<&str, TableError> {
        self.optional(column)
            .ok_or_else(|| self.error(format!("столбец «{column}» не заполнен")))
    }

    pub fn amount<T: Amount>(&self, column: &str) -> Result<T, TableError> {
        let number = |e: NumError| self.error(format!("столбец «{column}»: {e}"));
        T::parse(self.required(column)?).map_err(number)
    }

    /// Дробное число: скорость, радиус. Для товаров, денег и людей есть `amount`.
    pub fn decimal(&self, column: &str) -> Result<f64, TableError> {
        let text = self.required(column)?;
        text.parse::<f64>()
            .ok()
            .filter(|value| value.is_finite())
            .ok_or_else(|| self.error(format!("столбец «{column}»: «{text}» не число")))
    }

    pub fn whole(&self, column: &str) -> Result<Option<u32>, TableError> {
        let parse = |text: &str| {
            text.parse().map_err(|_| {
                self.error(format!("столбец «{column}»: «{text}» не целое число от 0"))
            })
        };
        self.optional(column).map(parse).transpose()
    }

    pub fn date(&self, column: &str) -> Result<Option<SimDate>, TableError> {
        self.optional(column)
            .map(|text| SimDate::parse(text).map_err(|e| self.error(e.to_string())))
            .transpose()
    }

    pub fn lookup<I: Copy>(
        &self,
        what: &str,
        key: &str,
        known: &BTreeMap<String, I>,
    ) -> Result<I, TableError> {
        lookup(what, key, known).map_err(|message| self.error(message))
    }
}

/// Ищет ключ и подсказывает похожий, если его нет.
pub fn lookup<I: Copy>(what: &str, key: &str, known: &BTreeMap<String, I>) -> Result<I, String> {
    known.get(key).copied().ok_or_else(|| {
        let hint = closest(key, known.keys().map(String::as_str))
            .map_or_else(String::new, |near| format!(", возможно, «{near}»"));
        format!("неизвестный {what} «{key}»{hint}")
    })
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

/// Номера строк таблицы по их ключам.
pub fn keys<I: Id, T>(table: &Table<I, T>, key: fn(&T) -> &String) -> BTreeMap<String, I> {
    table
        .iter()
        .map(|(id, row)| (key(row).clone(), id))
        .collect()
}

/// Выдаёт содержимое файлов и следит, чтобы у каждого было указано происхождение.
pub struct Loader<'a> {
    files: &'a Files,
    declared: BTreeMap<String, TableEntry>,
    provenance: Vec<Provenance>,
}

impl<'a> Loader<'a> {
    pub fn new(files: &'a Files, entries: Vec<TableEntry>) -> Result<Self, TableError> {
        let mut declared = BTreeMap::new();
        for entry in entries {
            let file = entry.file.clone();
            if declared.insert(file.clone(), entry).is_some() {
                return Err(file_error(MAIN, format!("файл «{file}» описан дважды")));
            }
        }
        Ok(Self {
            files,
            declared,
            provenance: Vec::new(),
        })
    }

    /// Читает таблицу. Отсутствующий файл означает пустую таблицу.
    pub fn sheet(&mut self, file: &str, columns: &[&str]) -> Result<Option<Sheet>, TableError> {
        let Some(entry) = self.take(file)? else {
            return Ok(None);
        };
        let sheet = Sheet::read(file, text(self.files, file)?, columns)?;
        self.accept(entry, sheet.rows.len())?;
        Ok(Some(sheet))
    }

    /// Читает фигуры GeoJSON с их свойствами. Отсутствующий файл означает, что фигур нет.
    pub(crate) fn features<P: DeserializeOwned>(
        &mut self,
        file: &str,
    ) -> Result<Vec<Feature<P>>, TableError> {
        let Some(entry) = self.take(file)? else {
            return Ok(Vec::new());
        };
        let collection: Collection = serde_json::from_str(text(self.files, file)?)
            .map_err(|e| file_error(file, format!("не читается как GeoJSON: {e}")))?;
        self.accept(entry, collection.features.len())?;
        let parsed = collection.features.into_iter().enumerate();
        parsed
            .map(|(index, feature)| {
                serde_json::from_str(feature.get())
                    .map_err(|e| shape_error(file, index, format!("не читается: {e}")))
            })
            .collect()
    }

    /// Требует указать происхождение чисел, которые записаны в самом главном файле.
    pub fn numbers(&mut self) -> Result<(), TableError> {
        if let Some(entry) = self.take(MAIN)? {
            self.accept(entry, 0)?;
        }
        Ok(())
    }

    /// Двоичный файл целиком. `rows` в сведениях о нём равно нулю.
    pub(crate) fn bytes(&mut self, file: &str) -> Result<Option<&'a [u8]>, TableError> {
        let Some(entry) = self.take(file)? else {
            return Ok(None);
        };
        self.accept(entry, 0)?;
        Ok(self.files.get(file).map(Vec::as_slice))
    }

    pub(crate) fn has(&self, file: &str) -> bool {
        self.files.contains_key(file)
    }

    fn take(&mut self, file: &str) -> Result<Option<TableEntry>, TableError> {
        if !self.has(file) {
            return Ok(None);
        }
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
        Ok(Some(entry))
    }

    fn accept(&mut self, entry: TableEntry, rows: usize) -> Result<(), TableError> {
        let rows =
            u32::try_from(rows).map_err(|_| file_error(&entry.file, "слишком много строк"))?;
        self.provenance.push(Provenance {
            table: entry.file,
            source: entry.source,
            as_of: entry.as_of,
            license: entry.license,
            confidence: entry.confidence,
            rows,
        });
        Ok(())
    }

    /// Проверяет, что использованы все файлы и все записи о них.
    pub fn finish(self) -> Result<Vec<Provenance>, TableError> {
        if let Some(file) = self.declared.keys().next() {
            let message = if self.has(file) {
                "такая таблица не используется, проверьте имя файла"
            } else {
                "таблица описана, но файла нет"
            };
            return Err(file_error(file, message));
        }
        let used = |name: &String| self.provenance.iter().any(|p| p.table == *name);
        let extra = self.files.keys().find(|name| *name != MAIN && !used(name));
        match extra {
            Some(extra) => Err(file_error(extra, "лишний файл, проверьте его имя")),
            None => Ok(self.provenance),
        }
    }
}

/// Текст файла без метки порядка байтов.
pub fn text<'a>(files: &'a Files, file: &str) -> Result<&'a str, TableError> {
    let bytes = files
        .get(file)
        .ok_or_else(|| file_error(file, "файл не найден"))?;
    let text = std::str::from_utf8(bytes).map_err(|_| {
        file_error(
            file,
            "файл не в кодировке UTF-8. В Excel выберите «CSV UTF-8»",
        )
    })?;
    Ok(text.strip_prefix('\u{feff}').unwrap_or(text))
}

pub(crate) fn shape_error(file: &str, index: usize, message: impl Into<String>) -> TableError {
    TableError::Shape {
        file: file.to_owned(),
        number: index + 1,
        message: message.into(),
    }
}

#[derive(Deserialize)]
struct Collection<'a> {
    #[serde(borrow)]
    features: Vec<&'a serde_json::value::RawValue>,
}

/// Фигура GeoJSON.
#[derive(Deserialize)]
pub(crate) struct Feature<P> {
    pub properties: P,
    pub geometry: Geometry,
}

/// Координаты идут в порядке GeoJSON: долгота, широта.
#[derive(Deserialize)]
#[serde(tag = "type", content = "coordinates")]
pub(crate) enum Geometry {
    Polygon(Vec<Vec<[f64; 2]>>),
    MultiPolygon(Vec<Vec<Vec<[f64; 2]>>>),
    LineString(Vec<[f64; 2]>),
    MultiLineString(Vec<Vec<[f64; 2]>>),
}
