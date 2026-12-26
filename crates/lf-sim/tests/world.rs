//! Чтение мира с картой: страны, объекты, сеть, фигуры и участки давления.

mod common;

use common::scenario_files;
use lf_core::geo::{GeoPoint, Side};
use lf_core::id::{Id, SiteId, StateId};
use lf_sim::scenario::Scenario;
use lf_world::{LinkKind, Role, ShapeKind, SiteKind, World};

fn two_banks() -> World {
    let scenario = Scenario::from_files(&scenario_files("two-banks")).unwrap();
    scenario.world.expect("в сценарии есть карта")
}

/// Меняет один файл образца и возвращает текст ошибки.
fn broken(file: &str, from: &str, to: &str) -> String {
    let mut files = scenario_files("two-banks");
    let text = String::from_utf8(files[file].clone()).unwrap();
    assert!(text.contains(from), "в {file} нет «{from}»");
    files.insert(file.to_owned(), text.replacen(from, to, 1).into_bytes());
    Scenario::from_files(&files).unwrap_err().to_string()
}

#[test]
fn reads_two_banks() {
    let world = two_banks();
    assert_eq!((world.theatre.tiles_x, world.theatre.tiles_y), (4, 3));
    assert_eq!(
        world.theatre.center,
        GeoPoint::from_degrees(0.0, 0.0).unwrap()
    );
    assert_eq!(world.river_ease, 0.1);

    let roles: Vec<Role> = world.states.iter().map(|(_, state)| state.role).collect();
    assert_eq!(
        roles,
        [
            Role::Side(Side::Plus),
            Role::Side(Side::Minus),
            Role::Access(Side::Minus),
            Role::Closed,
        ]
    );
    assert_eq!(world.side_name(Side::Plus), "Западная республика");
    assert_eq!(world.side_name(Side::Minus), "Восточный союз");

    assert_eq!(world.sites.len(), 8);
    let site = &world.sites[SiteId(4)];
    assert_eq!(
        (site.key.as_str(), site.kind),
        ("bridge", SiteKind::Settlement)
    );
    assert_eq!((site.state, site.people), (StateId(1), Some(60_000)));
    assert_eq!(site.place, GeoPoint::from_degrees(0.15, 0.45).unwrap());
    let station = &world.sites[SiteId(7)];
    assert_eq!(
        (station.kind, station.people, station.power_mw),
        (SiteKind::PowerPlant, None, Some(1200))
    );

    assert_eq!(world.links.len(), 7);
    let (_, link) = world.links.iter().nth(1).unwrap();
    assert_eq!((link.kind, link.length_km), (LinkKind::Rail, 53.0));
    assert_eq!((link.from.index(), link.to.index()), (2, 3));
    assert_eq!(link.path.len(), 3);

    let count = |test: fn(&ShapeKind) -> bool| {
        let shapes = world.shapes.iter();
        shapes.filter(|shape| test(&shape.kind)).count()
    };
    assert_eq!(count(|kind| matches!(kind, ShapeKind::State(_))), 4);
    assert_eq!(count(|kind| matches!(kind, ShapeKind::Region(_))), 2);
    assert_eq!(count(|kind| *kind == ShapeKind::Held(Side::Minus)), 1);
    assert_eq!(count(|kind| *kind == ShapeKind::Lake), 1);
    assert_eq!(count(|kind| *kind == ShapeKind::River), 1);

    assert_eq!(world.speeds.len(), 3);
    let (_, south) = world.speeds.iter().nth(1).unwrap();
    assert_eq!((south.radius_km, south.km_per_day), (35.0, -0.8));
    assert_eq!(south.from.to_string(), "2000-03-01");
    assert!(world.relief.is_none());
}

#[test]
fn world_survives_the_save_section() {
    let scenario = Scenario::from_files(&scenario_files("two-banks")).unwrap();
    let section = scenario.to_section();
    assert_eq!(Scenario::from_section(&section).unwrap(), scenario);
    // У каждого файла, включая главный, указано, откуда он.
    assert_eq!(scenario.provenance.len(), scenario_files("two-banks").len());
    let shapes = scenario
        .provenance
        .iter()
        .find(|p| p.table == "borders.geojson");
    assert_eq!(shapes.unwrap().rows, 6);
}

#[test]
fn a_scenario_without_a_map_has_no_world() {
    let scenario = Scenario::from_files(&scenario_files("core-ledger")).unwrap();
    assert!(scenario.world.is_none());
}

