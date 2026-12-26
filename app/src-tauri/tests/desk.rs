//! Всё, что окно просит у программы, проверяется без самого окна.

use linefront_app::desk::{Desk, Request};
use serde_json::{Value, json};
use std::path::PathBuf;

struct Table {
    folder: tempfile::TempDir,
    desk: Desk,
}

impl Table {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        // Папки с мирами ещё нет: программа создаёт её сама.
        let desk = Desk::new(folder.path().join("миры"));
        Self { folder, desk }
    }

    fn ask(&self, request: Value) -> Result<Vec<u8>, String> {
        let request: Request = serde_json::from_value(request).unwrap();
        self.desk.answer(request).map_err(|error| error.to_string())
    }

    fn json(&self, request: Value) -> Value {
        serde_json::from_slice(&self.ask(request).unwrap()).unwrap()
    }

    fn create(&self) -> Value {
        self.json(json!({"command": "create", "scenario": "two-banks"}))
    }

    fn path(&self, name: &str) -> PathBuf {
        self.folder.path().join("миры").join(name)
    }
}

fn day(world: &Value, key: &str) -> i64 {
    world[key].as_i64().unwrap()
}

#[test]
fn a_new_world_is_created_shown_and_found_again() {
    let table = Table::new();
    let scenarios = table.json(json!({"command": "scenarios"}));
    let names: Vec<&str> = scenarios
        .as_array()
        .unwrap()
        .iter()
        .map(|scenario| scenario["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Украина, 24 февраля 2022 года", "Два берега"]);
    assert_eq!(table.json(json!({"command": "worlds"})), json!([]));

    let first = table.create();
    assert_eq!(first["name"], "Два берега");
    // 1 января 2000 года, считая от 1 января 1970 года.
    assert_eq!((day(&first, "first"), day(&first, "last")), (10957, 10957));
    let second = table.create();
    assert_eq!(second["name"], "Два берега 2");
    assert!(table.path("Два берега.linefront").is_file());
    assert!(table.path("Два берега 2.linefront").is_file());

    let map = table.json(json!({"command": "baseMap"}));
    assert_eq!(map["columns"], 256);
    assert_eq!(map["sites"].as_array().unwrap().len(), 8);
    assert_eq!(
        table.ask(json!({"command": "relief"})).unwrap(),
        Vec::<u8>::new()
    );

    std::fs::write(table.path("заметка.txt"), "не мир").unwrap();
    std::fs::write(table.path("порча.linefront"), "не мир").unwrap();
    let worlds = table.json(json!({"command": "worlds"}));
    let worlds = worlds.as_array().unwrap();
    assert_eq!(worlds.len(), 3, "посторонний файл в списке не нужен");
    let broken = worlds
        .iter()
        .find(|world| world["name"] == "порча")
        .unwrap();
    assert!(
        broken["problem"]
            .as_str()
            .unwrap()
            .contains("не является сохранением")
    );
    let good = worlds
        .iter()
        .find(|world| world["name"] == "Два берега")
        .unwrap();
    assert_eq!((&good["problem"], day(good, "last")), (&Value::Null, 10957));
}

#[test]
fn days_are_counted_in_short_pieces() {
    let table = Table::new();
    let start = day(&table.create(), "last");
    let until = start + 400;
    let mut last = start;
    let mut pieces = 0;
    while last < until {
        let next = table.json(json!({"command": "advance", "until": until}));
        let next = next.as_i64().unwrap();
        assert!(next > last, "каждый ответ продвигает мир");
        // Посчитанное сразу можно смотреть.
        let bytes = table.ask(json!({"command": "day", "date": next, "since": start}));
        assert!(!bytes.unwrap().is_empty());
        last = next;
        pieces += 1;
    }
    assert_eq!(last, until);
    assert!(pieces > 1, "долгий счёт обязан отвечать по дороге");
    // Дальше заданного дня мир не идёт.
    assert_eq!(
        table.json(json!({"command": "advance", "until": until})),
        until
    );
    assert_eq!(
        table.json(json!({"command": "advance", "until": start})),
        until
    );

    let path = table.path("Два берега.linefront");
    let world = table.json(json!({"command": "open", "path": path}));
    assert_eq!((day(&world, "first"), day(&world, "last")), (start, until));
}

