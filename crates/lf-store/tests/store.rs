use lf_core::book::BookKind;
use lf_core::date::SimDate;
use lf_core::geo::{GeoPoint, Theatre};
use lf_core::history::{DayRecord, Hash, Metric, Section, SeriesKey};
use lf_core::id::{EpisodeId, EventId, FlowId};
use lf_core::journal::{
    CauseLink, CauseRef, CauseRole, Episode, EpisodeKind, Event, EventKind, FlowRef, Subject,
};
use lf_core::phase::Phase;
use lf_core::picture::Picture;
use lf_store::{Migrations, NewSave, SaveFile, Snapshot, StoreError};
use std::path::{Path, PathBuf};

const SERIES: usize = 300;

fn start() -> SimDate {
    SimDate::parse("1999-12-20").unwrap()
}

fn subject(index: u32) -> Subject {
    Subject::Flow(FlowRef {
        book: BookKind::Goods,
        flow: FlowId(index),
    })
}

fn key(index: usize) -> SeriesKey {
    SeriesKey {
        subject: subject(index as u32),
        metric: Metric::Done,
    }
}

fn value(date: SimDate, index: usize) -> i64 {
    let day = i64::from(date.days() - start().days());
    let index = index as i64;
    day * index * if index % 2 == 0 { 1_000_003 } else { -7 }
}

fn row(date: SimDate) -> Vec<i64> {
    (0..SERIES).map(|index| value(date, index)).collect()
}

fn section(date: SimDate) -> Section {
    Section {
        name: "world".to_owned(),
        version: 1,
        bytes: date.to_string().into_bytes(),
    }
}

fn hashes(date: SimDate) -> Vec<(String, Hash)> {
    let hash = *blake3::hash(&section(date).bytes).as_bytes();
    vec![("world".to_owned(), hash)]
}

/// Граница на карте из двух блоков, которая два дня из трёх сдвигается на ряд клеток.
fn picture(date: SimDate) -> Picture {
    let theatre = Theatre {
        center: GeoPoint::from_degrees(0.0, 0.0).unwrap(),
        tiles_x: 1,
        tiles_y: 2,
    };
    let day = date.days() - start().days();
    let line = (day - day / 3) as usize;
    let value = |index: usize| match index {
        ..50 => None,
        _ if index / 64 < line => Some(1.0),
        _ => Some(-0.5),
    };
    let bytes = (0..theatre.cells()).map(|index| Picture::byte(value(index)));
    Picture::new(theatre, bytes.collect())
}

fn record(date: SimDate) -> DayRecord {
    DayRecord {
        date,
        hashes: hashes(date),
        events: Vec::new(),
        closed: Vec::new(),
        row: row(date),
        added: Vec::new(),
        frame: Some(picture(date.add_days(-1)).changes(&picture(date))),
    }
}

fn create(path: &Path, replace: bool) -> Result<SaveFile, StoreError> {
    let keys: Vec<SeriesKey> = (0..SERIES).map(key).collect();
    let new = NewSave {
        scenario: &Section {
            name: "scenario".to_owned(),
            version: 1,
            bytes: b"scenario".to_vec(),
        },
        seed: u64::MAX,
        snapshot: Snapshot {
            date: start(),
            sections: &[section(start())],
            open_episodes: Vec::new(),
        },
        series: &keys,
        row: &row(start()),
        hashes: &hashes(start()),
        picture: Some(&picture(start())),
    };
    SaveFile::create(path, &new, replace)
}

fn advance(file: &mut SaveFile, days: i32) {
    let mut date = file.date();
    for _ in 0..days {
        date = date.next();
        file.push_day(&record(date)).unwrap();
    }
    save(file, date, Vec::new());
}

fn save(file: &mut SaveFile, date: SimDate, open_episodes: Vec<&Episode>) {
    file.checkpoint(&Snapshot {
        date,
        sections: &[section(date)],
        open_episodes,
    })
    .unwrap();
}

fn plain() -> Migrations {
    Migrations::default()
        .with("world", &[])
        .with("scenario", &[])
}

fn temp() -> (tempfile::TempDir, PathBuf) {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("мой мир.linefront");
    (folder, path)
}

