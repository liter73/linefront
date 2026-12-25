use lf_analytics::{CauseNode, Node, explain};
use lf_cli::session::{Session, read_scenario_folder};
use lf_core::book::BookKind;
use lf_core::date::SimDate;
use lf_core::history::SeriesKey;
use lf_core::journal::{EventKind, HoldingRef};
use lf_sim::scenario::Files;
use lf_sim::{InputAction, Simulation};
use std::path::{Path, PathBuf};

fn sample() -> Files {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/scenarios/core-ledger");
    read_scenario_folder(&folder).unwrap()
}

fn temp() -> (tempfile::TempDir, PathBuf) {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("мир.linefront");
    (folder, path)
}

fn day(text: &str) -> SimDate {
    SimDate::parse(text).unwrap()
}

/// Мир из счетов world, a, b и заданных строк таблицы потоков.
fn small(flows: &str) -> Files {
    let table = |file: &str| {
        format!(
            "[[table]]\nfile = \"{file}\"\nsource = \"тест\"\nas_of = \"-\"\nlicense = \"-\"\n\
             confidence = \"assumption\"\n"
        )
    };
    let main = format!(
        "key = \"t\"\nname = \"t\"\nstart = \"2000-01-01\"\n\
         [[good]]\nkey = \"x\"\nname = \"Груз\"\nunit = \"т\"\n{}{}{}",
        table("goods_accounts.csv"),
        table("goods_opening.csv"),
        table("goods_flows.csv")
    );
    let accounts = "key,name,kind\nworld,Мир,boundary\na,A,internal\nb,B,internal\n";
    let header = "key,name,from,to,asset,amount,per,people,starts,stops,priority,jitter\n";
    [
        ("scenario.toml", main),
        ("goods_accounts.csv", accounts.to_owned()),
        (
            "goods_opening.csv",
            "account,asset,amount\na,x,10\n".to_owned(),
        ),
        ("goods_flows.csv", format!("{header}{flows}")),
    ]
    .into_iter()
    .map(|(name, text)| (name.to_owned(), text.into_bytes()))
    .collect()
}

fn goods(account: u32) -> HoldingRef {
    HoldingRef {
        book: BookKind::Goods,
        account,
        asset: 0,
    }
}

fn stop_import(date: &str) -> InputAction {
    InputAction::ChangeFlow {
        flow: Simulation::flow_ref(BookKind::Goods, 0),
        amount: 0,
        effective: day(date),
    }
}

#[test]
fn hundred_days_equal_two_halves_with_reopening() {
    let (_a, whole_path) = temp();
    let (_b, split_path) = temp();
    let mut whole = Session::create(&whole_path, &sample(), 7, false).unwrap();
    whole.advance(100, |_| {}).unwrap();
    let mut split = Session::create(&split_path, &sample(), 7, false).unwrap();
    split.advance(50, |_| {}).unwrap();
    drop(split);
    let mut split = Session::open(&split_path).unwrap();
    split.advance(50, |_| {}).unwrap();

    assert_eq!(whole.sim.hashes(), split.sim.hashes());
    assert_eq!(whole.sim.row(), split.sim.row());
    let (from, to) = (whole.scenario.start, whole.file.date());
    let keys: Vec<SeriesKey> = whole.sim.series();
    for key in keys {
        assert_eq!(
            whole.file.series(key, from, to).unwrap(),
            split.file.series(key, from, to).unwrap()
        );
    }
    for offset in 0..=100 {
        let date = from.add_days(offset);
        assert_eq!(
            whole.file.day_hashes(date).unwrap(),
            split.file.day_hashes(date).unwrap()
        );
    }
}

