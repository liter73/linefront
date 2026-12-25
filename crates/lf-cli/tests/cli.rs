//! Запускает собранную программу так, как это делает человек.

use std::path::Path;
use std::process::{Command, Output};

fn run(folder: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_linefront"))
        .current_dir(folder)
        .args(args)
        .output()
        .unwrap()
}

fn ok(folder: &Path, args: &[&str]) -> String {
    let output = run(folder, args);
    let errors = String::from_utf8(output.stderr).unwrap();
    assert!(output.status.success(), "{args:?}: {errors}");
    // Разделитель тысяч — неразрывный пробел, для сравнения он неудобен.
    String::from_utf8(output.stdout)
        .unwrap()
        .replace('\u{a0}', " ")
}

fn fails(folder: &Path, args: &[&str]) -> String {
    let output = run(folder, args);
    assert!(!output.status.success(), "{args:?}");
    String::from_utf8(output.stderr).unwrap()
}

const FILE: &str = "мой мир/склад.linefront";

fn world() -> (tempfile::TempDir, String) {
    let folder = tempfile::tempdir().unwrap();
    std::fs::create_dir(folder.path().join("мой мир")).unwrap();
    let scenario = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/scenarios/core-ledger");
    (folder, scenario.to_str().unwrap().to_owned())
}

#[test]
fn whole_story_from_new_to_verify() {
    let (folder, scenario) = world();
    let at = folder.path();
    ok(
        at,
        &[
            "new",
            "--scenario",
            &scenario,
            "--out",
            FILE,
            "--seed",
            "42",
        ],
    );
    ok(at, &["run", FILE, "--days", "60"]);
    let text = ok(
        at,
        &[
            "input",
            FILE,
            "--flow",
            "goods:fuel-to-a",
            "--amount",
            "12,5",
            "--on",
            "2000-03-10",
        ],
    );
    assert!(
        text.contains("«Топливо в город А», установить 12,5 т в день"),
        "{text}"
    );
    ok(at, &["run", FILE, "--days", "60"]);
    let text = ok(at, &["inspect", FILE]);
    assert!(text.contains("прошло дней: 120"), "{text}");
    // Внешний счёт уходит в минус по устройству модели, человеку это показывают как обмен.
    assert!(
        text.contains("Внешний рынок, Топливо: поступило в мир"),
        "{text}"
    );
    assert!(!text.contains('−'), "{text}");
    assert!(
        text.contains("нехватка на счёте «Город Б», Топливо"),
        "{text}"
    );
    let text = ok(
        at,
        &[
            "explain",
            FILE,
            "--subject",
            "goods:city.b/fuel",
            "--from",
            "2000-03-01",
        ],
    );
    assert!(text.contains("прекращён поток «Ввоз топлива»"), "{text}");
    let text = ok(at, &["verify", FILE, "--replay"]);
    assert!(text.contains("дней: 120. Все хеши совпали"), "{text}");
}

/// Копия «Двух берегов» в папке «карта», которую можно менять.
fn map_to_edit() -> tempfile::TempDir {
    let folder = tempfile::tempdir().unwrap();
    let to = folder.path().join("карта");
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/scenarios/two-banks");
    std::fs::create_dir(&to).unwrap();
    for entry in std::fs::read_dir(source).unwrap() {
        let path = entry.unwrap().path();
        std::fs::copy(&path, to.join(path.file_name().unwrap())).unwrap();
    }
    folder
}

/// Без сил линия стоит, и программа обязана сказать почему.
#[test]
fn a_map_without_forces_says_so() {
    let folder = map_to_edit();
    let at = folder.path();
    let table = at.join("карта/front_speed.csv");
    let text = std::fs::read_to_string(&table).unwrap();
    std::fs::write(&table, text.lines().next().unwrap()).unwrap();
    let why = "Войск на карте пока нет, поэтому линия стоит на месте";
    let text = ok(at, &["new", "--scenario", "карта", "--out", "мир"]);
    assert!(text.contains(why), "{text}");
    ok(at, &["run", "мир", "--days", "5"]);
    let text = ok(at, &["front", "мир", "--since", "2000-01-01"]);
    assert!(text.contains(why), "{text}");
    assert!(text.contains("контроль не менялся"), "{text}");
    let text = ok(at, &["inspect", "мир"]);
    assert!(text.contains("Карта: 256 × 192 км"), "{text}");
}

#[test]
fn borders_that_do_not_meet_are_reported() {
    let folder = map_to_edit();
    let at = folder.path();
    let new = |out: &str| ok(at, &["new", "--scenario", "карта", "--out", out]);
    assert!(!new("ровно").contains("Границы стран"));

    let borders = at.join("карта/borders.geojson");
    let text = std::fs::read_to_string(&borders).unwrap();
    let east = text.lines().nth(2).unwrap();
    let moved = text.replace(east, &east.replace("[0.0,", "[0.01,"));
    std::fs::write(borders, moved).unwrap();
    let text = new("со щелью");
    assert!(
        text.contains("Границы стран сходятся не везде: ничьей земли 1"),
        "{text}"
    );
    assert!(text.contains("общей 0 км²"), "{text}");
}