/// Ответ `day`: длина описания, само описание и байты поля.
#[test]
fn a_day_carries_its_description_and_field() {
    let table = Table::new();
    let start = day(&table.create(), "last");
    let until = start + 60;
    while table.json(json!({"command": "advance", "until": until})) != until {}
    let bytes = table
        .ask(json!({"command": "day", "date": until, "since": start}))
        .unwrap();
    let (length, rest) = bytes.split_first_chunk::<4>().unwrap();
    let (text, field) = rest.split_at(u32::from_le_bytes(*length) as usize);
    let shown: Value = serde_json::from_slice(text).unwrap();
    assert_eq!(shown["date"], until);
    assert!(!shown["line"].as_array().unwrap().is_empty());
    assert!(!shown["gains"].as_array().unwrap().is_empty());
    assert_eq!(field.len(), 256 * 192);

    let history = table.json(json!({"command": "history", "from": start, "to": until}));
    assert_eq!(history["gained"].as_array().unwrap().len(), 61);
    assert!(!history["events"].as_array().unwrap().is_empty());
}

#[test]
fn mistakes_are_explained_and_keep_the_open_world() {
    let table = Table::new();
    let error = table.ask(json!({"command": "baseMap"})).unwrap_err();
    assert!(error.contains("мир не открыт"), "{error}");

    table.create();
    std::fs::write(table.path("порча.linefront"), "не мир").unwrap();
    let old = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../crates/lf-cli/tests/data/stage-1.linefront"
    );
    let cases = [
        (
            json!({"command": "open", "path": table.path("нет.linefront")}),
            "не найден",
        ),
        (
            json!({"command": "open", "path": table.path("порча.linefront")}),
            "не является сохранением",
        ),
        (json!({"command": "open", "path": old}), "нет карты"),
        (
            json!({"command": "create", "scenario": "нет такого"}),
            "нет такого",
        ),
        (
            json!({"command": "day", "date": 1, "since": 1}),
            "данных нет",
        ),
    ];
    for (request, expected) in cases {
        let error = table.ask(request.clone()).unwrap_err();
        assert!(error.contains(expected), "{request}: {error}");
    }
    let map = table.json(json!({"command": "baseMap"}));
    assert_eq!(map["columns"], 256, "прежний мир остался открытым");
}

/// Windows не даёт удалить открытый файл, а удаляют миры в папке, выйдя из них.
#[test]
fn a_world_left_behind_releases_its_file() {
    let table = Table::new();
    table.create();
    table.json(json!({"command": "close"}));
    std::fs::remove_file(table.path("Два берега.linefront")).unwrap();
    assert_eq!(table.json(json!({"command": "worlds"})), json!([]));
    let error = table.ask(json!({"command": "baseMap"})).unwrap_err();
    assert!(error.contains("мир не открыт"), "{error}");
}

/// Каждый сценарий, вложенный в программу, открывается и содержит карту.
#[test]
fn every_scenario_inside_the_program_works() {
    let table = Table::new();
    let world = table.json(json!({"command": "create", "scenario": "ukraine-2022"}));
    assert_eq!(world["name"], "Украина, 24 февраля 2022 года");
    let map = table.json(json!({"command": "baseMap"}));
    assert!(map["sites"].as_array().unwrap().len() > 3000);
    assert!(
        map["stillness"]
            .as_str()
            .unwrap()
            .contains("стоит на месте")
    );
    let relief = table.ask(json!({"command": "relief"})).unwrap();
    assert_eq!(relief.len(), 1792 * 1536 * 2);
}
