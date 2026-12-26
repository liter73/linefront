//! Штаб знает о подчинённых меньше, чем есть на самом деле: сводка идёт несколько дней, ждёт своей
//! очереди и читается с ошибкой.

mod common;

use lf_core::date::SimDate;
use lf_core::id::{EquipmentId, EventId, FormationId, Id, PersonClassId};
use lf_core::rng::RngRoot;
use lf_military::command::{CommandRules, Count, Desk, Report};
use lf_military::org::Establishment;
use lf_military::state::FormationState;
use lf_military::supply::Strength;

const DELAY: i32 = 2;
const PEOPLE: i64 = 4000;

fn rules() -> CommandRules {
    CommandRules {
        error: 0.03,
        alarm: 0.15,
        ..common::rules()
    }
}

fn day(number: i32) -> SimDate {
    SimDate::from_days(number)
}

fn report(about: FormationId, day: SimDate, people: i64) -> Report {
    let count = |have, norm| Count { have, norm };
    Report {
        about,
        day,
        people: vec![count(people / 10, 400), count(people, PEOPLE)],
        machines: vec![count(30, 40)],
        supply: 0.9,
        load: 0.2,
    }
}

/// Штаб и его подчинённые. Каждый день все они шлют сводки, и штаб читает, сколько успевает.
struct Office {
    desk: Desk,
    juniors: Vec<FormationId>,
    capacity: u32,
    today: SimDate,
    rules: CommandRules,
}

impl Office {
    fn new(juniors: usize, capacity: u32) -> Self {
        Self {
            desk: Desk::default(),
            juniors: (1..=juniors).map(FormationId::from_index).collect(),
            capacity,
            today: day(0),
            rules: rules(),
        }
    }

    /// `people` — сколько людей у подчинённого на самом деле.
    fn live(&mut self, people: impl Fn(FormationId) -> i64) {
        let yesterday = self.today;
        self.today = yesterday.next();
        for id in &self.juniors {
            let arrives = yesterday.add_days(DELAY);
            let report = report(*id, yesterday, people(*id));
            self.desk.send(report, arrives);
        }
        self.read();
    }

    fn read(&mut self) {
        let noise = RngRoot::new(7).family("command", self.today, "report");
        let noise = |id: FormationId| noise.stream(u64::from(id.0));
        let (today, capacity) = (self.today, self.capacity);
        self.desk
            .read(today, capacity, &self.juniors, &self.rules, noise);
    }

    fn known(&self, id: FormationId) -> Option<i64> {
        let known = self.desk.known(id)?;
        Some(known.report.people[1].have)
    }

    fn age(&self, id: FormationId) -> i32 {
        self.today.days() - self.desk.known(id).unwrap().report.day.days()
    }
}

/// Средний возраст картины и среднеквадратичная ошибка в долях за последние 60 дней.
fn measure(juniors: usize, capacity: u32) -> (f64, f64) {
    let mut office = Office::new(juniors, capacity);
    let (mut age, mut error, mut count) = (0, 0.0, 0);
    for number in 0..90 {
        office.live(|_| PEOPLE);
        if number < 30 {
            continue;
        }
        for id in office.juniors.clone() {
            let gap = office.known(id).unwrap() as f64 / PEOPLE as f64 - 1.0;
            age += office.age(id);
            error += gap * gap;
            count += 1;
        }
    }
    let count = f64::from(count);
    (f64::from(age) / count, (error / count).sqrt())
}

/// В сводке подразделения всё, что у него есть, и всё, что ему положено.
#[test]
fn a_unit_reports_what_it_has() {
    let staff = Establishment {
        key: String::new(),
        name: String::new(),
        people: vec![(PersonClassId(1), 900)],
        equipment: vec![(EquipmentId(0), 20)],
    };
    let strength = Strength {
        people: vec![7, 800],
        ready: vec![12, 3],
        broken: vec![5, 0],
    };
    let mut state = FormationState::new(2, 2, 0.6, 0.7);
    (state.load, state.supply) = (0.25, vec![0.9, 0.4]);
    let report = Report::of(FormationId(3), day(5), &staff, &strength, &state);
    let count = |have, norm| Count { have, norm };
    let expected = Report {
        about: FormationId(3),
        day: day(5),
        people: vec![count(7, 0), count(800, 900)],
        machines: vec![count(17, 20), count(3, 0)],
        supply: 0.4,
        load: 0.25,
    };
    assert_eq!(report, expected);
}

