//! Линия фронта вместе с миром: начальное поле, фаза P55, причины и вклады.

mod common;

use common::{day, scenario_files};
use lf_core::geo::{CellId, MapPoint, Side};
use lf_core::history::{DayRecord, Metric, SeriesKey, combined_hash};
use lf_core::id::{Id, SiteId, SpeedId, StateId};
use lf_core::journal::{CauseRef, Event, EventKind, Subject};
use lf_core::phase::Phase;
use lf_sim::scenario::{Files, Scenario};
use lf_sim::{Simulation, Space};

const BORDER: SiteId = SiteId(3);
const BRIDGE: SiteId = SiteId(4);
const COAST: SiteId = SiteId(5);

fn world(files: &Files) -> Simulation {
    Simulation::new(&Scenario::from_files(files).unwrap(), 1).unwrap()
}

fn two_banks() -> Simulation {
    world(&scenario_files("two-banks"))
}

/// Заменяет участки давления своими строками.
fn with_speeds(rows: &str) -> Simulation {
    let mut files = scenario_files("two-banks");
    let header = "key,name,from,until,lat,lon,radius_km,km_per_day\n";
    files.insert(
        "front_speed.csv".to_owned(),
        format!("{header}{rows}").into_bytes(),
    );
    world(&files)
}

/// Клетка, в которую попадает точка в километрах от центра карты.
fn cell(space: &Space, x: f64, y: f64) -> CellId {
    let point = MapPoint {
        x: x * 1000.0,
        y: y * 1000.0,
    };
    space.grid().cell_at(point).unwrap()
}

/// Где линия пересекает ряд `y`, если идти с запада, в км от центра карты.
fn line(space: &Space, y: f64) -> f64 {
    let value = |x: f64| space.value(cell(space, x, y)).unwrap();
    let mut x = -29.5;
    while value(x + 1.0) >= 0.0 {
        x += 1.0;
    }
    let (a, b) = (value(x), value(x + 1.0));
    x + a / (a - b)
}

fn run(sim: &mut Simulation, until: &str) -> Vec<DayRecord> {
    let mut days = Vec::new();
    while sim.date() < day(until) {
        days.push(sim.step().unwrap());
    }
    days
}

fn events(days: &[DayRecord], subject: Subject) -> Vec<Event> {
    let all = days.iter().flat_map(|record| &record.events);
    all.filter(|event| event.subject == subject)
        .cloned()
        .collect()
}

#[test]
fn opening_field_follows_shapes() {
    let sim = two_banks();
    let space = sim.space().unwrap();
    let near = |x: f64, y: f64, expected: f64| {
        let value = space.value(cell(space, x, y)).unwrap();
        assert!(
            (value - expected).abs() < 0.02,
            "в точке {x}, {y}: {value}, а не {expected}"
        );
    };
    // Граница между странами проходит по меридиану 0.
    near(-3.5, 20.5, libm::tanh(3.5 / 3.0));
    near(0.5, 20.5, -libm::tanh(0.5 / 3.0));
    near(60.0, 20.5, -1.0);
    // Занятый участок: север на широте −0,15°, запад на долготе −0,35°.
    near(-20.5, -14.5, libm::tanh((0.15 * 110.574 - 14.5) / 3.0));
    near(-41.5, -40.5, libm::tanh((41.5 - 0.35 * 111.32) / 3.0));
    near(-20.5, -40.5, -1.0);
    // Страна с доступом: линия идёт по её границе, широта 0,6°.
    near(-15.5, 67.5, -libm::tanh((67.5 - 0.6 * 110.574) / 3.0));

    // Море, озеро и нейтральная страна закрыты.
    for (x, y) in [(-60.5, -80.5), (17.5, -3.5), (-60.5, 80.5)] {
        assert_eq!(space.value(cell(space, x, y)), None, "клетка {x}, {y}");
    }
    let holder = |id: SiteId| space.control(id).unwrap().holder;
    assert_eq!(
        [holder(BORDER), holder(BRIDGE), holder(COAST)],
        [Side::Minus; 3]
    );
    assert_eq!(holder(SiteId(0)), Side::Plus);
    // Порт стоит на самом берегу и берёт ближайшую клетку суши.
    assert_eq!(holder(SiteId(1)), Side::Plus);

    let areas = space.areas();
    // Занятый участок: 0,35° долготы на 0,3635° широты в среднем до берега.
    let expected = 0.35 * 111.32 * 0.3635 * 110.574;
    let held = areas.by_state[0].minus;
    assert!(
        (held - expected).abs() < 10.0,
        "занято {held} км², а не {expected}"
    );
    // Граница, у которой никто не воюет, не отдаёт земли соседу.
    for state in [1, 2] {
        let foreign = areas.by_state[state].plus;
        assert!(foreign < 0.5, "страна {state}: чужих {foreign} км²");
    }
    assert_eq!(areas.by_state[3].plus + areas.by_state[3].minus, 0.0);
}

