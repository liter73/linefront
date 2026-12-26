//! Данные для окна: что нарисовать на карте и показать рядом с ней.
//!
//! Координаты даны в целых метрах от центра театра, x на восток, y на север. Точки линии записаны
//! подряд: x, y, x, y. У замкнутой линии последняя точка повторяет первую. Картины клеток идут
//! рядами с севера на юг, каждый ряд с запада на восток, как точки обычного изображения.

use crate::front::{self, FrontError};
use lf_core::date::SimDate;
use lf_core::geo::{CELL_M, GeoPoint, MapPoint, Side, TILE, Theatre};
use lf_core::history::{Metric, SeriesKey};
use lf_core::id::Id;
use lf_core::journal::{CauseRef, Event, EventKind, Subject};
use lf_sim::scenario::{Provenance, Scenario};
use lf_spatial::{Grid, Line};
use lf_store::SaveFile;
use lf_world::{LinkKind, Role, ShapeKind, SiteKind};
use serde::Serialize;

/// Часть карты, которая не меняется день ото дня.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BaseMap {
    /// Клеток с запада на восток и с севера на юг.
    pub columns: usize,
    pub rows: usize,
    pub cell_m: f64,
    /// Названия сторон «плюс» и «минус».
    pub sides: [String; 2],
    pub states: Vec<StateView>,
    pub regions: Vec<AreaView>,
    pub lakes: Vec<AreaView>,
    pub rivers: Vec<AreaView>,
    pub links: Vec<LinkView>,
    pub sites: Vec<SiteView>,
    /// Названия источников, которые двигают линию.
    pub speeds: Vec<String>,
    /// Почему линия стоит на месте, если источников нет.
    pub stillness: Option<&'static str>,
    pub sources: Vec<Provenance>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StateView {
    pub name: String,
    /// 1 и −1 у стран сторон «плюс» и «минус», 0 у страны, закрытой для линии.
    pub side: i8,
    /// Страна не воюет, но пустила войска стороны.
    pub access: bool,
    pub rings: Vec<Vec<i32>>,
}

