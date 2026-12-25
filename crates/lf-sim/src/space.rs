//! Пространство внутри мира: начальное поле по фигурам карты и фаза P55.
//!
//! Здесь соединяются описание карты (`lf-world`) и расчёт поля (`lf-spatial`). Сами они друг о
//! друге не знают.

use lf_core::date::SimDate;
use lf_core::geo::{CELL_M, CellId, MapPoint, Side};
use lf_core::history::{Metric, SeriesKey};
use lf_core::id::{Id, SiteId, SpeedId, StateId};
use lf_core::journal::{CauseLink, CauseRef, CauseRole, EventKind, Journal, Subject};
use lf_core::phase::Phase;
use lf_core::picture::{Frame, Picture};
use lf_spatial::{
    Areas, ControlField, FieldError, Grid, Ground, SiteChange, SiteControl, SpeedMap, areas, fill,
    opening, trace,
};
use lf_world::{Role, ShapeKind, SpeedPatch, World};
use serde::{Deserialize, Serialize};

/// Допустимое расхождение площади и суммы вкладов за день, км².
const AREA_ERROR: f64 = 1e-6;
/// Объект у воды берёт ближайшую клетку суши не дальше стольких клеток.
const SHORE: usize = 5;
/// Линия меняет контроль объекта, когда проходит не дальше стольких клеток от него.
const NEAR: usize = 3;

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum SpaceError {
    #[error(transparent)]
    Field(#[from] FieldError),
    #[error("площадь разошлась с суммой вкладов на {gap} км²")]
    Area { gap: f64 },
}

/// Ошибки фигур карты, которые мир исправил сам.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Coverage {
    /// Клетки, на которые претендуют две страны. Они достались первой по списку.
    pub overlaps: usize,
    /// Клетки между двумя странами, которые не принадлежат ни одной. Они закрыты.
    pub gaps: usize,
}

struct Patch {
    from: SimDate,
    until: SimDate,
    /// Скорость с учётом проходимости местности.
    speed: SpeedMap,
}

/// Состояние, которое нельзя вычислить из поля.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct SiteState {
    /// У объекта закрытой страны контроля нет.
    control: Vec<Option<SiteControl>>,
    /// О том, что линия дошла до края карты, уже сообщено.
    edge_reported: bool,
}

pub struct Space {
    grid: Grid,
    ground: Ground,
    coverage: Coverage,
    patches: Vec<Patch>,
    /// Клетка, по которой судят о контроле объекта.
    site_cells: Vec<Option<CellId>>,
    /// Страны, для которых ведутся ряды площадей.
    states: Vec<StateId>,
    field: ControlField,
    /// Картина поля на конец дня: от неё считается, что изменилось завтра.
    picture: Picture,
    sites: Vec<Option<SiteControl>>,
    edge_reported: bool,
    areas: Areas,
    /// Прирост площади стороны «плюс» за последний день от каждого участка давления, км².
    gains: Vec<f64>,
}

/// Всё, что следует из сценария и не меняется со временем.
struct Layout {
    grid: Grid,
    ground: Ground,
    coverage: Coverage,
    outlines: Vec<Vec<MapPoint>>,
    sides: Vec<Option<Side>>,
    site_cells: Vec<Option<CellId>>,
}

impl Space {
    pub(crate) fn new(world: &World, start: SimDate) -> Result<Self, String> {
        let layout = Layout::new(world)?;
        let field = opening(
            &layout.grid,
            &layout.ground,
            &layout.sides,
            &layout.outlines,
        );
        let sites = layout.site_cells.iter().map(|cell| {
            cell.map(|cell| {
                let side = layout.sides[cell.index()].expect("у открытой клетки есть сторона");
                let mut control = SiteControl::new(side, start);
                control.update(field.at(cell), start);
                control
            })
        });
        let sites = sites.collect();
        Ok(Self::assemble(world, layout, field, sites, false))
    }

    pub(crate) fn restore(world: &World, field: &[u8], sites: &[u8]) -> Result<Self, String> {
        let layout = Layout::new(world)?;
        let field = ControlField::decode(&layout.grid, field)?;
        let state: SiteState = postcard::from_bytes(sites).map_err(|e| e.to_string())?;
        let known = state.control.iter().map(Option::is_some);
        if !known.eq(layout.site_cells.iter().map(Option::is_some)) {
            return Err("объекты не совпадают со сценарием".to_owned());
        }
        Ok(Self::assemble(
            world,
            layout,
            field,
            state.control,
            state.edge_reported,
        ))
    }

