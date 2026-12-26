//! Данные для окна обязаны совпадать с тем, что показывает команда `front`.

use lf_analytics::{front, view};
use lf_core::date::SimDate;
use lf_core::geo::{GeoPoint, MapPoint};
use lf_core::id::{Id, SiteId};
use lf_core::num::format_scaled;
use lf_session::{Session, read_scenario_folder};
use lf_sim::scenario::Scenario;
use lf_spatial::Grid;
use std::path::{Path, PathBuf};
use std::process::Command;

fn folder(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../data/scenarios/{name}"))
}

/// Мир «Двух берегов» через полгода после начала.
fn banks() -> (tempfile::TempDir, Session) {
    let temp = tempfile::tempdir().unwrap();
    let files = read_scenario_folder(&folder("two-banks")).unwrap();
    let mut session = Session::create(&temp.path().join("мир"), &files, 1, false).unwrap();
    session.advance(181).unwrap();
    (temp, session)
}

fn whole(km2: f64) -> String {
    format_scaled(km2.round() as i128, 0)
}

#[test]
fn view_matches_front() {
    let (temp, session) = banks();
    let Session { file, scenario, .. } = &session;
    let world = scenario.world.as_ref().unwrap();
    let grid = Grid::new(world.theatre);
    for offset in [0, 75, 181] {
        let date = scenario.start.add_days(offset);
        let output = Command::new(env!("CARGO_BIN_EXE_linefront"))
            .args(["front", "мир", "--date", &date.to_string()])
            .args(["--geojson", "линия.geojson"])
            .current_dir(temp.path())
            .output()
            .unwrap();
        let text = String::from_utf8(output.stdout).unwrap();
        let day = view::day(file, scenario, date, scenario.start).unwrap();
        assert_eq!(day.date, date);

        let head = format!(
            "Длина {} км, спорная зона {} км²",
            whole(day.length_km),
            whole(day.contested)
        );
        assert!(text.contains(&head), "нет «{head}»:\n{text}");
        assert_eq!(day.areas.len(), 3);
        for area in &day.areas {
            let name = &world.states.iter().nth(area.state).unwrap().1.name;
            let row = [name.clone(), whole(area.plus), whole(area.minus)];
            let start = format!("  {name} ");
            let line = text.lines().find(|line| line.starts_with(&start));
            for part in &row {
                assert!(line.unwrap().contains(part), "нет «{part}»:\n{text}");
            }
        }

        let json = std::fs::read_to_string(temp.path().join("линия.geojson")).unwrap();
        let json: serde_json::Value = serde_json::from_str(&json).unwrap();
        let [plus, minus] = &day.edges;
        for (index, lines) in [&day.line, plus, minus].into_iter().enumerate() {
            let expected = json["features"][index]["geometry"]["coordinates"]
                .as_array()
                .unwrap();
            assert_eq!(lines.len(), expected.len());
            for (line, expected) in lines.iter().zip(expected) {
                let expected = expected.as_array().unwrap();
                assert_eq!(line.len(), expected.len() * 2);
                for (point, expected) in line.as_chunks::<2>().0.iter().zip(expected) {
                    let [x, y] = point.map(f64::from);
                    let place = grid.unproject(MapPoint { x, y });
                    let gap = (place.lon() - expected[0].as_f64().unwrap()).abs()
                        + (place.lat() - expected[1].as_f64().unwrap()).abs();
                    assert!(gap < 3e-5, "{date}: {place:?} вместо {expected}");
                }
            }
        }

        // Картина поля идёт рядами с севера на юг, как точки обычной картинки.
        let picture = file.picture(date).unwrap().unwrap();
        let (width, height) = (world.theatre.width(), world.theatre.height());
        assert_eq!(day.field.len(), width * height);
        for (index, byte) in day.field.iter().enumerate() {
            let cell = world
                .theatre
                .cell(index % width, height - 1 - index / width);
            assert_eq!(*byte, picture.bytes()[cell.index()]);
        }

        let look = front::look(file, scenario, date).unwrap();
        for (site, holding) in look.sites {
            let expected = holding.holder.sign() as i8 * if holding.contested { 1 } else { 2 };
            assert_eq!(day.control[site.index()], expected);
        }

        let gains: Vec<(usize, f64)> = day.gains.iter().map(|g| (g.speed, g.km2)).collect();
        if offset == 0 {
            assert!(gains.is_empty(), "сравнивать первый день не с чем");
        } else {
            let change = front::change(file, scenario, scenario.start, date).unwrap();
            let expected = change.gains.iter().map(|(id, km2)| (id.index(), *km2));
            assert_eq!(gains, expected.collect::<Vec<_>>());
        }
    }
}

