//! Что штаб знает о подчинённых.
//!
//! Подразделения шлют сводки каждый день. Сводка идёт несколько дней, ждёт своей очереди и читается
//! с ошибкой, поэтому штаб видит прошлое, и видит его нечётко. Другого знания о подчинённых у него
//! нет. Формулы описаны в docs/SIMULATION_RULES.md, раздел 8.

use crate::org::Establishment;
use crate::state::FormationState;
use crate::supply::Strength;
use lf_core::date::SimDate;
use lf_core::id::{FormationId, Id};
use lf_core::rng::Stream;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

/// Числа модели. Приходят из сценария.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommandRules {
    /// Средняя ошибка сводки, которой один день, если штаб читает её не торопясь.
    pub error: f64,
    /// Насколько хуже должно стать подчинённому, чтобы его сводку прочли вне очереди.
    pub alarm: f64,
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
    overload: f64,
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
        for (name, value) in [("error", self.error), ("alarm", self.alarm)] {
            if !(0.0..=1.0).contains(&value) {
                return Err(format!("{name} = {value}: нужно число от 0 до 1"));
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

    /// Доли занятых мест, техники, обеспеченность и запас сил.
    fn condition(&self) -> [f64; 4] {
        [
            share(&self.people),
            share(&self.machines),
            self.supply,
            1.0 - self.load,
        ]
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

    /// Какую часть работы штаб вчера не успел сделать.
    pub fn overload(&self) -> f64 {
        self.overload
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

    /// Рабочий день: штаб разбирает дошедшие сводки, пока хватает `capacity`. Сначала читает о
    /// тех, о ком ничего не знает или кому стало резко хуже, потом о тех, кто ждёт дольше всех.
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
        let read = queue.len().min(capacity as usize);
        self.overload = if queue.is_empty() {
            0.0
        } else {
            (queue.len() - read) as f64 / queue.len() as f64
        };
        for (_, _, id) in &queue[..read] {
            let Some(Letter { report, .. }) = self.inbox.remove(id) else {
                continue;
            };
            let error = rules.error(self.overload, date.days() - report.day.days());
            let known = Known {
                report: report.blurred(error, &mut noise(*id)),
                overload: self.overload,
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
        before
            .iter()
            .zip(now)
            .any(|(before, now)| before - now > alarm)
    }

    /// Сводка штаба для вышестоящего: `own` о нём самом и всё, что он знает о подчинённых.
    /// Обеспеченность и нагрузка средние, вес каждого равен числу его мест.
    pub fn summary(&self, own: Report) -> Report {
        let mut total = own;
        let mut weight = places(&total.people) as f64;
        let (mut supply, mut load) = (total.supply * weight, total.load * weight);
        for Known { report, .. } in self.picture.values() {
            total.day = total.day.min(report.day);
            let counts = total.people.iter_mut().zip(&report.people);
            for (sum, count) in counts.chain(total.machines.iter_mut().zip(&report.machines)) {
                sum.have += count.have;
                sum.norm += count.norm;
            }
            let places = places(&report.people) as f64;
            supply += report.supply * places;
            load += report.load * places;
            weight += places;
        }
        if weight > 0.0 {
            total.supply = supply / weight;
            total.load = load / weight;
        }
        total
    }
}