    fn assemble(
        world: &World,
        layout: Layout,
        field: ControlField,
        sites: Vec<Option<SiteControl>>,
        edge_reported: bool,
    ) -> Self {
        let Layout {
            grid,
            ground,
            coverage,
            site_cells,
            ..
        } = layout;
        let patches: Vec<Patch> = world
            .speeds
            .iter()
            .map(|(_, patch)| Patch {
                from: patch.from,
                until: patch.until,
                speed: spread(&grid, &ground, patch),
            })
            .collect();
        let open =
            |(id, state): (StateId, &lf_world::State)| (state.role != Role::Closed).then_some(id);
        Self {
            areas: areas(&ground, &field, world.states.len()),
            picture: field.picture(&ground),
            gains: vec![0.0; patches.len()],
            states: world.states.iter().filter_map(open).collect(),
            grid,
            ground,
            coverage,
            patches,
            site_cells,
            field,
            sites,
            edge_reported,
        }
    }

    pub fn grid(&self) -> &Grid {
        &self.grid
    }

    pub fn ground(&self) -> &Ground {
        &self.ground
    }

    pub fn coverage(&self) -> Coverage {
        self.coverage
    }

    /// Значение поля. У моря, озёр и закрытых стран его нет.
    pub fn value(&self, cell: CellId) -> Option<f64> {
        self.ground.is_open(cell).then(|| self.field.at(cell))
    }

    pub fn control(&self, site: SiteId) -> Option<SiteControl> {
        self.sites.get(site.index()).copied().flatten()
    }

    /// Поле, округлённое для истории и показа.
    pub fn picture(&self) -> &Picture {
        &self.picture
    }

    pub fn areas(&self) -> &Areas {
        &self.areas
    }

    pub fn gains(&self) -> &[f64] {
        &self.gains
    }

    pub(crate) fn field_bytes(&self) -> Vec<u8> {
        self.field.encode()
    }

    pub(crate) fn site_bytes(&self) -> Vec<u8> {
        let state = SiteState {
            control: self.sites.clone(),
            edge_reported: self.edge_reported,
        };
        postcard::to_allocvec(&state).expect("состояние всегда можно записать")
    }

    pub(crate) fn series(&self) -> Vec<SeriesKey> {
        let key = |subject: Subject, metric: Metric| SeriesKey { subject, metric };
        let states = self.states.iter().flat_map(|id| {
            [Metric::AreaPlus, Metric::AreaMinus].map(|metric| key(Subject::State(*id), metric))
        });
        let gains = (0..self.gains.len())
            .map(|index| key(Subject::Speed(SpeedId::from_index(index)), Metric::Gain));
        let sites = (0..).map(SiteId).zip(&self.sites);
        let sites = sites.filter(|(_, control)| control.is_some());
        states
            .chain([key(Subject::World, Metric::Contested)])
            .chain(gains)
            .chain(sites.map(|(id, _)| key(Subject::Site(id), Metric::Control)))
            .collect()
    }

    /// Площади в тысячных км² и контроль объектов. Они нужны для показа, точные значения даёт поле.
    pub(crate) fn write_row(&self, row: &mut Vec<i64>) {
        let whole = |km2: f64| (km2 * 1000.0).round() as i64;
        for id in &self.states {
            let area = self.areas.by_state[id.index()];
            row.extend([whole(area.plus), whole(area.minus)]);
        }
        row.push(whole(self.areas.contested));
        row.extend(self.gains.iter().map(|gain| whole(*gain)));
        row.extend(self.sites.iter().flatten().map(|site| {
            let sure = if site.contested { 1 } else { 2 };
            match site.holder {
                Side::Plus => sure,
                Side::Minus => -sure,
            }
        }));
    }

