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

#[test]
fn borders_that_do_not_meet_are_reported() {
    let folder = tempfile::tempdir().unwrap();
    let at = folder.path();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/scenarios/two-banks");
    std::fs::create_dir(at.join("карта")).unwrap();
    for entry in std::fs::read_dir(source).unwrap() {
        let path = entry.unwrap().path();
        std::fs::copy(&path, at.join("карта").join(path.file_name().unwrap())).unwrap();
    }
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
