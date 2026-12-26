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

/// `head` закрывает вывод, не дочитав до конца. Для программы это не ошибка, а посчитанное остаётся
/// в файле.
#[test]
fn a_closed_output_is_not_an_error() {
    let (folder, scenario) = world();
    let at = folder.path();
    let new = ["new", "--scenario", &scenario, "--out", FILE];
    let run = ["run", FILE, "--days", "3"];
    for args in [&["--help"][..], &new, &run, &["inspect", FILE]] {
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        let mut command = Command::new(env!("CARGO_BIN_EXE_linefront"));
        let output = command.current_dir(at).args(args).stdout(writer).output();
        let output = output.unwrap();
        let errors = String::from_utf8(output.stderr).unwrap();
        assert!(output.status.success(), "{args:?}: {errors}");
        assert!(!errors.contains("panicked"), "{args:?}: {errors}");
    }
    ok(at, &["verify", FILE, "--replay"]);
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
    let why = "Линия стоит на месте, двигать её пока нечему";
    let text = ok(at, &["new", "--scenario", "карта", "--out", "мир"]);
    assert!(text.contains(why), "{text}");
    ok(at, &["run", "мир", "--days", "5"]);
    let text = ok(at, &["front", "мир", "--since", "2000-01-01"]);
    assert!(text.contains(why), "{text}");
    assert!(text.contains("контроль не менялся"), "{text}");
    let text = ok(at, &["inspect", "мир"]);
    assert!(text.contains("Карта: 256 × 192 км"), "{text}");
}

fn banks(at: &Path) {
    let scenario = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/scenarios/two-banks");
    ok(
        at,
        &[
            "new",
            "--scenario",
            scenario.to_str().unwrap(),
            "--out",
            "мир",
        ],
    );
}

