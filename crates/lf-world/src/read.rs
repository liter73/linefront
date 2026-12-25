//! Сборка мира из файлов сценария.
//!
//! | Файл | Что в нём |
//! |---|---|
//! | `borders.geojson` | суша государств и области |
//! | `held.geojson` | территории, которые сторона держит в начале вне своих границ |
//! | `water.geojson` | озёра, водохранилища и реки |
//! | `sites.csv` | города, узлы, порты, электростанции |
//! | `links.geojson` | железные и автомобильные дороги между объектами |
//! | `front_speed.csv` | участки давления |
//! | `relief.png` | высоты, см. `relief.rs` |

use crate::relief;
use crate::shapes::{Shape, ShapeKind, lines, rings};
use crate::table::{Feature, Loader, MAIN, TableError, file_error, keys, lookup, shape_error};
use crate::world::{Link, LinkKind, Role, Site, SiteKind, SpeedPatch, State, World};
use lf_core::geo::{GeoPoint, Side, Theatre};
use lf_core::id::{LinkId, SiteId, SpeedId, StateId, Table};
use serde::Deserialize;
use std::collections::BTreeMap;

const BORDERS: &str = "borders.geojson";
const HELD: &str = "held.geojson";
const WATER: &str = "water.geojson";
const SITES: &str = "sites.csv";
const LINKS: &str = "links.geojson";
const SPEEDS: &str = "front_speed.csv";
const RELIEF: &str = "relief.png";

/// Раздел `[theatre]` главного файла.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TheatreEntry {
    /// Широта и долгота центра.
    center: [f64; 2],
    /// Блоков с запада на восток и с юга на север.
    tiles: [u16; 2],
    river_ease: f64,
}

/// Запись `[[state]]` главного файла.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StateEntry {
    key: String,
    name: String,
    role: RoleName,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum RoleName {
    Plus,
    Minus,
    PlusAccess,
    MinusAccess,
    Closed,
}