#[test]
fn history_adds_up() {
    let (_temp, session) = banks();
    let Session { file, scenario, .. } = &session;
    let (from, to) = (scenario.start, file.date());
    let history = view::history(file, scenario, from, to).unwrap();
    assert_eq!(history.first, from);
    assert_eq!(history.gained.len(), 182);
    assert_eq!(history.contested.len(), 182);
    assert_eq!(
        history.gained[0], 0.0,
        "до первого дня мира движения не было"
    );

    let change = front::change(file, scenario, from, to).unwrap();
    let total: f64 = change.gains.iter().map(|(_, km2)| km2).sum();
    let gained: f64 = history.gained.iter().sum();
    assert!((gained - total).abs() < 1e-6, "{gained} и {total}");
    assert_eq!(history.events.len(), change.events.len());
    let first = &history.events[0];
    assert_eq!(first.date, change.events[0].date);
    assert!(!first.causes.is_empty());

    // Кусок истории равен той же части целой: так окно дочитывает новые дни.
    let middle = from.add_days(100);
    let tail = view::history(file, scenario, middle, to).unwrap();
    assert_eq!(tail.first, middle);
    assert_eq!(tail.gained, history.gained[100..]);
    assert_eq!(tail.contested, history.contested[100..]);
    let late = history.events.iter().filter(|event| event.date >= middle);
    assert!(late.eq(&tail.events));
}

#[test]
fn base_map_is_in_metres_of_the_theatre() {
    let scenario = Scenario::from_files(&read_scenario_folder(&folder("two-banks")).unwrap());
    let scenario = scenario.unwrap();
    let world = scenario.world.as_ref().unwrap();
    let grid = Grid::new(world.theatre);
    let map = view::base_map(&scenario).unwrap();
    assert_eq!((map.columns, map.rows, map.cell_m), (256, 192, 1000.0));
    assert_eq!(map.sides, ["Западная республика", "Восточный союз"]);
    let states = map.states.iter().map(|s| (&*s.name, s.side, s.access));
    let expected = [
        ("Западная республика", 1, false),
        ("Восточный союз", -1, false),
        ("Северное княжество", -1, true),
        ("Нейтральный край", 0, false),
    ];
    assert!(states.eq(expected));
    assert!(map.states.iter().all(|state| !state.rings.is_empty()));
    assert_eq!(map.sites.len(), world.sites.len());
    for (index, site) in map.sites.iter().enumerate() {
        let source = &world.sites[SiteId::from_index(index)];
        let place = grid.project(source.place);
        assert_eq!(site.name, source.name);
        assert!((f64::from(site.x) - place.x).abs() <= 0.5);
        assert!((f64::from(site.y) - place.y).abs() <= 0.5);
    }
    assert_eq!(map.links.len(), world.links.len());
    assert_eq!(map.speeds.len(), 3);
    assert!(map.lakes.len() == 1 && map.rivers.len() == 1);
    assert!(view::relief(&scenario).is_none());

    let plain = read_scenario_folder(&folder("core-ledger")).unwrap();
    let plain = Scenario::from_files(&plain).unwrap();
    let error = view::base_map(&plain).unwrap_err().to_string();
    assert!(error.contains("нет карты"), "{error}");
}

#[test]
fn relief_is_the_right_way_up() {
    let files = read_scenario_folder(&folder("ukraine-2022")).unwrap();
    let scenario = Scenario::from_files(&files).unwrap();
    let theatre = scenario.world.as_ref().unwrap().theatre;
    let relief = view::relief(&scenario).unwrap();
    let height = |lat: f64, lon: f64| {
        let place = GeoPoint::from_degrees(lat, lon).unwrap();
        let grid = Grid::new(theatre);
        let cell = grid.cell_at(grid.project(place)).unwrap();
        let (x, y) = theatre.place(cell);
        relief[(theatre.height() - 1 - y) * theatre.width() + x]
    };
    assert!(height(48.160, 24.500) > 1500, "Говерла");
    assert!(height(50.45, 30.52) < 250, "Киев");
    assert!(height(43.5, 34.0) <= 0, "Чёрное море");
}

#[test]
fn view_of_a_missing_day_says_what_there_is() {
    let (_temp, session) = banks();
    let Session { file, scenario, .. } = &session;
    let late = SimDate::parse("2005-01-01").unwrap();
    let error = view::day(file, scenario, late, scenario.start)
        .unwrap_err()
        .to_string();
    assert!(error.contains("по 2000-06-30"), "{error}");
}