#[test]
fn replay_repeats_player_input_and_reports_the_day_of_difference() {
    let (_folder, path) = temp();
    let mut session = Session::create(&path, &sample(), 7, false).unwrap();
    session.advance(20, |_| {}).unwrap();
    session.queue(stop_import("2000-02-01")).unwrap();
    drop(session);
    let mut session = Session::open(&path).unwrap();
    assert_eq!(session.sim.inputs().len(), 1);
    session.advance(40, |_| {}).unwrap();
    session.file.check().unwrap();
    let report = session.replay().unwrap();
    assert_eq!((report.days, report.mismatch), (60, None));
    drop(session);

    let date = day("2000-02-10");
    let sql = format!(
        "UPDATE day_hash SET hash = zeroblob(32) WHERE section = 'goods' AND day = {}",
        date.days()
    );
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute(&sql, [])
        .unwrap();
    let report = Session::open(&path).unwrap().replay().unwrap();
    assert_eq!(report.mismatch, Some((date, vec!["goods".to_owned()])));
}

fn explained(session: &Session, account: u32, from: &str, to: &str) -> lf_analytics::Explanation {
    let found = explain(
        &session.file,
        &session.scenario,
        goods(account),
        day(from),
        day(to),
    )
    .unwrap();
    let sum: i64 = found.parts.iter().map(|part| part.change).sum();
    assert_eq!(found.closing - found.opening, sum);
    found
}

/// Виды узлов вдоль первой ветки.
fn first_branch(mut causes: &[CauseNode]) -> Vec<&'static str> {
    let mut path = Vec::new();
    while let Some(next) = causes.first() {
        path.push(match &next.node {
            Node::Event(event) if event.kind == EventKind::FlowStopped => "остановка",
            Node::Event(_) => "событие",
            Node::Episode(episode) => match episode.subject {
                lf_core::journal::Subject::Holding(_) => "дефицит",
                lf_core::journal::Subject::Flow(_) => "недопоставка",
                _ => "другое",
            },
            Node::Speed(_) => "давление",
            Node::Input(_) => "игрок",
            Node::Initial => "сценарий",
            Node::Repeated => "повтор",
            Node::Deeper => "глубже",
        });
        causes = &next.causes;
    }
    path
}

const CHAIN: &str = "import,Ввоз,world,a,x,5,day,,,2000-01-10,,\n\
                     supply,Поставка,a,b,x,5,day,,,,,\n\
                     eat,Расход,b,,x,5,day,,,,,\n";

#[test]
fn deficit_is_explained_down_to_stopped_import() {
    let (_folder, path) = temp();
    let mut session = Session::create(&path, &small(CHAIN), 1, false).unwrap();
    session.advance(30, |_| {}).unwrap();
    let found = explained(&session, 2, "2000-01-05", "2000-01-20");
    let expected = [
        "дефицит",
        "недопоставка",
        "дефицит",
        "остановка",
        "сценарий",
    ];
    assert_eq!(first_branch(&found.causes), expected);
    let text = lf_cli::render::explanation(&session.scenario, &[], &found);
    assert!(text.contains("└ так задано сценарием"), "{text}");
}

/// Событий не было, значит, программа не знает виновника и не должна его придумывать.
#[test]
fn deficit_without_events_is_called_an_imbalance() {
    let (_folder, path) = temp();
    let flows = "import,Ввоз,world,a,x,5,day,,,,,\neat,Расход,a,,x,8,day,,,,,\n";
    let mut session = Session::create(&path, &small(flows), 1, false).unwrap();
    session.advance(20, |_| {}).unwrap();
    let found = explained(&session, 1, "2000-01-01", "2000-01-20");
    let text = lf_cli::render::explanation(&session.scenario, &[], &found);
    assert!(text.contains("расход больше поступления"), "{text}");
    assert!(!text.contains("так задано сценарием"), "{text}");
}

#[test]
fn deficit_after_player_decision_names_the_player() {
    let (_folder, path) = temp();
    let flows = CHAIN.replace("2000-01-10", "");
    let mut session = Session::create(&path, &small(&flows), 1, false).unwrap();
    session.advance(2, |_| {}).unwrap();
    session.queue(stop_import("2000-01-10")).unwrap();
    session.advance(20, |_| {}).unwrap();
    let found = explained(&session, 1, "2000-01-01", "2000-01-20");
    assert_eq!(
        first_branch(&found.causes),
        ["дефицит", "остановка", "игрок"]
    );
}