#[test]
fn overlaps_and_gaps_are_reported() {
    let files = scenario_files("two-banks");
    let moved = |lon: &str| {
        let text = String::from_utf8(files["borders.geojson"].clone()).unwrap();
        let east = text.lines().nth(2).unwrap();
        let shifted = east.replace("[0.0,", &format!("[{lon},"));
        let mut files = files.clone();
        files.insert(
            "borders.geojson".to_owned(),
            text.replace(east, &shifted).into_bytes(),
        );
        world(&files)
    };
    let sim = two_banks();
    let coverage = sim.space().unwrap().coverage();
    assert_eq!((coverage.overlaps, coverage.gaps), (0, 0));

    // Между странами остался километр ничьей земли.
    let sim = moved("0.01");
    let coverage = sim.space().unwrap().coverage();
    assert_eq!(coverage.overlaps, 0);
    assert!((110..=125).contains(&coverage.gaps), "{coverage:?}");

    // Страны перекрываются на два километра: спорная клетка достаётся первой.
    let sim = moved("-0.018");
    let space = sim.space().unwrap();
    assert_eq!(space.coverage().gaps, 0);
    assert!((220..=250).contains(&space.coverage().overlaps));
    let ground = space.ground();
    assert_eq!(ground.state(cell(space, -0.5, 20.5)), Some(StateId(0)));
}

#[test]
fn reaching_the_edge_is_an_event() {
    let mut sim = with_speeds("rush,Рывок,2000-01-02,2000-01-20,0,0.5,400,20\n");
    let days = run(&mut sim, "2000-01-25");
    let found = events(&days, Subject::World);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].kind, EventKind::LineAtEdge);
    assert_eq!(found[0].phase, Phase::Control);
    assert_eq!(found[0].causes[0].source, CauseRef::Speed(SpeedId(0)));
    assert!(found[0].date > day("2000-01-05") && found[0].date < day("2000-01-12"));
}

