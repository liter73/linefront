//! Ответ на вопросы «где проходит линия фронта» и «почему она сдвинулась».

use lf_core::date::SimDate;
use lf_core::geo::Side;
use lf_core::history::{Metric, SeriesKey};
use lf_core::id::{SiteId, SpeedId, StateId};
use lf_core::journal::{Event, Subject};
use lf_core::picture::Picture;
use lf_sim::scenario::Scenario;
use lf_spatial::{Grid, Line, StateArea, contour};
use lf_store::{SaveFile, StoreError};
use lf_world::World;

/// Края спорной зоны: здесь у одной стороны три четверти контроля, у другой четверть.
const EDGE: f64 = 0.5;

#[derive(Debug, thiserror::Error)]
pub enum FrontError {
    #[error("в этом мире нет карты, поэтому нет и линии фронта")]
    NoMap,
    #[error("за {date} данных нет, в файле дни с {first} по {last}")]
    NoData {
        date: SimDate,
        first: SimDate,
        last: SimDate,
    },
    #[error("начало периода {from} должно быть раньше его конца {to}")]
    Backwards { from: SimDate, to: SimDate },
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// Кто держит объект. У спорного объекта названа сторона, которая держала его последней.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Holding {
    pub holder: Side,
    pub contested: bool,
}

/// Где проходит линия и кто чем управляет в конце дня.
#[derive(Debug, Clone, PartialEq)]
pub struct FrontView {
    pub date: SimDate,
    /// Здесь силы сторон равны.
    pub line: Vec<Line>,
    /// Края спорной зоны со стороны «плюс» и со стороны «минус».
    pub edges: [Vec<Line>; 2],
    /// Площадь стран по обе стороны линии, км². Стран, закрытых для линии, здесь нет.
    pub areas: Vec<(StateId, StateArea)>,
    /// Спорная зона, км².
    pub contested: f64,
    pub sites: Vec<(SiteId, Holding)>,
    pub picture: Picture,
}

impl FrontView {
    pub fn length_km(&self) -> f64 {
        self.line.iter().map(Line::length_km).sum()
    }
}

/// Что изменилось после дня `from` по день `to`.
#[derive(Debug, Clone, PartialEq)]
pub struct FrontChange {
    pub from: SimDate,
    pub to: SimDate,
    /// Сколько км² получила сторона «плюс» от каждого источника, от большего к меньшему.
    pub gains: Vec<(SpeedId, f64)>,
    /// Смена контроля объектов и другие события карты по порядку.
    pub events: Vec<Event>,
}

/// Почему линия не движется, если двигать её нечему.
pub fn stillness(world: &World) -> Option<&'static str> {
    world.speeds.is_empty().then_some(
        "Войск на карте пока нет, поэтому линия стоит на месте. Они появятся на следующих этапах",
    )
}

pub fn look(file: &SaveFile, scenario: &Scenario, date: SimDate) -> Result<FrontView, FrontError> {
    let world = scenario.world.as_ref().ok_or(FrontError::NoMap)?;
    let picture = picture(file, date)?;
    let grid = Grid::new(picture.theatre());
    // Каждая линия требует обойти всю карту, поэтому их строят одновременно.
    let [line, plus_edge, minus_edge] = std::thread::scope(|scope| {
        let (grid, picture) = (&grid, &picture);
        [0.0, EDGE, -EDGE]
            .map(|level| scope.spawn(move || contour(grid, |cell| picture.at(cell), level)))
            .map(|job| job.join().expect("построение линии завершилось с ошибкой"))
    });

    let key = |subject: Subject, metric: Metric| SeriesKey { subject, metric };
    let area = |metric: Metric| {
        let states = world.states.iter();
        file.values(states.map(|(id, _)| key(Subject::State(id), metric)), date)
    };
    let (plus, minus) = (area(Metric::AreaPlus)?, area(Metric::AreaMinus)?);
    let areas = world.states.iter().zip(plus).zip(minus);
    let areas = areas.filter_map(|(((id, _), plus), minus)| {
        let (plus, minus) = (km2(plus?), km2(minus?));
        Some((id, StateArea { plus, minus }))
    });
    let contested = file.values([key(Subject::World, Metric::Contested)], date)?;
    let sites = world.sites.iter();
    let control = sites.map(|(id, _)| key(Subject::Site(id), Metric::Control));
    let control = file.values(control, date)?;
    let sites = world.sites.iter().zip(control);
    Ok(FrontView {
        date,
        line,
        edges: [plus_edge, minus_edge],
        areas: areas.collect(),
        contested: km2(contested[0].unwrap_or(0)),
        sites: sites
            .filter_map(|((id, _), control)| Some((id, holding(control?))))
            .collect(),
        picture,
    })
}

pub fn change(
    file: &SaveFile,
    scenario: &Scenario,
    from: SimDate,
    to: SimDate,
) -> Result<FrontChange, FrontError> {
    let world = scenario.world.as_ref().ok_or(FrontError::NoMap)?;
    if from >= to {
        return Err(FrontError::Backwards { from, to });
    }
    known(file, from)?;
    known(file, to)?;
    let mut gains = Vec::new();
    for (id, _) in world.speeds.iter() {
        let key = SeriesKey {
            subject: Subject::Speed(id),
            metric: Metric::Gain,
        };
        let days = file.series(key, from.next(), to)?;
        // Участок, который за эти дни не действовал, ничего не объясняет.
        if days.iter().any(|(_, gain)| *gain != 0) {
            gains.push((id, km2(days.iter().map(|(_, gain)| gain).sum())));
        }
    }
    gains.sort_by(|a, b| b.1.abs().total_cmp(&a.1.abs()));
    Ok(FrontChange {
        from,
        to,
        gains,
        events: events(file, world, from.next(), to)?,
    })
}

/// События карты с дня `from` по день `to` в том порядке, в котором они произошли.
pub(crate) fn events(
    file: &SaveFile,
    world: &World,
    from: SimDate,
    to: SimDate,
) -> Result<Vec<Event>, FrontError> {
    let sites = world.sites.iter().map(|(id, _)| Subject::Site(id));
    let mut events = Vec::new();
    for subject in sites.chain([Subject::World]) {
        events.extend(file.events_of(subject, from, to)?);
    }
    events.sort_by_key(|event| event.id);
    Ok(events)
}

/// Число дней с `from` по `to`. Ошибка, если каких-то из них в файле нет.
pub(crate) fn days(file: &SaveFile, from: SimDate, to: SimDate) -> Result<usize, FrontError> {
    known(file, from)?;
    known(file, to)?;
    usize::try_from(to.days() - from.days() + 1).map_err(|_| FrontError::Backwards { from, to })
}

/// Ряды площадей хранят тысячные км².
pub(crate) fn km2(thousandths: i64) -> f64 {
    thousandths as f64 / 1000.0
}

fn holding(control: i64) -> Holding {
    Holding {
        holder: if control > 0 { Side::Plus } else { Side::Minus },
        contested: control.abs() == 1,
    }
}

fn known(file: &SaveFile, date: SimDate) -> Result<(), FrontError> {
    let (first, last) = (file.start()?, file.date());
    if (first..=last).contains(&date) {
        Ok(())
    } else {
        Err(FrontError::NoData { date, first, last })
    }
}

fn picture(file: &SaveFile, date: SimDate) -> Result<Picture, FrontError> {
    known(file, date)?;
    file.picture(date)?.ok_or(FrontError::NoMap)
}