/// Площадь или линия с названием. Кольца площади идут вперемешку, внешние и внутренние.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AreaView {
    pub name: String,
    pub parts: Vec<Vec<i32>>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LinkView {
    pub kind: LinkKind,
    pub path: Vec<i32>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SiteView {
    pub name: String,
    pub kind: SiteKind,
    /// Номер страны в [`BaseMap::states`].
    pub state: usize,
    pub x: i32,
    pub y: i32,
    pub people: Option<u32>,
    pub power_mw: Option<u32>,
}

/// Карта на конец дня.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DayView {
    pub date: SimDate,
    pub line: Vec<Vec<i32>>,
    /// Края спорной зоны со стороны «плюс» и со стороны «минус».
    pub edges: [Vec<Vec<i32>>; 2],
    pub length_km: f64,
    /// Спорная зона, км².
    pub contested: f64,
    pub areas: Vec<StateArea>,
    /// Кто держит объекты, по порядку [`BaseMap::sites`]: 2 и −2 уверенно, 1 и −1 у спорного
    /// объекта, 0 у объекта, до которого линия не доходит.
    pub control: Vec<i8>,
    /// Что дал стороне «плюс» каждый источник после дня сравнения, от большего к меньшему.
    pub gains: Vec<Gain>,
    /// Поле контроля, по байту на клетку, см. [`lf_core::picture::Picture::byte`].
    #[serde(skip)]
    pub field: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct StateArea {
    pub state: usize,
    pub plus: f64,
    pub minus: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Gain {
    pub speed: usize,
    pub km2: f64,
}

/// Дни подряд, начиная с `first`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HistoryView {
    pub first: SimDate,
    /// Сколько км² сторона «плюс» получила за каждый день от всех источников вместе.
    pub gained: Vec<f64>,
    /// Спорная зона, км².
    pub contested: Vec<f64>,
    pub events: Vec<MapEvent>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MapEvent {
    pub date: SimDate,
    pub site: Option<usize>,
    pub change: Change,
    /// Источники из [`BaseMap::speeds`], от сильного к слабому.
    pub causes: Vec<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Change {
    /// Объект стал спорным.
    Contested,
    /// Объект перешёл к стороне «плюс» или «минус».
    Plus,
    Minus,
    /// Линия дошла до края карты.
    Edge,
}

pub fn base_map(scenario: &Scenario) -> Result<BaseMap, FrontError> {
    let world = scenario.world.as_ref().ok_or(FrontError::NoMap)?;
    let grid = Grid::new(world.theatre);
    let shapes = |wanted: &dyn Fn(ShapeKind) -> bool| -> Vec<AreaView> {
        let found = world.shapes.iter().filter(|shape| wanted(shape.kind));
        found
            .map(|shape| AreaView {
                name: shape.name.clone(),
                parts: shape.parts.iter().map(|part| path(&grid, part)).collect(),
            })
            .collect()
    };
    let states = world.states.iter().map(|(id, state)| {
        let (side, access) = match state.role {
            Role::Side(side) => (Some(side), false),
            Role::Access(side) => (Some(side), true),
            Role::Closed => (None, false),
        };
        let outline = shapes(&|kind| kind == ShapeKind::State(id));
        StateView {
            name: state.name.clone(),
            side: side.map_or(0, |side| side.sign() as i8),
            access,
            rings: outline.into_iter().flat_map(|shape| shape.parts).collect(),
        }
    });
    let sites = world.sites.iter().map(|(_, site)| {
        let place = grid.project(site.place);
        SiteView {
            name: site.name.clone(),
            kind: site.kind,
            state: site.state.index(),
            x: metres(place.x),
            y: metres(place.y),
            people: site.people,
            power_mw: site.power_mw,
        }
    });
    Ok(BaseMap {
        columns: world.theatre.width(),
        rows: world.theatre.height(),
        cell_m: CELL_M,
        sides: [Side::Plus, Side::Minus].map(|side| world.side_name(side).to_owned()),
        states: states.collect(),
        regions: shapes(&|kind| matches!(kind, ShapeKind::Region(_))),
        lakes: shapes(&|kind| kind == ShapeKind::Lake),
        rivers: shapes(&|kind| kind == ShapeKind::River),
        links: world
            .links
            .iter()
            .map(|(_, link)| LinkView {
                kind: link.kind,
                path: path(&grid, &link.path),
            })
            .collect(),
        sites: sites.collect(),
        speeds: world.speeds.iter().map(|(_, s)| s.name.clone()).collect(),
        stillness: front::stillness(world),
        sources: scenario.provenance.clone(),
    })
}

/// Высота клеток в метрах. Нет, если сценарий её не задаёт.
pub fn relief(scenario: &Scenario) -> Option<Vec<i16>> {
    let world = scenario.world.as_ref()?;
    Some(rows(world.theatre, world.relief.as_ref()?))
}

/// Карта на день `date`. Вклады источников считаются после дня `since`.
pub fn day(
    file: &SaveFile,
    scenario: &Scenario,
    date: SimDate,
    since: SimDate,
) -> Result<DayView, FrontError> {
    let world = scenario.world.as_ref().ok_or(FrontError::NoMap)?;
    let view = front::look(file, scenario, date)?;
    let gains = if since < date {
        front::change(file, scenario, since, date)?.gains
    } else {
        Vec::new()
    };
    let mut control = vec![0; world.sites.len()];
    for (site, holding) in &view.sites {
        let sure = if holding.contested { 1 } else { 2 };
        control[site.index()] = holding.holder.sign() as i8 * sure;
    }
    let lines = |lines: &[Line]| lines.iter().map(flat).collect();
    Ok(DayView {
        date,
        line: lines(&view.line),
        edges: [lines(&view.edges[0]), lines(&view.edges[1])],
        length_km: view.length_km(),
        contested: view.contested,
        areas: view
            .areas
            .iter()
            .map(|(state, area)| StateArea {
                state: state.index(),
                plus: area.plus,
                minus: area.minus,
            })
            .collect(),
        control,
        gains: gains
            .into_iter()
            .map(|(speed, km2)| Gain {
                speed: speed.index(),
                km2,
            })
            .collect(),
        field: rows(world.theatre, view.picture.bytes()),
    })
}

/// Площади и события карты с дня `from` по день `to`.
pub fn history(
    file: &SaveFile,
    scenario: &Scenario,
    from: SimDate,
    to: SimDate,
) -> Result<HistoryView, FrontError> {
    let world = scenario.world.as_ref().ok_or(FrontError::NoMap)?;
    let mut gained = vec![0; front::days(file, from, to)?];
    for (id, _) in world.speeds.iter() {
        let key = SeriesKey {
            subject: Subject::Speed(id),
            metric: Metric::Gain,
        };
        for (sum, (_, gain)) in gained.iter_mut().zip(file.series(key, from, to)?) {
            *sum += gain;
        }
    }
    let key = SeriesKey {
        subject: Subject::World,
        metric: Metric::Contested,
    };
    let contested = file.series(key, from, to)?;
    let events = front::events(file, world, from, to)?;
    Ok(HistoryView {
        first: from,
        gained: gained.into_iter().map(front::km2).collect(),
        contested: contested
            .iter()
            .map(|(_, area)| front::km2(*area))
            .collect(),
        events: events.iter().filter_map(map_event).collect(),
    })
}

fn map_event(event: &Event) -> Option<MapEvent> {
    let change = match event.kind {
        EventKind::SiteContested => Change::Contested,
        EventKind::SiteTaken { side: Side::Plus } => Change::Plus,
        EventKind::SiteTaken { side: Side::Minus } => Change::Minus,
        EventKind::LineAtEdge => Change::Edge,
        _ => return None,
    };
    let site = match event.subject {
        Subject::Site(id) => Some(id.index()),
        _ => None,
    };
    let causes = event.causes.iter().filter_map(|cause| match cause.source {
        CauseRef::Speed(id) => Some(id.index()),
        _ => None,
    });
    Some(MapEvent {
        date: event.date,
        site,
        change,
        causes: causes.collect(),
    })
}

fn metres(value: f64) -> i32 {
    value.round() as i32
}

fn point(place: MapPoint) -> [i32; 2] {
    [metres(place.x), metres(place.y)]
}

fn path(grid: &Grid, points: &[GeoPoint]) -> Vec<i32> {
    let places = points.iter().map(|place| point(grid.project(*place)));
    places.flatten().collect()
}

fn flat(line: &Line) -> Vec<i32> {
    let ends = line.points.first().filter(|_| line.closed);
    let points = line.points.iter().chain(ends);
    points.flat_map(|place| point(*place)).collect()
}

/// Переставляет клетки из порядка поля в порядок изображения.
fn rows<T: Copy>(theatre: Theatre, cells: &[T]) -> Vec<T> {
    let mut all = Vec::with_capacity(cells.len());
    for y in (0..theatre.height()).rev() {
        for x in (0..theatre.width()).step_by(TILE) {
            let from = theatre.cell(x, y).index();
            all.extend_from_slice(&cells[from..from + TILE]);
        }
    }
    all
}