    /// Фаза P55: шаг поля, площади, смена контроля объектов. Возвращает, как изменилась картина.
    pub(crate) fn advance(
        &mut self,
        date: SimDate,
        journal: &mut Journal,
    ) -> Result<Frame, SpaceError> {
        let mut speed = SpeedMap::new(&self.grid);
        let active: Vec<bool> = self
            .patches
            .iter()
            .map(|patch| (patch.from..=patch.until).contains(&date))
            .collect();
        for (patch, _) in self.patches.iter().zip(&active).filter(|(_, on)| **on) {
            speed.add_map(&patch.speed);
        }
        let day = self.field.day(&self.ground, &speed)?;
        for ((gain, patch), on) in self.gains.iter_mut().zip(&self.patches).zip(&active) {
            *gain = if *on {
                day.used.share(|cell| patch.speed.get(cell))
            } else {
                0.0
            };
        }
        let before = self.areas.weighted_plus;
        self.areas = areas(&self.ground, &self.field, self.areas.by_state.len());
        let gap = self.areas.weighted_plus - before - self.gains.iter().sum::<f64>();
        if gap.is_nan() || gap.abs() > AREA_ERROR {
            return Err(SpaceError::Area { gap });
        }

        for index in 0..self.sites.len() {
            let (Some(site), Some(cell)) = (&mut self.sites[index], self.site_cells[index]) else {
                continue;
            };
            let holder = site.holder;
            if let Some(change) = site.update(self.field.at(cell), date) {
                let (kind, towards) = match change {
                    SiteChange::Contested => (EventKind::SiteContested, holder.other()),
                    SiteChange::Taken(side) => (EventKind::SiteTaken { side }, side),
                };
                let causes = self.movers(cell, towards, &active);
                let subject = Subject::Site(SiteId::from_index(index));
                journal.event(date, Phase::Control, kind, subject, causes);
            }
        }
        if day.at_edge && !self.edge_reported {
            self.edge_reported = true;
            let causes = self.gains.iter().enumerate();
            let causes = causes.map(|(index, gain)| (index, (gain.abs() * 1000.0).round() as i64));
            let causes = strongest_first(causes.collect());
            journal.event(
                date,
                Phase::Control,
                EventKind::LineAtEdge,
                Subject::World,
                causes,
            );
        }
        let picture = self.field.picture(&self.ground);
        let frame = self.picture.changes(&picture);
        self.picture = picture;
        Ok(frame)
    }

    /// Участки, которые двигали линию у клетки в пользу стороны. Вес равен скорости в метрах за
    /// день.
    fn movers(&self, cell: CellId, towards: Side, active: &[bool]) -> Vec<CauseLink> {
        let near = around(&self.grid, cell, NEAR);
        let patches = self.patches.iter().enumerate();
        let weights = patches
            .filter(|(index, _)| active[*index])
            .map(|(index, patch)| {
                let push = |cell: &CellId| patch.speed.get(*cell) * towards.sign();
                let strongest = near.iter().map(push).fold(0.0, f64::max);
                (index, (strongest * 1000.0).round() as i64)
            });
        strongest_first(weights.collect())
    }
}

/// Причины из пар «участок давления, вес». Если никто не давил, так мир устроен с начала.
fn strongest_first(weights: Vec<(usize, i64)>) -> Vec<CauseLink> {
    let link = |source: CauseRef, weight: i64| CauseLink {
        source,
        role: CauseRole::Trigger,
        weight,
    };
    let mut causes: Vec<CauseLink> = weights
        .into_iter()
        .filter(|(_, weight)| *weight > 0)
        .map(|(index, weight)| link(CauseRef::Speed(SpeedId::from_index(index)), weight))
        .collect();
    causes.sort_by_key(|cause| std::cmp::Reverse(cause.weight));
    if causes.is_empty() {
        causes.push(link(CauseRef::Initial, 1));
    }
    causes
}

/// Клетки квадрата со стороной `2 · reach + 1` вокруг клетки.
fn around(grid: &Grid, cell: CellId, reach: usize) -> Vec<CellId> {
    let theatre = grid.theatre();
    let (x, y) = theatre.place(cell);
    let range =
        |place: usize, cells: usize| place.saturating_sub(reach)..(place + reach + 1).min(cells);
    range(y, theatre.height())
        .flat_map(|y| range(x, theatre.width()).map(move |x| theatre.cell(x, y)))
        .collect()
}

/// Скорость участка по клеткам: полная в центре, у края круга плавно падает до нуля.
fn spread(grid: &Grid, ground: &Ground, patch: &SpeedPatch) -> SpeedMap {
    let mut speed = SpeedMap::new(grid);
    let center = grid.project(patch.place);
    for cell in (0..grid.cells()).map(CellId::from_index) {
        if !ground.is_open(cell) {
            continue;
        }
        let point = grid.cell_center(cell);
        let (x, y) = ((point.x - center.x) / CELL_M, (point.y - center.y) / CELL_M);
        let inside = 1.0 - (x * x + y * y) / (patch.radius_km * patch.radius_km);
        if inside > 0.0 {
            speed.add(cell, patch.km_per_day * inside * inside * ground.ease(cell));
        }
    }
    speed
}

