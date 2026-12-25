use lf_core::history::combined_hash;
use lf_sim::Simulation;
use lf_sim::scenario::{Confidence, Scenario};
use std::collections::BTreeMap;
use std::path::Path;

type Files = BTreeMap<String, String>;

fn sample() -> Files {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/scenarios/core-ledger");
    std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_str().unwrap().to_owned();
            (name, std::fs::read_to_string(path).unwrap())
        })
        .collect()
}

/// Меняет один файл образца и возвращает текст ошибки.
fn broken(file: &str, from: &str, to: &str) -> String {
    let mut files = sample();
    let text = files.get_mut(file).unwrap();
    assert!(text.contains(from), "в {file} нет «{from}»");
    *text = text.replacen(from, to, 1);
    Scenario::from_files(&files).unwrap_err().to_string()
}

#[test]
fn sample_loads_with_provenance() {
    let scenario = Scenario::from_files(&sample()).unwrap();
    assert_eq!(scenario.goods.flows.len(), 9);
    assert_eq!(scenario.provenance.len(), 9);
    assert!(
        scenario
            .provenance
            .iter()
            .all(|p| p.confidence == Confidence::Assumption)
    );
}

#[test]
fn bom_and_windows_line_ends_change_nothing() {
    let expected = Scenario::from_files(&sample()).unwrap();
    let files: Files = sample()
        .into_iter()
        .map(|(name, text)| (name, format!("\u{feff}{}", text.replace('\n', "\r\n"))))
        .collect();
    assert_eq!(Scenario::from_files(&files).unwrap(), expected);
}

#[test]
fn errors_name_file_line_and_remedy() {
    let cases = [
        (
            broken(
                "goods_flows.csv",
                "depot.north,city.a,fuel,30",
                "depot.nort,city.a,fuel,30",
            ),
            ["goods_flows.csv, строка 3", "возможно, «depot.north»"],
        ),
        (
            broken("goods_opening.csv", "1200", "1200.0005"),
            ["goods_opening.csv, строка 2", "не более 3 знаков"],
        ),
        (
            broken("goods_accounts.csv", "city.b,", "city.a,"),
            ["goods_accounts.csv, строка 5", "уже описан в строке 4"],
        ),
        (
            broken("goods_accounts.csv", "key,name,kind", "key,title,kind"),
            ["goods_accounts.csv", "неизвестный столбец «title»"],
        ),
        (
            broken("goods_accounts.csv", "key,name,kind", "key;name;kind"),
            ["goods_accounts.csv", "разделители — запятые"],
        ),
        (
            broken("goods_accounts.csv", "Город А,internal", "Город А"),
            ["goods_accounts.csv, строка 4", "2 значений, а столбцов 3"],
        ),
        (
            broken("goods_flows.csv", "2000-03-12", "12.03.2000"),
            ["goods_flows.csv, строка 2", "ГГГГ-ММ-ДД"],
        ),
        (
            broken("goods_flows.csv", "0.1,thousand,city.a", "0.1,thousand,"),
            ["goods_flows.csv, строка 5", "«people»"],
        ),
        (
            broken("goods_opening.csv", "300", "-300"),
            ["goods_opening.csv, строка 3", "отрицательным"],
        ),
        (
            broken("money_opening.csv", "-9000000000", "-9000000001"),
            ["деньги", "должна быть нулевой"],
        ),
        (
            broken(
                "scenario.toml",
                "file = \"goods_flows.csv\"",
                "file = \"goods_flow.csv\"",
            ),
            ["goods_flows.csv", "не указано происхождение"],
        ),
        (
            broken(
                "scenario.toml",
                "source = \"придумано для проверки ядра\"",
                "source = \"\"",
            ),
            ["scenario.toml", "поле «source» пусто"],
        ),
        (
            broken(
                "scenario.toml",
                "confidence = \"assumption\"",
                "confidence = \"maybe\"",
            ),
            ["scenario.toml", "maybe"],
        ),
    ];
    for (message, parts) in cases {
        for part in parts {
            assert!(message.contains(part), "нет «{part}» в: {message}");
        }
    }
}

#[test]
fn missing_and_extra_files_are_reported() {
    let mut files = sample();
    files.remove("people_flows.csv");
    let error = Scenario::from_files(&files).unwrap_err().to_string();
    assert!(error.contains("people_flows.csv: таблица описана, но файла нет"));

    let mut files = sample();
    files.insert("goods_flows (1).csv".to_owned(), String::new());
    let error = Scenario::from_files(&files).unwrap_err().to_string();
    assert!(error.contains("goods_flows (1).csv: лишний файл"));

    let error = Scenario::from_files(&Files::new()).unwrap_err().to_string();
    assert!(error.contains("scenario.toml: файл не найден"));
}

/// Эталон общий для всех платформ: если Linux и Windows считают мир по-разному, тест упадёт.
/// Менять его можно только вместе с изменением механики, см. docs/TESTING.md, раздел 4.
#[test]
fn year_hash_is_the_same_on_every_platform() {
    let scenario = Scenario::from_files(&sample()).unwrap();
    let mut sim = Simulation::new(&scenario, 42).unwrap();
    let last = (0..365).map(|_| sim.step().unwrap()).last().unwrap();
    assert_eq!(last.date.to_string(), "2000-12-31");
    let hash: String = combined_hash(&last.hashes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    assert_eq!(
        hash,
        "006a9595554a69f77be4df0633c4616bdc338aec1706a3da4f99995faaadaf6e"
    );
}