fn assert_series(file: &SaveFile, index: usize, from: SimDate, to: SimDate) {
    let values = file.series(key(index), from, to).unwrap();
    let expected: Vec<(SimDate, i64)> = (from.days()..=to.days())
        .map(SimDate::from_days)
        .map(|date| (date, value(date, index)))
        .collect();
    assert_eq!(values, expected);
}

#[test]
fn series_survive_reopening_inside_a_block() {
    let (_folder, path) = temp();
    drop(create(&path, false).unwrap());
    for days in [1, 13, 45, 7, 34] {
        advance(&mut SaveFile::open(&path).unwrap(), days);
    }
    let file = SaveFile::open(&path).unwrap();
    let end = start().add_days(100);
    assert_eq!(file.date(), end);
    assert_eq!(file.seed().unwrap(), u64::MAX);
    for index in [0, 1, 255, 256, 299] {
        assert_series(&file, index, start(), end);
        assert_series(&file, index, start().add_days(40), start().add_days(41));
    }
    assert!(file.series(key(300), start(), end).unwrap().is_empty());
    for offset in 0..=100 {
        let date = start().add_days(offset);
        assert_eq!(file.picture(date).unwrap(), Some(picture(date)), "{date}");
    }
    for date in [start().add_days(-1), end.next()] {
        assert_eq!(file.picture(date).unwrap(), None);
    }
    // Контрольные состояния: начальное и последнее. Четыре записи между ними пришлись на середину
    // блоков истории и больше не нужны.
    assert_eq!(file.check().unwrap(), 2);
}

/// Ряды, которые появились на 17-й и на 35-й день: сколько их стало всего.
const GROWTH: [(i32, usize); 2] = [(17, SERIES + 5), (35, SERIES + 305)];

fn growing_record(date: SimDate) -> DayRecord {
    let day = date.days() - start().days();
    let count = |day: i32| {
        let grown = GROWTH.iter().rev().find(|(since, _)| *since <= day);
        grown.map_or(SERIES, |(_, count)| *count)
    };
    DayRecord {
        row: (0..count(day)).map(|index| value(date, index)).collect(),
        added: (count(day - 1)..count(day)).map(key).collect(),
        ..record(date)
    }
}

#[test]
fn series_can_start_later() {
    let (_folder, path) = temp();
    let mut file = create(&path, false).unwrap();
    // Файл закрывают и открывают посреди блока, до и после появления рядов.
    for days in [10, 9, 14, 3, 40] {
        let mut date = file.date();
        for _ in 0..days {
            date = date.next();
            file.push_day(&growing_record(date)).unwrap();
        }
        save(&mut file, date, Vec::new());
        drop(file);
        file = SaveFile::open(&path).unwrap();
    }
    let end = file.date();
    assert_eq!(end, start().add_days(76));
    let first_day = |index: usize| match index {
        ..SERIES => 0,
        _ if index < GROWTH[0].1 => GROWTH[0].0,
        _ => GROWTH[1].0,
    };
    for index in [0, 299, 300, 304, 305, 560, 561, 604] {
        assert_series(&file, index, start().add_days(first_day(index)), end);
        let all = file.series(key(index), start(), end).unwrap();
        assert_eq!(all[0].0, start().add_days(first_day(index)), "ряд {index}");
    }
    for day in [0, 16, 17, 34, 35, 76] {
        let date = start().add_days(day);
        let values = file.values((0..606).map(key), date).unwrap();
        for (index, found) in values.into_iter().enumerate() {
            let known = index < 605 && first_day(index) <= day;
            assert_eq!(found, known.then(|| value(date, index)), "{index} {day}");
        }
    }
    assert!(file.check().is_ok());
}

#[test]
fn days_after_last_checkpoint_are_not_half_written() {
    let (_folder, path) = temp();
    let mut file = create(&path, false).unwrap();
    advance(&mut file, 10);
    let saved = file.date();
    for offset in 1..50 {
        file.push_day(&record(saved.add_days(offset))).unwrap();
    }
    drop(file);
    let file = SaveFile::open(&path).unwrap();
    assert_eq!(file.date(), saved);
    assert_series(&file, 3, start(), saved);
    let beyond = file.series(key(3), saved.next(), saved.add_days(60));
    assert!(beyond.unwrap().is_empty());
    assert!(file.day_hashes(saved.next()).unwrap().is_empty());
    assert_eq!(file.picture(saved.next()).unwrap(), None);
}