/// Период, в котором ввоз уже давно остановлен: причина всё равно названа.
#[test]
fn earlier_stop_explains_later_period() {
    let (_folder, path) = temp();
    let flows = "import,Ввоз,world,a,x,5,day,,,2000-01-03,,\n";
    let mut session = Session::create(&path, &small(flows), 1, false).unwrap();
    session.advance(60, |_| {}).unwrap();
    let found = explained(&session, 1, "2000-02-01", "2000-02-10");
    assert_eq!(found.opening, found.closing);
    assert!(found.parts.is_empty());
    assert_eq!(first_branch(&found.causes), ["остановка", "сценарий"]);
}

#[test]
fn circular_flows_have_finite_explanation() {
    let (_folder, path) = temp();
    let flows = "ab,Туда,a,b,x,8,day,,,,,\n\
                 ba,Обратно,b,a,x,8,day,,,,,\n\
                 leak,Утечка,a,,x,3,day,,,,,\n";
    let mut session = Session::create(&path, &small(flows), 1, false).unwrap();
    session.advance(40, |_| {}).unwrap();
    let found = explained(&session, 1, "2000-01-01", "2000-02-10");
    let text = lf_cli::render::explanation(&session.scenario, &[], &found);
    assert!(text.lines().count() < 30, "{text}");
    assert!(text.contains("уже показана выше"), "{text}");
}

#[test]
fn quiet_period_and_missing_period_are_told_apart() {
    let (_folder, path) = temp();
    let mut session = Session::create(&path, &small(""), 1, false).unwrap();
    session.advance(5, |_| {}).unwrap();
    let to = day("2000-01-06");
    // Счёт без единого потока: ряд есть, потому что задан начальный остаток.
    let found = explain(
        &session.file,
        &session.scenario,
        goods(1),
        session.scenario.start,
        to,
    );
    let text = lf_cli::render::explanation(&session.scenario, &[], &found.unwrap());
    assert!(text.contains("без изменений"), "{text}");
    let later = explain(
        &session.file,
        &session.scenario,
        goods(1),
        day("2001-01-01"),
        day("2001-02-01"),
    );
    let error = later.unwrap_err().to_string();
    assert!(
        error.contains("данных нет") && error.contains("2000-01-06"),
        "{error}"
    );
}

#[test]
fn world_without_series_still_runs() {
    let (_folder, path) = temp();
    let mut files = small("");
    files.insert(
        "goods_opening.csv".to_owned(),
        b"account,asset,amount\n".to_vec(),
    );
    Session::create(&path, &files, 1, false)
        .unwrap()
        .advance(40, |_| {})
        .unwrap();
    let mut session = Session::open(&path).unwrap();
    session.advance(0, |_| {}).unwrap();
    session.advance(1, |_| {}).unwrap();
    assert_eq!(session.replay().unwrap().mismatch, None);
}

/// Файл создан программой этапа 1 командами `new --seed 7` и `run --days 100`.
#[test]
fn a_stage_1_file_opens_and_goes_on() {
    let (_folder, path) = temp();
    let old = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/stage-1.linefront");
    std::fs::copy(old, &path).unwrap();
    let mut session = Session::open(&path).unwrap();
    assert_eq!(session.sim.date(), day("2000-04-10"));
    assert!(session.scenario.world.is_none());
    session.advance(30, |_| {}).unwrap();
    // Пять снимков было, добавились конец блока истории и последний день.
    assert_eq!(session.file.check().unwrap(), 7);

    let (_other, fresh_path) = temp();
    let mut fresh = Session::create(&fresh_path, &sample(), 7, false).unwrap();
    fresh.advance(130, |_| {}).unwrap();
    assert_eq!(session.sim.hashes(), fresh.sim.hashes());
}