#[test]
fn year_of_two_banks() {
    let mut sim = two_banks();
    let mut before = sim.space().unwrap().areas().weighted_plus;
    let mut days = Vec::new();
    while sim.date() < day("2000-12-31") {
        days.push(sim.step().unwrap());
        let space = sim.space().unwrap();
        let gap = space.areas().weighted_plus - before - space.gains().iter().sum::<f64>();
        assert!(
            gap.abs() < 1e-6,
            "{}: вклады расходятся на {gap} км²",
            sim.date()
        );
        before = space.areas().weighted_plus;
        if sim.date() == day("2000-01-10") {
            assert!(
                line(space, 16.5).abs() < 0.1,
                "линия сдвинулась без причины"
            );
        }
        if sim.date() == day("2000-06-30") {
            // Путь по формуле участка давления: до реки, 1 км реки в десять раз медленнее, дальше.
            let mut x: f64 = 0.0;
            for _ in 0..172 * 100 {
                let ahead = x + 1.0;
                let from_center = ahead - 0.2 * 111.32;
                let fade = (1.0 - from_center * from_center / 2500.0).max(0.0);
                let river = (39.0..40.0).contains(&ahead);
                x += 0.01 * fade * fade * if river { 0.1 } else { 1.0 };
            }
            let found = line(space, 16.5);
            assert!(
                (found - x).abs() < 1.5,
                "линия на {found} км, ожидалось {x}"
            );
        }
    }

    // Оба города на пути линии сначала становятся спорными, затем меняют владельца.
    for site in [BORDER, BRIDGE] {
        let found = events(&days, Subject::Site(site));
        let kinds: Vec<_> = found.iter().map(|event| event.kind.clone()).collect();
        assert_eq!(
            kinds,
            [
                EventKind::SiteContested,
                EventKind::SiteTaken { side: Side::Plus }
            ]
        );
        for event in &found {
            assert_eq!(event.causes[0].source, CauseRef::Speed(SpeedId(0)));
            assert!(event.causes[0].weight > 0);
        }
    }
    let space = sim.space().unwrap();
    let bridge = space.control(BRIDGE).unwrap();
    assert_eq!((bridge.holder, bridge.contested), (Side::Plus, false));
    assert_eq!(space.control(COAST).unwrap().holder, Side::Minus);
}

#[test]
fn the_river_costs_time() {
    let taken = |ease: &str| {
        let mut files = scenario_files("two-banks");
        let text = String::from_utf8(files["scenario.toml"].clone()).unwrap();
        let text = text.replace("river_ease = 0.1", &format!("river_ease = {ease}"));
        files.insert("scenario.toml".to_owned(), text.into_bytes());
        let mut sim = world(&files);
        run(&mut sim, "2000-06-30");
        sim.space().unwrap().control(BRIDGE).unwrap().since
    };
    let delay = taken("0.1").days() - taken("1.0").days();
    // Километр реки при скорости 0,78 км/день и проходимости 0,1.
    assert!((10..=14).contains(&delay), "задержка {delay} дней");
}

#[test]
fn rows_follow_the_declared_series() {
    let mut sim = two_banks();
    let keys = sim.series();
    let days = run(&mut sim, "2000-05-20");
    let row = &days.last().unwrap().row;
    assert_eq!(keys.len(), row.len());
    let read = |subject: Subject, metric: Metric| {
        let index = keys
            .iter()
            .position(|key| *key == SeriesKey { subject, metric });
        index.map(|index| row[index])
    };
    let space = sim.space().unwrap();
    let whole = |km2: f64| Some((km2 * 1000.0).round() as i64);
    let west = Subject::State(StateId(0));
    let areas = space.areas();
    assert_eq!(read(west, Metric::AreaPlus), whole(areas.by_state[0].plus));
    assert_eq!(
        read(west, Metric::AreaMinus),
        whole(areas.by_state[0].minus)
    );
    assert_eq!(
        read(Subject::World, Metric::Contested),
        whole(areas.contested)
    );
    for (index, gain) in space.gains().iter().enumerate() {
        let subject = Subject::Speed(SpeedId::from_index(index));
        assert_eq!(read(subject, Metric::Gain), whole(*gain));
        assert_ne!(*gain, 0.0, "участок {index} сегодня действует");
    }
    // Закрытая страна рядов не имеет.
    assert_eq!(read(Subject::State(StateId(3)), Metric::AreaPlus), None);
}

/// Состояние объекта в ряду: знак показывает владельца, 1 — спорный, 2 — уверенный контроль.
#[test]
fn control_of_sites_is_a_series() {
    let mut sim = two_banks();
    let keys = sim.series();
    let days = run(&mut sim, "2000-06-30");
    let history = |site: SiteId| -> Vec<i64> {
        let key = SeriesKey {
            subject: Subject::Site(site),
            metric: Metric::Control,
        };
        let index = keys.iter().position(|found| *found == key).unwrap();
        let mut values: Vec<i64> = days.iter().map(|record| record.row[index]).collect();
        values.dedup();
        values
    };
    assert_eq!(history(BRIDGE), [-2, -1, 2]);
    assert_eq!(history(COAST), [-2]);
    assert_eq!(history(SiteId(0)), [2]);
}