#[test]
fn events_and_episodes_are_found_by_subject_and_period() {
    let (_folder, path) = temp();
    let mut file = create(&path, false).unwrap();
    let day = |offset| start().add_days(offset);
    let event = Event {
        id: EventId(0),
        date: day(2),
        phase: Phase::Open,
        kind: EventKind::FlowStopped,
        subject: subject(1),
        causes: vec![CauseLink {
            source: CauseRef::Initial,
            role: CauseRole::Trigger,
            weight: 9,
        }],
    };
    let open = Episode {
        id: EpisodeId(0),
        kind: EpisodeKind::FlowShortfall,
        subject: subject(1),
        opened: day(3),
        closed: None,
        integral: 10,
        causes: Vec::new(),
    };
    file.push_day(&record(day(1))).unwrap();
    file.push_day(&DayRecord {
        events: vec![event.clone()],
        ..record(day(2))
    })
    .unwrap();
    file.push_day(&record(day(3))).unwrap();
    save(&mut file, day(3), vec![&open]);
    assert_eq!(file.event(EventId(0)).unwrap(), Some(event.clone()));
    assert_eq!(file.event(EventId(1)).unwrap(), None);
    assert_eq!(file.open_episodes().unwrap(), std::slice::from_ref(&open));
    assert_eq!(file.events_of(subject(1), day(2), day(2)).unwrap(), [event]);
    assert!(
        file.events_of(subject(1), day(3), day(9))
            .unwrap()
            .is_empty()
    );
    assert!(
        file.events_of(subject(2), day(0), day(9))
            .unwrap()
            .is_empty()
    );

    // Эпизод закрылся на пятый день: последний день нехватки — четвёртый.
    let closed = Episode {
        closed: Some(day(5)),
        integral: 20,
        ..open
    };
    file.push_day(&record(day(4))).unwrap();
    file.push_day(&DayRecord {
        closed: vec![closed.clone()],
        ..record(day(5))
    })
    .unwrap();
    save(&mut file, day(5), Vec::new());
    assert!(file.open_episodes().unwrap().is_empty());
    let found = |from, to| file.episodes_of(subject(1), day(from), day(to)).unwrap();
    assert_eq!(found(4, 9), [closed]);
    assert!(found(5, 9).is_empty());
    assert!(found(0, 2).is_empty());
}

#[test]
fn old_section_is_upgraded_step_by_step() {
    let (_folder, path) = temp();
    let file = create(&path, false).unwrap();
    fn second(bytes: &[u8]) -> Result<Vec<u8>, String> {
        Ok([bytes, b"-v2"].concat())
    }
    fn third(bytes: &[u8]) -> Result<Vec<u8>, String> {
        Ok([bytes, b"-v3"].concat())
    }
    fn broken(_: &[u8]) -> Result<Vec<u8>, String> {
        Err("нет поля".to_owned())
    }
    let sections = |m: &Migrations| file.sections(m);
    let same = sections(&plain()).unwrap();
    assert_eq!(
        (same[0].version, &same[0].bytes[..]),
        (1, &b"1999-12-20"[..])
    );

    let newer = Migrations::default().with("world", &[second, third]);
    let upgraded = sections(&newer).unwrap();
    assert_eq!(upgraded[0].version, 3);
    assert_eq!(upgraded[0].bytes, b"1999-12-20-v2-v3");

    let failing = Migrations::default().with("world", &[second, broken]);
    let error = sections(&failing).unwrap_err();
    assert!(
        matches!(error, StoreError::Upgrade { from: 2, .. }),
        "{error}"
    );
}

#[test]
fn newer_section_is_refused() {
    let (_folder, path) = temp();
    drop(create(&path, false).unwrap());
    edit(&path, "UPDATE snapshot SET version = 7");
    let error = SaveFile::open(&path)
        .unwrap()
        .sections(&plain())
        .unwrap_err();
    let text = error.to_string();
    assert!(
        text.contains("версию 7") && text.contains("Обновите"),
        "{text}"
    );
}