/// Строка таблицы, в которой названо подразделение, без лишних пробелов.
fn line_of(text: &str, name: &str) -> String {
    let line = text.lines().find(|line| line.contains(name));
    let line = line.unwrap_or_else(|| panic!("нет строки «{name}»:\n{text}"));
    line.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 33-й полк переподчиняют 1 марта: до этого дня он в 1-й дивизии, после — в 3-й.
#[test]
fn forces_on_any_date() {
    let folder = tempfile::tempdir().unwrap();
    let at = folder.path();
    banks(at);
    ok(at, &["run", "мир", "--days", "70"]);
    let commander = |date: &str| {
        let text = ok(at, &["forces", "мир", "--unit", "east.r33", "--date", date]);
        line_of(&text, "Командует:")
    };
    assert_eq!(commander("2000-02-29"), "Командует: 1-я стрелковая дивизия");
    assert_eq!(commander("2000-03-01"), "Командует: 3-я стрелковая дивизия");

    // Дерево на ту же дату: полк стоит под своей дивизией, а не под чужой.
    let under = |date: &str| {
        let text = ok(at, &["forces", "мир", "--state", "east", "--date", date]);
        assert!(text.contains(&format!("Войска на {date}")), "{text}");
        assert!(!text.contains("west."), "{text}");
        let mut names = text
            .lines()
            .rev()
            .skip_while(|line| !line.contains("east.r33"));
        let division = names.find(|line| line.contains("дивизия")).unwrap();
        division.split_whitespace().last().unwrap().to_owned()
    };
    assert_eq!(under("2000-02-29"), "east.d1");
    assert_eq!(under("2000-03-01"), "east.d3");

    let text = ok(at, &["forces", "мир"]);
    assert!(
        text.contains("west.hq") && text.contains("east.hq"),
        "{text}"
    );
    let text = ok(at, &["inspect", "мир"]);
    assert!(
        text.contains("Западная республика: подразделений 11"),
        "{text}"
    );
    // Счета подразделений сюда не попадают, на них есть отдельная команда.
    assert!(
        !text.contains("11-я механизированная бригада, Танки"),
        "{text}"
    );
}

#[test]
fn mistakes_about_forces_are_explained() {
    let (folder, scenario) = world();
    let at = folder.path();
    ok(at, &["new", "--scenario", &scenario, "--out", FILE]);
    assert!(fails(at, &["forces", FILE]).contains("в этом мире нет войск"));
    let text = fails(at, &["explain", FILE, "--subject", "unit:west.b11"]);
    assert!(text.contains("в этом мире нет войск"), "{text}");
    let text = ok(at, &["inspect", FILE]);
    assert!(text.contains("Войск в этом мире нет"), "{text}");

    banks(at);
    let text = fails(at, &["forces", "мир", "--unit", "west.b1"]);
    assert!(
        text.contains("неизвестный ключ подразделения «west.b1»"),
        "{text}"
    );
    assert!(text.contains("возможно, «west.b1"), "{text}");
    let text = fails(at, &["forces", "мир", "--state", "wst"]);
    assert!(
        text.contains("неизвестный ключ страны «wst», возможно, «west»"),
        "{text}"
    );
    let text = fails(at, &["forces", "мир", "--date", "2001-01-01"]);
    assert!(text.contains("за 2001-01-01 данных нет"), "{text}");
    let text = fails(
        at,
        &["forces", "мир", "--state", "west", "--unit", "west.b11"],
    );
    assert!(text.contains("нельзя указать вместе"), "{text}");
    let text = fails(at, &["explain", "мир", "--subject", "unit:west.b11"]);
    assert!(text.contains("ещё не посчитан"), "{text}");
}

/// Ввоз топлива прекращён 1 февраля. Через полгода программа ведёт от готовности бригады
/// к этому решению.
#[test]
fn explain_unit_reaches_the_cause() {
    let folder = tempfile::tempdir().unwrap();
    let at = folder.path();
    banks(at);
    ok(
        at,
        &[
            "input",
            "мир",
            "--flow",
            "goods:west.fuel",
            "--amount",
            "0",
            "--on",
            "2000-02-01",
        ],
    );
    ok(at, &["run", "мир", "--days", "120"]);
    let text = ok(at, &["explain", "мир", "--subject", "unit:west.b11"]);
    let steps = [
        "11-я механизированная бригада: готовность упала с",
        "больше всего из-за перебоев в снабжении: Топливо",
        "не хватало: Топливо",
        "нехватка на счёте «11-я механизированная бригада», Топливо",
        "нехватка на счёте «1-й корпус», Топливо",
        "нехватка на счёте «Командование войск Запада», Топливо",
        "прекращён поток «Топливо войскам Запада»",
        "действие игрока от 2000-01-01: «Топливо войскам Запада», остановить с 2000-02-01",
    ];
    let mut rest = text.as_str();
    for step in steps {
        let at = rest
            .find(step)
            .unwrap_or_else(|| panic!("нет «{step}»:\n{text}"));
        rest = &rest[at..];
    }
    let text = ok(at, &["forces", "мир", "--unit", "west.b11"]);
    assert!(text.contains("больше всего мешает: снабжение"), "{text}");
    assert_eq!(
        line_of(&text, "Топливо"),
        "Топливо 0 т при нынешнем расходе хватит на дней: 0"
    );
    // Другой стороны это не касается.
    let text = ok(at, &["forces", "мир", "--unit", "east.r11"]);
    let forecast = "В покое и при нынешнем снабжении она поднимется до";
    assert!(text.contains(forecast), "{text}");
    let text = ok(at, &["explain", "мир", "--subject", "unit:east.r11"]);
    assert!(text.contains("всего хватало"), "{text}");
    assert!(!text.contains("Почему не хватало снабжения"), "{text}");
}

/// Каждое распоряжение рассказано до конца: кто приказал, что ответили, что привезли и чем
/// кончилось. Распоряжения отданы в первый же день, пока штабы ещё не взялись за дело сами.
/// Мир, созданный до штабов, не должен выглядеть как мир, где просто ничего не приказали.
#[test]
fn a_world_without_headquarters_says_so() {
    let folder = map_to_edit();
    let at = folder.path();
    let main = at.join("карта/scenario.toml");
    let text = std::fs::read_to_string(&main).unwrap();
    let from = text.find("[forces.command]").unwrap();
    let until = from + text[from..].find("[[").unwrap();
    std::fs::write(&main, [&text[..from], &text[until..]].concat()).unwrap();
    ok(at, &["new", "--scenario", "карта", "--out", "мир"]);
    let text = ok(at, &["orders", "мир"]);
    assert!(text.contains("В этом мире штабы не приказывают"), "{text}");
}

#[test]
fn orders_tell_the_story() {
    let folder = map_to_edit();
    let at = folder.path();
    let rows = "date,issuer,recipient,order,target,until,items,name,kind,establishment,origin\n\
                2000-01-02,west.hq,west.b23,replenish,,,contract 500; tank 5,,,,\n\
                2000-01-02,west.hq,west.c2,replenish,,,contract 5000,,,,\n\
                2000-01-02,west.hq,west.b13,restore,,,,,,,\n\
                2000-01-02,east.hq,east.a2,form,east.r34,,,34-й полк,regiment,east.tank,east.r31\n\
                2000-01-02,east.hq,east.r31,hand_over,east.r34,,sergeant 210; contract 750,,,,\n";
    std::fs::write(at.join("карта/forces_orders.csv"), rows).unwrap();
    let main = at.join("карта/scenario.toml");
    let text = std::fs::read_to_string(&main).unwrap();
    let source = "\n[[table]]\nfile = \"forces_orders.csv\"\nsource = \"тест\"\n\
                  as_of = \"2026-12-26\"\nlicense = \"тест\"\nconfidence = \"assumption\"\n";
    std::fs::write(&main, text + source).unwrap();
    ok(at, &["new", "--scenario", "карта", "--out", "мир"]);
    let text = ok(at, &["orders", "мир"]);
    assert!(text.contains("Распоряжений за это время не было"), "{text}");
    ok(at, &["run", "мир", "--days", "50"]);

    // Рассказ об одном распоряжении: от строки с датой до пустой строки.
    let story = |args: &[&str], head: &str| {
        let text = ok(at, args);
        let start = text.find(head);
        let start = start.unwrap_or_else(|| panic!("нет «{head}»:\n{text}"));
        let story = text[start..].split("\n\n").next().unwrap().to_owned();
        let lines = story.lines().map(|line| line.trim().to_owned());
        lines.collect::<Vec<_>>()
    };
    let all = ["orders", "мир", "--since", "2000-01-01"];
    let found = story(
        &all,
        "2000-01-02  Командование войск Запада → 23-я механизированная бригада",
    );
    let expected = [
        "принять пополнение: Солдаты по контракту 500, Танки 5",
        "Почему: так задано сценарием",
        "2000-01-03: принято",
        "2000-01-08: приехало:",
    ];
    assert_eq!(found.len(), 5, "{found:?}");
    for (line, start) in found[1..].iter().zip(expected) {
        assert!(line.starts_with(start), "{line}");
    }
    assert!(found[4].ends_with("исполнено"), "{found:?}");
    let found = story(&all, "2000-01-02  Командование войск Запада → 2-й корпус");
    assert!(found[4].ends_with("исполнено частично"), "{found:?}");
    let refused = "2000-01-02  Командование войск Запада → 13-я танковая бригада";
    let found = story(&all, refused);
    assert_eq!(found[3], "2000-01-03: отказ, силы уже восстановлены");
    let found = story(
        &all,
        "2000-01-02  Приграничный округ → 31-й стрелковый полк",
    );
    assert!(
        found
            .iter()
            .any(|line| line.contains("лишнее едет в «31-й стрелковый полк»")),
        "{found:?}"
    );

    // Свои решения штабы объясняют сводкой, а рядом стоит правда.
    let text = ok(at, &all);
    assert!(text.contains(" по сводке за 2000-"), "{text}");
    assert!(text.contains("на самом деле накануне было"), "{text}");
    // Без даты показан только конец списка, и это сказано.
    let text = ok(at, &["orders", "мир"]);
    assert!(text.contains("Показаны последние 20"), "{text}");
    let only = ok(
        at,
        &[
            "orders",
            "мир",
            "--unit",
            "west.b13",
            "--since",
            "2000-01-01",
        ],
    );
    assert!(
        only.contains("13-я танковая бригада") && !only.contains("полк"),
        "{only}"
    );

    // Подразделение, которого в сценарии не было, знают все команды.
    let text = ok(at, &["forces", "мир", "--unit", "east.r34"]);
    assert!(
        text.contains("34-й полк (east.r34), Восточный союз"),
        "{text}"
    );
    let text = ok(
        at,
        &["explain", "мир", "--subject", "people:east.r34/contract"],
    );
    let steps = [
        "Солдаты по контракту, 34-й полк: 0 →",
        "привезли по распоряжениям",
        "в «34-й полк» из «31-й стрелковый полк» приехало",
        "распоряжение штаба «Приграничный округ» подразделению «31-й стрелковый полк»",
        "└ так задано сценарием",
    ];
    let mut rest = text.as_str();
    for step in steps {
        let at = rest.find(step);
        rest = &rest[at.unwrap_or_else(|| panic!("нет «{step}»:\n{text}"))..];
    }
    let text = ok(at, &["explain", "мир", "--subject", "unit:west.b23"]);
    let line =
        "2000-01-02: «Командование войск Запада» приказывает «23-я механизированная бригада»";
    assert!(text.contains(line), "{text}");
    let text = fails(at, &["orders", "мир", "--unit", "west.b2"]);
    assert!(text.contains("неизвестный ключ подразделения"), "{text}");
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