/// Перегруженный штаб узнаёт обо всём позже и понимает грубее.
#[test]
fn late_and_blurred() {
    let (age, error) = measure(6, 20);
    assert_eq!(age, 2.0, "штаб читает сводку в тот день, когда она дошла");
    assert!((error / 0.03 - 2f64.sqrt()).abs() < 0.15, "{error}");
    // Сорок сводок при восьми в день: каждую ждут пять дней, четыре пятых работы не сделано.
    let (busy_age, busy_error) = measure(40, 8);
    assert!((4.0..=5.0).contains(&busy_age), "{busy_age}");
    assert!((busy_error / error - 1.8).abs() < 0.15, "{busy_error}");
}

/// Ошибка не больше трёх средних, повторяется при повторе и не зависит от остальных подчинённых.
#[test]
fn error_is_bounded_and_repeatable() {
    // Что штаб думает о каждом подчинённом, день за днём.
    let run = |juniors: usize| -> Vec<Vec<Option<i64>>> {
        let mut office = Office::new(juniors, 200);
        let mut live = |_| {
            office.live(|_| PEOPLE);
            office.juniors.iter().map(|id| office.known(*id)).collect()
        };
        (0..200).map(&mut live).collect()
    };
    let (few, many) = (run(3), run(150));
    assert_eq!(few, run(3));
    assert!(
        few.iter()
            .zip(&many)
            .all(|(few, many)| few[..] == many[..3])
    );
    let limit = 3.0 * 0.03 * 2f64.sqrt() * PEOPLE as f64 + 0.5;
    let known = many.iter().flatten().flatten();
    let gaps: Vec<f64> = known.map(|people| (people - PEOPLE) as f64).collect();
    assert_eq!(gaps.len(), 150 * 199, "первая сводка идёт два дня");
    assert!(gaps.iter().all(|gap| gap.abs() <= limit));
    assert!(gaps.iter().any(|gap| gap.abs() > limit * 0.9));
    // Средняя ошибка тридцати тысяч сводок сама ошибается примерно на единицу.
    let mean = gaps.iter().sum::<f64>() / gaps.len() as f64;
    assert!(mean.abs() < 3.0, "в среднем штаб не ошибается: {mean}");
}

/// Чем старше последняя прочитанная сводка, тем меньше штаб на неё полагается.
#[test]
fn accuracy_fades_with_age() {
    let mut office = Office::new(1, 1);
    for _ in 0..3 {
        office.live(|_| PEOPLE);
    }
    let known = office.desk.known(FormationId(1)).unwrap();
    let error = |date: i32| known.error(&office.rules, day(date));
    assert!((error(3) - 0.03 * 2f64.sqrt()).abs() < 1e-12);
    assert!(
        (error(17) - 0.12).abs() < 1e-12,
        "через 16 дней вчетверо больше, чем через день"
    );
}

/// Командование видит корпус таким, каким его видит сам корпус: чужая ошибка попадает в его картину,
/// а сводка корпуса не свежее самых старых данных в ней.
#[test]
fn upper_headquarters_sees_what_lower_knows() {
    let mut corps = Office::new(3, 1);
    for _ in 0..20 {
        corps.live(|_| PEOPLE);
    }
    let known: i64 = corps
        .juniors
        .iter()
        .map(|id| corps.known(*id).unwrap())
        .sum();
    assert_ne!(known, 3 * PEOPLE);
    let oldest = corps.juniors.iter().map(|id| corps.age(*id)).max().unwrap();
    assert_eq!(oldest, 4);

    let id = FormationId(9);
    let mut own = report(id, corps.today, 500);
    own.supply = 0.5;
    let summary = corps.desk.summary(own);
    assert_eq!(summary.about, id);
    assert_eq!(summary.day, corps.today.add_days(-oldest));
    assert_eq!(summary.people[1].have, 500 + known);
    assert_eq!(summary.people[1].norm, 4 * PEOPLE);
    // Каждый весит столько, сколько в нём мест: здесь поровну у всех четырёх.
    let supplies = corps
        .juniors
        .iter()
        .map(|id| corps.desk.known(*id).unwrap());
    let supplies: f64 = supplies.map(|known| known.report.supply).sum();
    assert!((summary.supply - (0.5 + supplies) / 4.0).abs() < 1e-12);

    let mut top = Office::new(0, 5);
    (top.juniors, top.today) = (vec![id], corps.today.add_days(DELAY));
    top.rules.error = 0.0;
    top.desk.send(summary, top.today);
    top.read();
    assert_eq!(top.known(id), Some(500 + known));
    assert_eq!(top.age(id), oldest + DELAY);
}