impl From<RoleName> for Role {
    fn from(name: RoleName) -> Self {
        match name {
            RoleName::Plus => Self::Side(Side::Plus),
            RoleName::Minus => Self::Side(Side::Minus),
            RoleName::PlusAccess => Self::Access(Side::Plus),
            RoleName::MinusAccess => Self::Access(Side::Minus),
            RoleName::Closed => Self::Closed,
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
enum Border {
    State { state: String },
    Region { state: String, name: String },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Held {
    side: SideName,
    name: String,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum SideName {
    Plus,
    Minus,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
enum Water {
    Lake { name: String },
    River { name: String },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LinkEntry {
    key: String,
    kind: LinkName,
    from: String,
    to: String,
    length_km: f64,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum LinkName {
    Rail,
    Road,
}

impl World {
    pub fn read(
        theatre: &TheatreEntry,
        states: Vec<StateEntry>,
        files: &mut Loader<'_>,
    ) -> Result<Self, TableError> {
        let [lat, lon] = theatre.center;
        let center = GeoPoint::from_degrees(lat, lon)
            .map_err(|e| file_error(MAIN, format!("center: {e}")))?;
        let mut world = Self {
            theatre: Theatre {
                center,
                tiles_x: theatre.tiles[0],
                tiles_y: theatre.tiles[1],
            },
            river_ease: theatre.river_ease,
            states: states
                .into_iter()
                .map(|entry| State {
                    key: entry.key,
                    name: entry.name,
                    role: entry.role.into(),
                })
                .collect(),
            sites: Table::default(),
            links: Table::default(),
            shapes: Vec::new(),
            speeds: Table::default(),
            relief: None,
        };
        // Размер карты и роли проверяются до чтения остального: от них зависит рельеф.
        let main = |message: String| file_error(MAIN, message);
        world.validate().map_err(main)?;

        if !files.has(BORDERS) {
            return Err(file_error(
                BORDERS,
                "файл не найден, без него нет ни суши, ни моря",
            ));
        }
        let known = keys(&world.states, |state| &state.key);
        world.shapes = borders(files, &known)?;
        world.shapes.extend(held(files)?);
        world.shapes.extend(water(files)?);
        world.sites = sites(files, &known)?;
        world.links = links(files, &keys(&world.sites, |site| &site.key))?;
        world.speeds = speeds(files)?;
        world.relief = files
            .bytes(RELIEF)?
            .map(|png| relief::read(png, world.theatre).map_err(|e| file_error(RELIEF, e)))
            .transpose()?;
        world.validate().map_err(main)?;
        Ok(world)
    }
}

/// Превращает каждую фигуру файла и добавляет к ошибке её номер.
fn shapes<P>(
    file: &str,
    features: Vec<Feature<P>>,
    shape: impl Fn(Feature<P>) -> Result<Shape, String>,
) -> Result<Vec<Shape>, TableError> {
    let features = features.into_iter().enumerate();
    features
        .map(|(index, feature)| shape(feature).map_err(|e| shape_error(file, index, e)))
        .collect()
}

fn borders(
    files: &mut Loader<'_>,
    states: &BTreeMap<String, StateId>,
) -> Result<Vec<Shape>, TableError> {
    let features = files.features::<Border>(BORDERS)?;
    shapes(BORDERS, features, |feature| {
        let (kind, name) = match feature.properties {
            Border::State { state } => (
                ShapeKind::State(lookup("ключ страны", &state, states)?),
                state,
            ),
            Border::Region { state, name } => (
                ShapeKind::Region(lookup("ключ страны", &state, states)?),
                name,
            ),
        };
        Ok(Shape {
            kind,
            name,
            parts: rings(feature.geometry)?,
        })
    })
}

fn held(files: &mut Loader<'_>) -> Result<Vec<Shape>, TableError> {
    shapes(HELD, files.features::<Held>(HELD)?, |feature| {
        Ok(Shape {
            kind: ShapeKind::Held(match feature.properties.side {
                SideName::Plus => Side::Plus,
                SideName::Minus => Side::Minus,
            }),
            name: feature.properties.name,
            parts: rings(feature.geometry)?,
        })
    })
}

fn water(files: &mut Loader<'_>) -> Result<Vec<Shape>, TableError> {
    shapes(WATER, files.features::<Water>(WATER)?, |feature| {
        Ok(match feature.properties {
            Water::Lake { name } => Shape {
                kind: ShapeKind::Lake,
                name,
                parts: rings(feature.geometry)?,
            },
            Water::River { name } => Shape {
                kind: ShapeKind::River,
                name,
                parts: lines(feature.geometry)?,
            },
        })
    })
}

fn sites(
    files: &mut Loader<'_>,
    states: &BTreeMap<String, StateId>,
) -> Result<Table<SiteId, Site>, TableError> {
    let columns = [
        "key", "name", "kind", "state", "lat", "lon", "people", "power_mw",
    ];
    let mut sites = Table::default();
    let Some(sheet) = files.sheet(SITES, &columns)? else {
        return Ok(sites);
    };
    let mut seen = BTreeMap::new();
    for row in sheet.rows() {
        let key = row.required("key")?;
        if let Some(first) = seen.insert(key.to_owned(), row.line) {
            return Err(row.error(format!("объект «{key}» уже описан в строке {first}")));
        }
        sites.push(Site {
            key: key.to_owned(),
            name: row.required("name")?.to_owned(),
            kind: match row.required("kind")? {
                "settlement" => SiteKind::Settlement,
                "junction" => SiteKind::Junction,
                "port" => SiteKind::Port,
                "power_plant" => SiteKind::PowerPlant,
                "industry" => SiteKind::Industry,
                other => {
                    return Err(row.error(format!(
                        "вид объекта «{other}» неизвестен, допустимы settlement, junction, \
                         port, power_plant, industry"
                    )));
                }
            },
            state: row.lookup("ключ страны", row.required("state")?, states)?,
            place: GeoPoint::parse(row.required("lat")?, row.required("lon")?)
                .map_err(|e| row.error(e.to_string()))?,
            people: row.whole("people")?,
            power_mw: row.whole("power_mw")?,
        });
    }
    Ok(sites)
}

fn links(
    files: &mut Loader<'_>,
    sites: &BTreeMap<String, SiteId>,
) -> Result<Table<LinkId, Link>, TableError> {
    let features = files.features::<LinkEntry>(LINKS)?.into_iter().enumerate();
    features
        .map(|(index, feature)| {
            link(feature, sites).map_err(|message| shape_error(LINKS, index, message))
        })
        .collect()
}

fn link(feature: Feature<LinkEntry>, sites: &BTreeMap<String, SiteId>) -> Result<Link, String> {
    let entry = feature.properties;
    if !(entry.length_km > 0.0 && entry.length_km.is_finite()) {
        return Err(format!("длина {} км, а нужна больше нуля", entry.length_km));
    }
    let mut parts = lines(feature.geometry)?;
    if parts.len() != 1 {
        return Err("участок сети состоит из одной линии".to_owned());
    }
    Ok(Link {
        kind: match entry.kind {
            LinkName::Rail => LinkKind::Rail,
            LinkName::Road => LinkKind::Road,
        },
        from: lookup("ключ объекта", &entry.from, sites)?,
        to: lookup("ключ объекта", &entry.to, sites)?,
        key: entry.key,
        length_km: entry.length_km,
        path: parts.remove(0),
    })
}

fn speeds(files: &mut Loader<'_>) -> Result<Table<SpeedId, SpeedPatch>, TableError> {
    let columns = [
        "key",
        "name",
        "from",
        "until",
        "lat",
        "lon",
        "radius_km",
        "km_per_day",
    ];
    let mut speeds = Table::default();
    let Some(sheet) = files.sheet(SPEEDS, &columns)? else {
        return Ok(speeds);
    };
    let mut seen = BTreeMap::new();
    for row in sheet.rows() {
        let key = row.required("key")?;
        if let Some(first) = seen.insert(key.to_owned(), row.line) {
            return Err(row.error(format!("участок «{key}» уже описан в строке {first}")));
        }
        let date = |column: &str| {
            let missing = || row.error(format!("столбец «{column}» не заполнен"));
            row.date(column)?.ok_or_else(missing)
        };
        let patch = SpeedPatch {
            key: key.to_owned(),
            name: row.required("name")?.to_owned(),
            from: date("from")?,
            until: date("until")?,
            place: GeoPoint::parse(row.required("lat")?, row.required("lon")?)
                .map_err(|e| row.error(e.to_string()))?,
            radius_km: row.decimal("radius_km")?,
            km_per_day: row.decimal("km_per_day")?,
        };
        patch.check().map_err(|message| row.error(message))?;
        speeds.push(patch);
    }
    Ok(speeds)
}
