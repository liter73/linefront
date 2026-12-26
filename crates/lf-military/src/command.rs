//! Что штаб знает о подчинённых.
//!
//! Подразделения шлют сводки каждый день. Сводка идёт несколько дней, ждёт своей очереди и читается
//! с ошибкой, поэтому штаб видит прошлое, и видит его нечётко. Другого знания о подчинённых у него
//! нет. Формулы описаны в docs/SIMULATION_RULES.md, раздел 8.

use crate::org::Establishment;
use crate::state::FormationState;
use crate::supply::Strength;
use lf_core::condition::Factor;
use lf_core::date::SimDate;
use lf_core::directive::Item;
use lf_core::id::{EquipmentId, EventId, FormationId, Id, PersonClassId};
use lf_core::rng::Stream;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

/// Столько дней без спешки нужно, чтобы перегрузка считалась законченной.
const CALM_DAYS: u32 = 7;

/// Числа модели. Приходят из сценария.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommandRules {
    /// Средняя ошибка сводки, которой один день, если штаб читает её не торопясь.
    pub error: f64,
    /// Насколько хуже должно стать подчинённому, чтобы его сводку прочли вне очереди.
    pub alarm: f64,
    /// Какую нехватку, в долях штата, штаб ещё терпит. Меньше этого он никому и не отправляет.
    pub gap: f64,
    /// Доля штата, с которой подразделение боеспособно: ниже неё оно своих не отдаёт и с отдыха не
    /// возвращается.
    pub floor: f64,
    /// При какой усталости штаб выводит на отдых и при какой отдых закончен.
    pub tired: f64,
    pub rested: f64,
    /// При какой обеспеченности штаб снабжает раньше других и при какой это больше не нужно.
    pub hungry: f64,
    pub fed: f64,
    /// Какую часть организованности сохраняют люди, которых переводят вместе.
    pub kept: f64,
    /// Сколько дней едут люди и техника, если исполнителю хватает командиров.
    pub transfer_days: u32,
    /// Дольше этого не длятся ни отдых, ни снабжение вне очереди, ни сбор нового подразделения.
    pub patience_days: u32,
}

/// Сколько есть и сколько положено.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Count {
    pub have: i64,
    pub norm: i64,
}

/// Сводка. Подразделение сообщает о себе, штаб — о себе и обо всех, кем командует.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub about: FormationId,
    /// На конец какого дня данные. Сводка штаба не свежее самых старых данных в ней.
    pub day: SimDate,
    /// По видам людей.
    pub people: Vec<Count>,
    /// По классам техники, вместе с той, что в ремонте.
    pub machines: Vec<Count>,
    pub supply: f64,
    pub load: f64,
}

/// Что штаб знает об одном подчинённом.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Known {
    /// Сводка, как её понял штаб: с ошибкой оценки.
    pub report: Report,
    /// Перегрузка штаба в день, когда он её читал.
    pub overload: f64,
}

/// Непрочитанная сводка.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Letter {
    /// С какого дня подчинённый ждёт, что его прочтут.
    since: SimDate,
    report: Report,
}

/// Рабочий стол штаба.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Desk {
    /// Сводки в пути и день, в который каждая дойдёт.
    road: Vec<(SimDate, Report)>,
    /// Непрочитанные, по одной от подчинённого: свежая заменяет старую.
    inbox: BTreeMap<FormationId, Letter>,
    /// Последнее прочитанное о каждом подчинённом.
    picture: BTreeMap<FormationId, Known>,
    /// Сколько распоряжений ждёт работы: своё нужно написать, полученное разобрать.
    busy: u32,
    /// Запись журнала о последнем из них.
    task: Option<EventId>,
    /// Сколько дел было в последний день, сколько из них не сделано и сколько дней подряд штаб
    /// успевает всё.
    work: u32,
    left: u32,
    calm: u32,
}