fn edit(path: &Path, sql: &str) {
    rusqlite::Connection::open(path)
        .unwrap()
        .execute_batch(sql)
        .unwrap();
}

#[test]
fn unusable_files_are_told_apart() {
    let (folder, path) = temp();
    assert!(matches!(
        SaveFile::open(&path),
        Err(StoreError::NotFound(_))
    ));

    for (name, content) in [("empty", &b""[..]), ("text", &[b'x'; 5000][..])] {
        let other = folder.path().join(name);
        std::fs::write(&other, content).unwrap();
        assert!(matches!(
            SaveFile::open(&other),
            Err(StoreError::NotASave(_))
        ));
        // Чужой файл не затирается даже с разрешением на замену.
        assert!(matches!(create(&other, true), Err(StoreError::NotASave(_))));
        assert_eq!(std::fs::read(&other).unwrap(), content);
    }

    drop(create(&path, false).unwrap());
    edit(&path, "PRAGMA user_version = 9");
    assert!(matches!(
        SaveFile::open(&path),
        Err(StoreError::TooNew { found: 9, .. })
    ));
}

#[test]
fn damaged_snapshot_is_noticed() {
    let (_folder, path) = temp();
    drop(create(&path, false).unwrap());
    edit(&path, "UPDATE snapshot SET data = x'00112233'");
    let file = SaveFile::open(&path).unwrap();
    assert!(matches!(
        file.sections(&plain()),
        Err(StoreError::Corrupt(_))
    ));
    assert!(matches!(file.check(), Err(StoreError::Corrupt(_))));
}

/// Искажённая история не должна превращаться в неверные числа.
#[test]
fn damaged_history_is_noticed() {
    let (_folder, path) = temp();
    let mut file = create(&path, false).unwrap();
    advance(&mut file, 60);
    drop(file);
    let db = rusqlite::Connection::open(&path).unwrap();
    // Блок из середины: открытие файла его не читает.
    let whole = "grp = 1 AND start = 10950";
    let data: Vec<u8> = db
        .query_row(
            &format!("SELECT data FROM series_block WHERE {whole}"),
            [],
            |row| row.get(0),
        )
        .unwrap();
    let write = |bytes: &[u8]| {
        let sql = format!("UPDATE series_block SET data = ?1 WHERE {whole}");
        assert_eq!(db.execute(&sql, [bytes]).unwrap(), 1);
    };
    for place in (0..data.len()).step_by(data.len().div_ceil(40)) {
        let mut spoiled = data.clone();
        spoiled[place] ^= 4;
        write(&spoiled);
        let file = SaveFile::open(&path).unwrap();
        assert!(
            matches!(file.check(), Err(StoreError::Corrupt(_))),
            "байт {place} из {}",
            data.len()
        );
        let values = file.series(key(270), start(), file.date());
        assert!(matches!(values, Err(StoreError::Corrupt(_))));
    }
    write(&data);
    SaveFile::open(&path).unwrap().check().unwrap();

    for sql in [
        "INSERT INTO event VALUES (0, 10950, x'00', x'FF')",
        "DELETE FROM event; INSERT INTO episode VALUES (0, 10950, NULL, x'00', x'FF')",
    ] {
        db.execute_batch(sql).unwrap();
        let verdict = SaveFile::open(&path).unwrap().check();
        assert!(matches!(verdict, Err(StoreError::Corrupt(_))), "{sql}");
    }
}