#[test]
fn frames_rebuild_the_field() {
    let mut sim = two_banks();
    let mut picture = sim.space().unwrap().picture().clone();
    let mut changed = 0;
    for record in run(&mut sim, "2000-03-15") {
        let frame = record.frame.unwrap();
        changed += usize::from(!frame.tiles.is_empty());
        assert!(picture.apply(&frame));
    }
    assert!(changed > 60, "картина менялась {changed} дней");
    let space = sim.space().unwrap();
    for index in 0..space.grid().cells() {
        let cell = CellId::from_index(index);
        let rounded = space.value(cell).map(|c| (c * 127.0).round() / 127.0);
        assert_eq!(picture.at(cell), rounded, "клетка {index}");
    }

    let mut plain = world(&scenario_files("core-ledger"));
    assert_eq!(plain.step().unwrap().frame, None);
}

#[test]
fn no_speed_no_motion() {
    let mut sim = with_speeds("");
    let (field, areas) = {
        let space = sim.space().unwrap();
        (space.picture().clone(), space.areas().clone())
    };
    let days = run(&mut sim, "2000-12-31");
    let space = sim.space().unwrap();
    assert_eq!((space.picture(), space.areas()), (&field, &areas));
    // Войска при этом живут своей жизнью: меняется только то, чем они заняты.
    let mut events = days.iter().flat_map(|record| &record.events);
    assert!(events.all(|event| matches!(event.kind, EventKind::FocusChanged { .. })));
}

#[test]
fn resume_equals_straight_run() {
    let scenario = Scenario::from_files(&scenario_files("two-banks")).unwrap();
    let mut whole = Simulation::new(&scenario, 1).unwrap();
    run(&mut whole, "2000-04-10");
    let mut half = Simulation::new(&scenario, 1).unwrap();
    run(&mut half, "2000-02-20");
    let mut resumed = Simulation::restore(&scenario, &half.sections()).unwrap();
    assert_eq!(
        resumed.space().unwrap().areas(),
        half.space().unwrap().areas()
    );
    run(&mut resumed, "2000-04-10");
    assert_eq!(resumed.hashes(), whole.hashes());
    assert_eq!(
        resumed.space().unwrap().areas(),
        whole.space().unwrap().areas()
    );
}

/// Эталон общий для всех платформ, см. docs/TESTING.md, раздел 4. Сверяется только карта: остальной
/// мир меняется вместе с другими системами, а линия фронта от них пока не зависит.
#[test]
fn golden_space_hash() {
    let mut sim = two_banks();
    let days = run(&mut sim, "2000-04-10");
    let mut map = days.last().unwrap().hashes.clone();
    map.retain(|(name, _)| name == "field" || name == "sites");
    assert_eq!(map.len(), 2);
    let hash: String = combined_hash(&map)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    assert_eq!(
        hash,
        "8ff65ff822b13fa32380051fd5c60b984aa7c4be74637777cf36900380c5ae88"
    );
}

#[test]
fn a_site_outside_the_map_is_refused() {
    let mut files = scenario_files("two-banks");
    let text = String::from_utf8(files["sites.csv"].clone()).unwrap();
    let text = text.replace("0.15,-0.85", "5,-0.85");
    files.insert("sites.csv".to_owned(), text.into_bytes());
    let scenario = Scenario::from_files(&files).unwrap();
    let error = Simulation::new(&scenario, 1).err().unwrap().to_string();
    assert!(
        error.contains("«Западная столица» лежит за краем карты"),
        "{error}"
    );
}