/// Доля занятого от положенного.
fn share(counts: &[Count]) -> f64 {
    let have: i64 = counts.iter().map(|count| count.have.min(count.norm)).sum();
    let norm = places(counts);
    if norm > 0 {
        have as f64 / norm as f64
    } else {
        1.0
    }
}

fn places(counts: &[Count]) -> i64 {
    counts.iter().map(|count| count.norm).sum()
}

/// Случайное отклонение: среднее 0, среднеквадратичное 1, не дальше 3. Это сумма трёх равномерных
/// чисел от −1 до 1.
fn deviation(noise: &mut Stream) -> f64 {
    const PARTS: i64 = 1_000_000;
    let sum: i64 = (0..3).map(|_| noise.between(-PARTS, PARTS)).sum();
    sum as f64 / PARTS as f64
}

impl CommandRules {
    pub fn validate(&self) -> Result<(), String> {
        let shares = [
            ("error", self.error),
            ("alarm", self.alarm),
            ("gap", self.gap),
            ("floor", self.floor),
            ("tired", self.tired),
            ("rested", self.rested),
            ("hungry", self.hungry),
            ("fed", self.fed),
            ("kept", self.kept),
        ];
        for (name, value) in shares {
            if !(0.0..=1.0).contains(&value) {
                return Err(format!("{name} = {value}: нужно число от 0 до 1"));
            }
        }
        // Иначе распоряжение заканчивалось бы в день, когда его отдали.
        if self.rested >= self.tired || self.hungry >= self.fed {
            return Err("rested должно быть меньше tired, а hungry меньше fed".to_owned());
        }
        for (name, days) in [
            ("transfer_days", self.transfer_days),
            ("patience_days", self.patience_days),
        ] {
            if !(1..=1000).contains(&days) {
                return Err(format!("{name} = {days}: нужно от 1 до 1000 дней"));
            }
        }
        Ok(())
    }

    /// Средняя ошибка в долях значения.
    fn error(&self, overload: f64, age: i32) -> f64 {
        self.error * (1.0 + overload) * f64::from(age.max(0)).sqrt()
    }
}

impl Report {
    /// Сводка подразделения о самом себе на конец дня `day`.
    pub fn of(
        about: FormationId,
        day: SimDate,
        staff: &Establishment,
        strength: &Strength,
        state: &FormationState,
    ) -> Self {
        let unlisted = |have| Count { have, norm: 0 };
        let machines = strength.ready.iter().zip(&strength.broken);
        let mut report = Self {
            about,
            day,
            people: strength.people.iter().copied().map(unlisted).collect(),
            machines: machines
                .map(|(ready, broken)| unlisted(ready + broken))
                .collect(),
            supply: state.supplied(),
            load: state.load,
        };
        for (class, places) in &staff.people {
            report.people[class.index()].norm = *places;
        }
        for (class, places) in &staff.equipment {
            report.machines[class.index()].norm = *places;
        }
        report
    }

    /// Условия готовности, о которых сообщает сводка: доли занятых мест и техники, обеспеченность
    /// и запас сил.
    fn condition(&self) -> [(Factor, f64); 4] {
        [
            (Factor::People, share(&self.people)),
            (Factor::Equipment, share(&self.machines)),
            (Factor::Supply, self.supply),
            (Factor::Freshness, 1.0 - self.load),
        ]
    }

    /// Одно из условий готовности. О подготовке и организованности сводка молчит.
    pub fn value(&self, factor: Factor) -> f64 {
        let mut condition = self.condition().into_iter();
        let found = condition.find(|(other, _)| *other == factor);
        found.map_or(0.0, |(_, value)| value)
    }

    /// Доля занятых мест.
    pub fn manning(&self) -> f64 {
        share(&self.people)
    }