#[test]
fn mistakes_name_the_line() {
    let cases = [
        (
            broken(
                "sites.csv",
                "bridge,Заречный,settlement,east",
                "bridge,Заречный,settlement,eas",
            ),
            ["sites.csv, строка 6", "возможно, «east»"],
        ),
        (
            broken("sites.csv", "0.15,0.45", "0.15,190"),
            ["sites.csv, строка 6", "долгота 190° вне диапазона"],
        ),
        (
            broken(
                "sites.csv",
                "coast,Береговой,settlement",
                "coast,Береговой,village",
            ),
            ["sites.csv, строка 7", "вид объекта «village» неизвестен"],
        ),
        (
            broken("sites.csv", "coast,", "border,"),
            ["sites.csv, строка 7", "уже описан в строке 5"],
        ),
        (
            broken("front_speed.csv", "50,1.0", "50,200"),
            ["front_speed.csv, строка 2", "не больше 60 км/день"],
        ),
        (
            broken(
                "front_speed.csv",
                "2000-03-01,2000-05-31",
                "2000-05-31,2000-03-01",
            ),
            ["front_speed.csv, строка 3", "раньше"],
        ),
        (
            broken("front_speed.csv", ",35,", ",0,"),
            ["front_speed.csv, строка 3", "радиус"],
        ),
        (
            broken("borders.geojson", "\"state\":\"east\"", "\"state\":\"est\""),
            ["borders.geojson, фигура 2", "возможно, «east»"],
        ),
        (
            broken("borders.geojson", "[1.3,-0.4]", "[1.3,-94]"),
            ["borders.geojson, фигура 2", "широта -94° вне диапазона"],
        ),
        (
            broken("borders.geojson", "[0.0,0.6],[0.0,-0.5]]]", "[0.0,0.6]]]"),
            ["borders.geojson, фигура 2", "не замкнут"],
        ),
        (
            broken("held.geojson", "\"side\":\"minus\"", "\"side\":\"mines\""),
            ["held.geojson, фигура 1", "mines"],
        ),
        (
            broken("water.geojson", "\"kind\":\"lake\"", "\"kind\":\"river\""),
            [
                "water.geojson, фигура 1",
                "вид фигуры Polygon, а нужен LineString",
            ],
        ),
        (
            broken("water.geojson", "[0.36,0.62]", "[0.36]"),
            ["water.geojson, фигура 2", "не читается"],
        ),
        (
            broken("links.geojson", "\"to\":\"border\"", "\"to\":\"bordr\""),
            ["links.geojson, фигура 2", "возможно, «border»"],
        ),
        (
            broken(
                "scenario.toml",
                "file = \"water.geojson\"",
                "file = \"wate.geojson\"",
            ),
            ["water.geojson", "не указано происхождение"],
        ),
        (
            broken("scenario.toml", "role = \"plus\"", "role = \"pluss\""),
            ["scenario.toml", "pluss"],
        ),
        (
            broken("scenario.toml", "role = \"plus\"", "role = \"closed\""),
            ["scenario.toml", "нет страны с ролью plus"],
        ),
        (
            broken("scenario.toml", "tiles = [4, 3]", "tiles = [400, 300]"),
            ["scenario.toml", "блоков"],
        ),
        (
            broken("scenario.toml", "river_ease = 0.1", "river_ease = 0"),
            ["scenario.toml", "river_ease"],
        ),
        (
            broken(
                "scenario.toml",
                "center = [0.0, 0.0]",
                "center = [95.0, 0.0]",
            ),
            ["scenario.toml", "широта 95° вне диапазона"],
        ),
    ];
    for (message, parts) in cases {
        for part in parts {
            assert!(message.contains(part), "нет «{part}» в: {message}");
        }
    }
}

#[test]
fn a_map_needs_borders_and_a_theatre() {
    let mut files = scenario_files("two-banks");
    files.remove("borders.geojson");
    let main = String::from_utf8(files["scenario.toml"].clone()).unwrap();
    let start = main.find("[[table]]").unwrap();
    let end = start + main[start + 1..].find("[[table]]").unwrap() + 1;
    let main = format!("{}{}", &main[..start], &main[end..]);
    files.insert("scenario.toml".to_owned(), main.into_bytes());
    let error = Scenario::from_files(&files).unwrap_err().to_string();
    assert!(error.contains("borders.geojson: файл не найден"), "{error}");

    // Файл карты без раздела [theatre] не пропадает молча.
    let error = broken("scenario.toml", "[theatre]", "[theater]");
    assert!(error.contains("theater"), "{error}");
}

#[test]
fn text_in_another_encoding_is_explained() {
    let mut files = scenario_files("two-banks");
    files.insert("sites.csv".to_owned(), vec![b'k', b'e', b'y', 0xCF, 0xF0]);
    let error = Scenario::from_files(&files).unwrap_err().to_string();
    assert!(
        error.contains("sites.csv: файл не в кодировке UTF-8"),
        "{error}"
    );
}