/// Непрочитанную сводку заменяет более свежая, поэтому штаб не разбирает старые бумаги.
#[test]
fn a_fresh_report_replaces_the_unread_one() {
    let mut office = Office::new(5, 1);
    for _ in 0..40 {
        office.live(|_| PEOPLE);
        let read = office
            .juniors
            .iter()
            .filter_map(|id| office.desk.known(*id));
        let newest = read.map(|known| known.report.day).max();
        if office.today >= day(DELAY) {
            assert_eq!(newest, Some(office.today.add_days(-DELAY)));
        }
    }
    let mut ages: Vec<i32> = office.juniors.iter().map(|id| office.age(*id)).collect();
    ages.sort_unstable();
    assert_eq!(ages, [2, 3, 4, 5, 6], "очередь доходит до каждого");
}

/// Сводка о резком ухудшении не ждёт очереди.
#[test]
fn bad_news_is_read_first() {
    let mut office = Office::new(40, 4);
    for _ in 0..30 {
        office.live(|_| PEOPLE);
    }
    // Очередь этого подразделения подойдёт позже всех.
    let last = office
        .juniors
        .iter()
        .copied()
        .min_by_key(|id| office.age(*id));
    let last = last.unwrap();
    for _ in 0..DELAY {
        office.live(|id| if id == last { PEOPLE / 2 } else { PEOPLE });
    }
    assert_eq!(office.age(last), DELAY);
    assert!(office.known(last).unwrap() < PEOPLE * 3 / 4);
}

/// Штаб забывает того, кем больше не командует, даже если сводка ещё в пути.
#[test]
fn a_former_junior_is_forgotten() {
    let mut office = Office::new(3, 1);
    for _ in 0..10 {
        office.live(|_| PEOPLE);
    }
    let gone = office.juniors.remove(1);
    for _ in 0..4 {
        office.live(|_| PEOPLE);
        assert!(office.desk.known(gone).is_none());
    }
    // Новый подчинённый появляется в картине, когда дойдёт его первая сводка.
    office.juniors.push(gone);
    office.live(|_| PEOPLE);
    assert!(office.desk.known(gone).is_none());
    office.live(|_| PEOPLE);
    assert_eq!(
        office.age(gone),
        DELAY,
        "о ком неизвестно ничего, того читают первым"
    );
}

/// Штаб без подчинённых и подразделение без людей ничего не ломают.
#[test]
fn an_empty_office_is_quiet() {
    let mut office = Office::new(0, 3);
    office.live(|_| 0);
    assert_eq!(office.desk.overload(), 0.0);
    let mut own = report(FormationId(5), day(0), 0);
    for count in own.people.iter_mut().chain(&mut own.machines) {
        *count = Count::default();
    }
    assert_eq!(office.desk.summary(own.clone()), own);
}

/// Распоряжения отнимают время у сводок: пока штаб их пишет и разбирает, он читает меньше.
#[test]
fn orders_take_the_time_of_reports() {
    let mut office = Office::new(4, 4);
    for _ in 0..10 {
        office.live(|_| PEOPLE);
    }
    assert!((office.desk.overload() - 0.0).abs() < 1e-12);
    // Шесть дел: два дня работы вместе со сводками. Сначала дела, потом сводки.
    for event in 0..6 {
        office.desk.engage(EventId(event));
    }
    office.live(|_| PEOPLE);
    assert!(
        (office.desk.overload() - 0.6).abs() < 1e-12,
        "сделано 4 из 10"
    );
    let read = |office: &Office| {
        let ids = office.juniors.iter();
        ids.filter(|id| office.age(**id) == DELAY).count()
    };
    assert_eq!(read(&office), 0);
    office.live(|_| PEOPLE);
    assert!((office.desk.overload() - 2.0 / 6.0).abs() < 1e-12);
    assert_eq!(read(&office), 2);
    office.live(|_| PEOPLE);
    assert_eq!(read(&office), 4);
    // Спокойствие наступает через неделю без спешки.
    let calm = std::iter::repeat_with(|| {
        let calm = office.desk.is_calm();
        office.live(|_| PEOPLE);
        calm
    });
    assert_eq!(calm.take_while(|calm| !calm).count(), 6);
}