    /// Общая сводка о себе и о `others`. Обеспеченность и нагрузка средние, вес каждого равен числу
    /// его мест, дата самая старая.
    pub fn with<'a>(mut self, others: impl IntoIterator<Item = &'a Self>) -> Self {
        let mut weight = places(&self.people) as f64;
        let (mut supply, mut load) = (self.supply * weight, self.load * weight);
        for report in others {
            self.day = self.day.min(report.day);
            let counts = self.people.iter_mut().zip(&report.people);
            for (sum, count) in counts.chain(self.machines.iter_mut().zip(&report.machines)) {
                sum.have += count.have;
                sum.norm += count.norm;
            }
            let places = places(&report.people) as f64;
            supply += report.supply * places;
            load += report.load * places;
            weight += places;
        }
        if weight > 0.0 {
            self.supply = supply / weight;
            self.load = load / weight;
        }
        self
    }

    /// Прибавляет то, что подразделение уже отправило подчинённым, но в их сводках ещё не видно.
    pub fn add(&mut self, item: Item, count: i64) {
        let row = match item {
            Item::People(class) => self.people.get_mut(class.index()),
            Item::Equipment(class) => self.machines.get_mut(class.index()),
        };
        if let Some(row) = row {
            row.have += count;
        }
    }

    pub fn count(&self, item: Item) -> Count {
        let count = match item {
            Item::People(class) => self.people.get(class.index()),
            Item::Equipment(class) => self.machines.get(class.index()),
        };
        count.copied().unwrap_or_default()
    }

    /// Всё, что бывает в сводке.
    pub fn items(&self) -> impl Iterator<Item = Item> + use<> {
        let people =
            (0..self.people.len()).map(|index| Item::People(PersonClassId::from_index(index)));
        let machines = 0..self.machines.len();
        people.chain(machines.map(|index| Item::Equipment(EquipmentId::from_index(index))))
    }

    /// Сводка, какой её понял штаб: каждое число сдвинуто на свою случайную ошибку.
    fn blurred(mut self, error: f64, noise: &mut Stream) -> Self {
        let mut shift = |value: f64| value * (1.0 + error * deviation(noise));
        for count in self.people.iter_mut().chain(&mut self.machines) {
            count.have = shift(count.have as f64).round().max(0.0) as i64;
        }
        self.supply = shift(self.supply).clamp(0.0, 1.0);
        self.load = shift(self.load).clamp(0.0, 1.0);
        self
    }
}

impl Known {
    /// Средняя ошибка этого знания на день `date`, в долях значения. С возрастом она растёт.
    pub fn error(&self, rules: &CommandRules, date: SimDate) -> f64 {
        rules.error(self.overload, date.days() - self.report.day.days())
    }
}

impl Desk {
    pub fn known(&self, id: FormationId) -> Option<&Known> {
        self.picture.get(&id)
    }

    /// Все подчинённые, о которых штаб что-то знает.
    pub fn picture(&self) -> impl Iterator<Item = (FormationId, &Known)> {
        self.picture.iter().map(|(id, known)| (*id, known))
    }

    /// Какую часть работы штаб не успел сделать в последний день.
    pub fn overload(&self) -> f64 {
        f64::from(self.left) / f64::from(self.work.max(1))
    }

    /// Сколько дел осталось несделанными.
    pub fn left(&self) -> u32 {
        self.left
    }

    /// Успевает ли штаб всё уже неделю.
    pub fn is_calm(&self) -> bool {
        self.calm >= CALM_DAYS
    }

    /// Запись журнала о последнем распоряжении, над которым штаб работал.
    pub fn task(&self) -> Option<EventId> {
        self.task
    }

    /// Сколько дней самым старым данным, по которым штаб судит о подчинённых.
    pub fn age(&self, date: SimDate) -> i32 {
        let days = self.picture.values().map(|known| known.report.day);
        days.min().map_or(0, |day| date.days() - day.days())
    }