#[test]
fn front_says_why() {
    let folder = tempfile::tempdir().unwrap();
    let at = folder.path();
    let scenario = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/scenarios/two-banks");
    let scenario = scenario.to_str().unwrap();
    ok(at, &["new", "--scenario", scenario, "--out", "карта"]);
    ok(at, &["run", "карта", "--days", "200"]);
    let text = ok(at, &["front", "карта"]);
    assert!(text.contains("Линия фронта на 2000-07-19"), "{text}");
    // Занятый участок и земля за линией показаны по странам.
    assert!(
        text.contains("Западная республика") && text.contains("Восточный союз"),
        "{text}"
    );
    assert!(text.contains("«Береговой»"), "{text}");
    assert!(!text.contains("Перемены"), "{text}");

    let text = ok(
        at,
        &[
            "front",
            "карта",
            "--date",
            "2000-06-30",
            "--since",
            "2000-01-10",
        ],
    );
    assert!(text.contains("Линия фронта на 2000-06-30"), "{text}");
    for expected in [
        "участок давления «Наступление к реке»",
        "участок давления «Давление на юге»",
        "«Пограничный» стал спорным",
        "«Заречный» перешёл под контроль: Западная республика",
    ] {
        assert!(text.contains(expected), "нет «{expected}»:\n{text}");
    }

    ok(
        at,
        &[
            "front",
            "карта",
            "--date",
            "2000-01-01",
            "--geojson",
            "линия.geojson",
        ],
    );
    let lines = std::fs::read_to_string(at.join("линия.geojson")).unwrap();
    let lines: serde_json::Value = serde_json::from_str(&lines).unwrap();
    let features = lines["features"].as_array().unwrap();
    let levels: Vec<f64> = features
        .iter()
        .map(|feature| feature["properties"]["level"].as_f64().unwrap())
        .collect();
    assert_eq!(levels, [0.0, 0.5, -0.5]);
    // В первый день линия идёт по границе стран: меридиан 0, широта от 0 до 0,6°.
    let points = features[0]["geometry"]["coordinates"].as_array().unwrap();
    let border = points.iter().flat_map(|line| line.as_array().unwrap());
    let border = border.filter(|p| p[1].as_f64().unwrap() > 0.05 && p[1].as_f64().unwrap() < 0.55);
    let mut count = 0;
    for point in border {
        assert!(point[0].as_f64().unwrap().abs() < 0.002, "{point}");
        count += 1;
    }
    assert!(count > 50, "точек на границе {count}");

    let core = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/scenarios/core-ledger");
    ok(
        at,
        &[
            "new",
            "--scenario",
            core.to_str().unwrap(),
            "--out",
            "счета",
        ],
    );
    assert!(fails(at, &["front", "счета"]).contains("нет карты"));
}

#[test]
fn existing_world_is_kept_without_force() {
    let (folder, scenario) = world();
    let at = folder.path();
    let new = ["new", "--scenario", &scenario, "--out", FILE];
    ok(at, &new);
    ok(at, &["run", FILE, "--days", "3"]);
    assert!(fails(at, &new).contains("уже существует"));
    assert!(ok(at, &["inspect", FILE]).contains("прошло дней: 3"));
    ok(at, &[&new[..], &["--force"]].concat());
    assert!(ok(at, &["inspect", FILE]).contains("прошло дней: 0"));
}

#[test]
fn mistakes_get_useful_answers() {
    let (folder, scenario) = world();
    let at = folder.path();
    ok(at, &["new", "--scenario", &scenario, "--out", FILE]);
    std::fs::write(at.join("заметки.txt"), "просто текст ".repeat(100)).unwrap();
    let cases: [(&[&str], &str); 10] = [
        (&["inspect", "нет.linefront"], "не найден"),
        (&["inspect", "заметки.txt"], "не является сохранением"),
        (
            &["explain", FILE, "--subject", "goods:city.b/fuel"],
            "ещё не посчитан",
        ),
        (
            &["explain", FILE, "--subject", "goods:city.d/fuel"],
            "возможно, «city.a»",
        ),
        (
            &["explain", FILE, "--subject", "goods:city.a/fule"],
            "возможно, «fuel»",
        ),
        (
            &["explain", FILE, "--subject", "city.a/fuel"],
            "goods:, money: или people:",
        ),
        (
            &["explain", FILE, "--subject", "goods:city.a"],
            "нужно счёт/актив",
        ),
        (
            &[
                "input",
                FILE,
                "--flow",
                "goods:fuel-import",
                "--amount",
                "1",
                "--on",
                "1999-01-01",
            ],
            "уже наступила",
        ),
        (&["run", FILE], "не указано: --days"),
        (
            &["new", "--scenario", "нет такой папки", "--out", "a"],
            "нет такой папки",
        ),
    ];
    for (args, expected) in cases {
        let error = fails(at, args);
        assert!(error.contains(expected), "{args:?}: {error}");
    }
}