/// Пропавший, испорченный или чужой день карты не должен превращаться в неверную линию.
#[test]
fn damaged_pictures_are_noticed() {
    let (_folder, path) = temp();
    let mut file = create(&path, false).unwrap();
    advance(&mut file, 40);
    drop(file);
    let whole = std::fs::read(&path).unwrap();
    // Мир начинается 20 декабря, полные картины записаны в первый день и на 5-й и 35-й дни.
    let day = |offset: i32| start().days() + offset;
    for (what, sql) in [
        (
            "нет дня",
            format!("DELETE FROM frame WHERE day = {}", day(37)),
        ),
        (
            "нет начала",
            format!("DELETE FROM frame WHERE day = {}", day(0)),
        ),
        (
            "нет конца",
            format!("DELETE FROM frame WHERE day = {}", day(40)),
        ),
        (
            "не читается",
            format!("UPDATE frame SET data = x'0011' WHERE day = {}", day(37)),
        ),
        (
            "чужие данные",
            format!(
                "UPDATE frame SET data = (SELECT data FROM frame WHERE day = {}) WHERE day = {}",
                day(35),
                day(37)
            ),
        ),
    ] {
        std::fs::write(&path, &whole).unwrap();
        edit(&path, &sql);
        let verdict = SaveFile::open(&path).and_then(|file| file.check());
        assert!(matches!(verdict, Err(StoreError::Corrupt(_))), "{what}");
    }
}

/// Первая версия формата не хранила картину карты.
#[test]
fn a_format_1_file_is_upgraded_once() {
    let (_folder, path) = temp();
    let mut file = create(&path, false).unwrap();
    advance(&mut file, 5);
    drop(file);
    edit(
        &path,
        "DROP TABLE frame; DELETE FROM meta WHERE key = 'theatre'; PRAGMA user_version = 1;",
    );
    let version = || -> u32 {
        let db = rusqlite::Connection::open(&path).unwrap();
        db.pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap()
    };
    // Просмотр файл не меняет.
    SaveFile::open(&path).unwrap().check().unwrap();
    assert_eq!(version(), 1);
    for days in [3, 40] {
        let mut file = SaveFile::open(&path).unwrap();
        assert_eq!(file.picture(start()).unwrap(), None);
        advance(&mut file, days);
        file.check().unwrap();
    }
    assert_eq!(version(), 3);
}

#[test]
fn full_block_is_written_once() {
    let (_folder, path) = temp();
    drop(create(&path, false).unwrap());
    edit(
        &path,
        "CREATE TABLE log (start INTEGER);
         CREATE TRIGGER t AFTER INSERT ON series_block
         BEGIN INSERT INTO log VALUES (new.start); END",
    );
    // Мир начинается за четыре дня до конца блока 10920.
    let mut file = SaveFile::open(&path).unwrap();
    advance(&mut file, 4);
    advance(&mut file, 1);
    drop(file);
    let count: i64 = rusqlite::Connection::open(&path)
        .unwrap()
        .query_row("SELECT count(*) FROM log WHERE start = 10920", [], |row| {
            row.get(0)
        })
        .unwrap();
    // Две группы рядов, каждая записана один раз.
    assert_eq!(count, 2);
}

#[test]
fn truncated_file_is_noticed() {
    let (_folder, path) = temp();
    let mut file = create(&path, false).unwrap();
    advance(&mut file, 60);
    drop(file);
    let bytes = std::fs::read(&path).unwrap();
    std::fs::write(&path, &bytes[..bytes.len() / 2]).unwrap();
    let result = SaveFile::open(&path).and_then(|file| file.check().map(|_| ()));
    assert!(matches!(result, Err(StoreError::Corrupt(_))), "{result:?}");
}

#[test]
fn existing_save_is_replaced_only_on_request() {
    let (folder, path) = temp();
    let mut file = create(&path, false).unwrap();
    advance(&mut file, 5);
    drop(file);
    assert!(matches!(create(&path, false), Err(StoreError::Exists(_))));
    assert_eq!(SaveFile::open(&path).unwrap().date(), start().add_days(5));
    assert_eq!(create(&path, true).unwrap().date(), start());
    // Черновиков рядом не осталось.
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
}

#[test]
fn two_writers_do_not_overwrite_each_other() {
    let (_folder, path) = temp();
    let mut first = create(&path, false).unwrap();
    let mut second = SaveFile::open(&path).unwrap();
    advance(&mut first, 3);
    let date = start().next();
    second.push_day(&record(date)).unwrap();
    let error = second.checkpoint(&Snapshot {
        date,
        sections: &[section(date)],
        open_episodes: Vec::new(),
    });
    assert!(matches!(error, Err(StoreError::ChangedOutside { .. })));
    assert_eq!(SaveFile::open(&path).unwrap().date(), start().add_days(3));
}