    /// Подходит ли стол к миру, в котором столько подразделений, видов людей и классов техники.
    pub fn fits(&self, formations: usize, classes: usize, equipment: usize) -> bool {
        let known = |id: &FormationId| id.index() < formations;
        let road = self.road.iter().map(|(_, report)| report);
        let inbox = self.inbox.values().map(|letter| &letter.report);
        let picture = self.picture.values().map(|known| &known.report);
        let mut reports = road.chain(inbox).chain(picture);
        let shape = [classes, equipment];
        reports.all(|report| {
            known(&report.about) && [report.people.len(), report.machines.len()] == shape
        }) && self.inbox.keys().chain(self.picture.keys()).all(known)
    }

    /// Отправляет сводку в штаб.
    pub fn send(&mut self, report: Report, arrives: SimDate) {
        self.road.push((arrives, report));
    }

    /// Прибавляет работу над распоряжением. Штаб сделает её раньше, чем возьмётся за сводки.
    pub fn engage(&mut self, event: EventId) {
        self.busy += 1;
        self.task = Some(event);
    }

    /// Рабочий день: штаб разбирает распоряжения и дошедшие сводки, пока хватает `capacity`.
    /// Сначала читает о тех, о ком ничего не знает или кому стало резко хуже, потом о тех, кто ждёт
    /// дольше всех.
    ///
    /// `noise` даёт для каждого подчинённого свой поток случайных чисел этого дня.
    pub fn read(
        &mut self,
        date: SimDate,
        capacity: u32,
        juniors: &[FormationId],
        rules: &CommandRules,
        noise: impl Fn(FormationId) -> Stream,
    ) {
        for (day, report) in self.road.extract_if(.., |(day, _)| *day <= date) {
            let since = self.inbox.get(&report.about).map_or(day, |old| old.since);
            self.inbox.insert(report.about, Letter { since, report });
        }
        let juniors: BTreeSet<&FormationId> = juniors.iter().collect();
        self.inbox.retain(|id, _| juniors.contains(id));
        self.picture.retain(|id, _| juniors.contains(id));

        let place = |(id, letter): (&FormationId, &Letter)| {
            let first = self.is_urgent(letter, rules, date);
            (Reverse(first), letter.since, *id)
        };
        let mut queue: Vec<_> = self.inbox.iter().map(place).collect();
        queue.sort_unstable();
        let letters = u32::try_from(queue.len()).unwrap_or(u32::MAX);
        self.work = self.busy.saturating_add(letters);
        self.left = self.work.saturating_sub(capacity);
        self.calm = if self.left > 0 {
            0
        } else {
            self.calm.saturating_add(1)
        };
        let time = capacity.saturating_sub(self.busy);
        self.busy = self.busy.saturating_sub(capacity);
        let (read, overload) = (letters.min(time) as usize, self.overload());
        for (_, _, id) in &queue[..read] {
            let Some(Letter { report, .. }) = self.inbox.remove(id) else {
                continue;
            };
            let error = rules.error(overload, date.days() - report.day.days());
            let known = Known {
                report: report.blurred(error, &mut noise(*id)),
                overload,
            };
            self.picture.insert(*id, known);
        }
    }

    /// Стало ли подчинённому резко хуже, чем штаб о нём думает. Разница меньше двух средних ошибок
    /// не считается: её могла дать неточная сводка.
    fn is_urgent(&self, letter: &Letter, rules: &CommandRules, date: SimDate) -> bool {
        let Some(known) = self.known(letter.report.about) else {
            return true;
        };
        let alarm = rules.alarm.max(2.0 * known.error(rules, date));
        let (before, now) = (known.report.condition(), letter.report.condition());
        let mut pairs = before.iter().zip(now);
        pairs.any(|((_, before), (_, now))| before - now > alarm)
    }

    /// Сводка штаба для вышестоящего: `own` о нём самом и всё, что он знает о подчинённых.
    pub fn summary(&self, own: Report) -> Report {
        own.with(self.picture.values().map(|known| &known.report))
    }
}