impl Layout {
    fn new(world: &World) -> Result<Self, String> {
        let grid = Grid::new(world.theatre);
        let theatre = world.theatre;
        let mut ground = Ground::closed(theatre.cells());
        let mut sides = vec![None; theatre.cells()];
        let mut outlines = Vec::new();
        let mut coverage = Coverage::default();
        let projected = |parts: &[Vec<lf_core::geo::GeoPoint>]| -> Vec<Vec<MapPoint>> {
            let project = |part: &Vec<_>| part.iter().map(|point| grid.project(*point)).collect();
            parts.iter().map(project).collect()
        };

        for shape in &world.shapes {
            let ShapeKind::State(state) = shape.kind else {
                continue;
            };
            let rings = projected(&shape.parts);
            let role = world.states[state].role;
            let side = role.side();
            // По стране, которая только пустила войска, линия не движется.
            let ease = f64::from(u8::from(matches!(role, Role::Side(_))));
            for cell in fill(&grid, &rings) {
                if ground.state(cell).is_some_and(|owner| owner != state) {
                    coverage.overlaps += 1;
                    continue;
                }
                ground.open(cell, Some(state));
                ground.set_ease(cell, ease);
                sides[cell.index()] = side;
                if side.is_none() {
                    ground.close(cell);
                }
            }
            if side.is_some() {
                outlines.extend(rings);
            }
        }
        coverage.gaps = gaps(&grid, &ground);

        for shape in &world.shapes {
            match shape.kind {
                ShapeKind::Held(side) => {
                    let rings = projected(&shape.parts);
                    for cell in fill(&grid, &rings) {
                        let state = ground.state(cell);
                        let role = state.map(|state| world.states[state].role);
                        if matches!(role, Some(Role::Side(_))) {
                            sides[cell.index()] = Some(side);
                        }
                    }
                    outlines.extend(rings);
                }
                ShapeKind::Lake => {
                    for cell in fill(&grid, &projected(&shape.parts)) {
                        ground.close(cell);
                        sides[cell.index()] = None;
                    }
                }
                ShapeKind::River => {
                    for line in projected(&shape.parts) {
                        for cell in trace(&grid, &line) {
                            ground.set_ease(cell, ground.ease(cell).min(world.river_ease));
                        }
                    }
                }
                ShapeKind::State(_) | ShapeKind::Region(_) => {}
            }
        }
        // Держать закрытую озером клетку нельзя, даже если занятый участок описан после озера.
        for cell in (0..theatre.cells()).map(CellId::from_index) {
            if !ground.is_open(cell) {
                sides[cell.index()] = None;
            }
        }
        let site_cells = site_cells(world, &grid, &ground)?;
        Ok(Self {
            grid,
            ground,
            coverage,
            outlines,
            sides,
            site_cells,
        })
    }
}

/// Ничьи клетки шириной в одну между двумя разными странами.
fn gaps(grid: &Grid, ground: &Ground) -> usize {
    let theatre = grid.theatre();
    let owner = |x: usize, y: usize| ground.state(theatre.cell(x, y));
    let split = |a: Option<StateId>, b: Option<StateId>| a.is_some() && b.is_some() && a != b;
    let mut count = 0;
    for y in 1..theatre.height() - 1 {
        for x in 1..theatre.width() - 1 {
            let between =
                split(owner(x - 1, y), owner(x + 1, y)) || split(owner(x, y - 1), owner(x, y + 1));
            count += usize::from(owner(x, y).is_none() && between);
        }
    }
    count
}

fn site_cells(world: &World, grid: &Grid, ground: &Ground) -> Result<Vec<Option<CellId>>, String> {
    let mut cells = Vec::with_capacity(world.sites.len());
    for (_, site) in world.sites.iter() {
        let point = grid.project(site.place);
        let Some(cell) = grid.cell_at(point) else {
            return Err(format!("объект «{}» лежит за краем карты", site.name));
        };
        if world.states[site.state].role == Role::Closed {
            cells.push(None);
            continue;
        }
        let far = |cell: &CellId| {
            let center = grid.cell_center(*cell);
            let (dx, dy) = (center.x - point.x, center.y - point.y);
            dx * dx + dy * dy
        };
        let land = around(grid, cell, SHORE).into_iter();
        let land = land.filter(|cell| ground.is_open(*cell));
        let nearest = land.min_by(|a, b| far(a).total_cmp(&far(b)).then(a.cmp(b)));
        cells.push(if ground.is_open(cell) {
            Some(cell)
        } else {
            nearest
        });
    }
    Ok(cells)
}
