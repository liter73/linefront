//! Состояние подразделения и способность, которая из него складывается.
//!
//! Формулы, границы и причины каждой величины описаны в docs/SIMULATION_RULES.md, раздел 6.

use crate::org::Establishment;
use crate::supply::{Norms, Strength};
use lf_core::condition::{Factor, Focus, Term};
use lf_core::id::{EquipmentId, Id, PersonClassId};
use lf_core::num::{Amount, Share};
use serde::{Deserialize, Serialize};

/// Наименьшее значение множителя в произведении: логарифма нуля нет.
const FLOOR: f64 = 1e-12;
/// Дальше этого срока восстановление не предсказывается.
const HORIZON: u32 = 730;
/// Темп главного дела и двух остальных. Вместе они дают столько же, сколько три обычных.
const MAIN: i64 = 6;
const SIDE: i64 = 3;

/// Числа модели. Приходят из сценария.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StateRules {
    /// Кто управляет подразделением.
    pub commanders: Option<PersonClassId>,
    /// Подготовка новичков, по видам людей.
    pub recruits: Vec<f64>,
    /// За сколько дней учёбы разрыв до лучшей подготовки сокращается в e раз.
    pub study_days: f64,
    pub peak_training: f64,
    /// То же для организованности.
    pub bond_days: f64,
    pub peak_cohesion: f64,
    /// За сколько дней полного участия запас сил уменьшается в e раз.
    pub tire_days: f64,
    /// За сколько дней отдыха усталость уменьшается в e раз.
    pub rest_days: f64,
    /// За сколько дней обеспеченность догоняет то, что подразделение получает.
    pub supply_days: f64,
    /// Новое дело выбирают, если оно даёт хотя бы во столько раз больше прежнего.
    pub margin: f64,
    /// Степень каждого множителя, в порядке `Factor::ALL`.
    pub powers: [f64; 6],
}

/// То, чего не видно в книгах.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FormationState {
    /// По видам людей.
    pub training: Vec<f64>,
    pub cohesion: f64,
    pub load: f64,
    /// Какую часть нужного подразделение получало в последнее время, по товарам из
    /// `Norms::stocks`.
    pub supply: Vec<f64>,
    pub focus: Focus,
}

/// Пополнение за день.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Arrival {
    pub count: i64,
    pub training: f64,
    /// Насколько пришедшие сработались с подразделением. У новичков ноль, а люди, которых перевели
    /// вместе, приносят часть своей организованности.
    pub cohesion: f64,
}

impl Arrival {
    /// Прибавляет ещё одну группу, которая пришла в тот же день.
    pub fn join(&mut self, other: Self) {
        let count = self.count + other.count;
        if other.count > 0 {
            let part = other.count as f64 / count as f64;
            self.training += (other.training - self.training) * part;
            self.cohesion += (other.cohesion - self.cohesion) * part;
            self.count = count;
        }
    }
}

/// Что случилось с подразделением за день.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Day {
    pub activity: f64,
    /// По видам людей.
    pub arrived: Vec<Arrival>,
    /// Сколько израсходовано и сколько было нужно, по товарам.
    pub fed: Vec<(i64, i64)>,
}

/// Слагаемые изменения за день.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Change {
    pub training_people: f64,
    pub training_study: f64,
    pub cohesion_people: f64,
    pub cohesion_bond: f64,
    pub strain: f64,
    pub rest: f64,
}

impl Change {
    pub fn get(&self, term: Term) -> f64 {
        match term {
            Term::TrainingPeople => self.training_people,
            Term::TrainingStudy => self.training_study,
            Term::CohesionPeople => self.cohesion_people,
            Term::CohesionBond => self.cohesion_bond,
            Term::Strain => self.strain,
            Term::Rest => self.rest,
        }
    }
}

/// Способность: доля от полностью готового подразделения с таким же штатом.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Ability {
    pub value: f64,
    /// Множители в порядке `Factor::ALL`.
    pub factors: [f64; 6],
}

impl std::ops::Index<Factor> for Ability {
    type Output = f64;

    fn index(&self, factor: Factor) -> &f64 {
        &self.factors[factor as usize]
    }
}

/// Административная эффективность: доля командиров на местах, делённая на перегрузку штаба.
pub fn administration(commanders: i64, places: i64, overload: f64) -> f64 {
    let share = if places > 0 {
        commanders.min(places) as f64 / places as f64
    } else {
        1.0
    };
    share / (1.0 + overload)
}

/// Средняя подготовка тех, кто занимает места по штату.
fn mean_training(staff: &Establishment, people: &[i64], training: &[f64]) -> f64 {
    let (mut sum, mut count) = (0.0, 0);
    for (class, places) in &staff.people {
        let present = people[class.index()].min(*places);
        sum += training[class.index()] * present as f64;
        count += present;
    }
    if count > 0 { sum / count as f64 } else { 0.0 }
}

impl FormationState {
    pub fn new(classes: usize, goods: usize, training: f64, cohesion: f64) -> Self {
        Self {
            training: vec![training; classes],
            cohesion,
            load: 0.0,
            supply: vec![1.0; goods],
            focus: Focus::default(),
        }
    }

    /// Обеспеченность равна худшей по товарам: патроны не заменяют хлеба.
    pub fn supplied(&self) -> f64 {
        self.supply.iter().copied().fold(1.0, f64::min)
    }

    /// Обычный темп любого дела.
    pub const PACE: i64 = 4;

    /// Темп дела при нынешнем выборе. Его сравнивают с `PACE`.
    pub fn effort(&self, task: Focus) -> i64 {
        if self.focus == task { MAIN } else { SIDE }
    }

    fn pace(&self, task: Focus) -> f64 {
        self.effort(task) as f64 / Self::PACE as f64
    }

    /// Проживает день. `strength` — люди на конец дня, `training` — вчерашняя средняя подготовка.
    pub fn step(
        &mut self,
        rules: &StateRules,
        staff: &Establishment,
        strength: &Strength,
        day: &Day,
        training: f64,
    ) -> Change {
        let supplied = self.supplied();
        let idle = 1.0 - day.activity;
        let mut change = Change::default();

        let people = &strength.people;
        let trained = |values: &[f64]| mean_training(staff, people, values);
        for ((value, count), new) in self.training.iter_mut().zip(people).zip(&day.arrived) {
            if new.count > 0 {
                // Срок службы мог закончиться в день прихода, тогда пришло больше, чем осталось.
                let share = new.count as f64 / new.count.max(*count) as f64;
                *value += (new.training - *value) * share;
            }
        }
        let mixed = trained(&self.training);
        change.training_people = mixed - training;
        let pace = supplied * idle * self.pace(Focus::Study) / rules.study_days;
        for value in &mut self.training {
            *value += (rules.peak_training - *value).max(0.0) * pace;
        }
        change.training_study = trained(&self.training) - mixed;

        let (mut stayed, mut present, mut brought) = (0, 0, 0.0);
        for (class, places) in &staff.people {
            let (count, new) = (people[class.index()], &day.arrived[class.index()]);
            let before = (count - new.count).clamp(0, *places);
            let after = count.min(*places);
            stayed += before;
            present += after;
            brought += (after - before) as f64 * new.cohesion;
        }
        if present > stayed {
            let lost = self.cohesion * (stayed as f64 / present as f64 - 1.0);
            change.cohesion_people = lost + brought / present as f64;
            self.cohesion += change.cohesion_people;
        }
        let gap = (rules.peak_cohesion - self.cohesion).max(0.0);
        change.cohesion_bond = gap * supplied * (1.0 - self.load) / rules.bond_days;
        self.cohesion += change.cohesion_bond;

        let strain = day.activity * (1.0 - self.load) / rules.tire_days;
        let rest = supplied * idle * self.load * self.pace(Focus::Rest) / rules.rest_days;
        change.strain = -strain;
        change.rest = rest;
        self.load += strain - rest;

        for (value, (used, need)) in self.supply.iter_mut().zip(&day.fed) {
            let met = if *need > 0 {
                *used as f64 / *need as f64
            } else {
                1.0
            };
            *value += (met - *value) / rules.supply_days;
        }
        change
    }
}

impl StateRules {
    /// Проверяет, что величины останутся в своих границах.
    pub fn validate(&self, classes: usize) -> Result<(), String> {
        let days = [
            ("study_days", self.study_days),
            ("bond_days", self.bond_days),
            ("tire_days", self.tire_days),
            ("rest_days", self.rest_days),
            ("supply_days", self.supply_days),
        ];
        for (name, value) in days {
            if !(2.0..=10_000.0).contains(&value) {
                return Err(format!("{name} = {value}: нужно от 2 до 10 000 дней"));
            }
        }
        let peaks = [
            ("peak_training", self.peak_training),
            ("peak_cohesion", self.peak_cohesion),
        ];
        let recruits = self.recruits.iter().map(|value| ("recruits", *value));
        for (name, value) in peaks.into_iter().chain(recruits) {
            if !(0.0..=1.0).contains(&value) {
                return Err(format!("{name} = {value}: нужно число от 0 до 1"));
            }
        }
        if !(1.0..=10.0).contains(&self.margin) {
            return Err(format!("margin = {}: нужно от 1 до 10", self.margin));
        }
        if let Some(power) = self
            .powers
            .iter()
            .find(|power| !(0.0..=10.0).contains(*power))
        {
            return Err(format!("степень {power}: нужно от 0 до 10"));
        }
        let known = self.commanders.is_none_or(|class| class.index() < classes);
        if !known || self.recruits.len() != classes {
            return Err("числа модели относятся к другим видам людей".to_owned());
        }
        Ok(())
    }

    /// Множитель в своей степени.
    fn powered(&self, factor: Factor, value: f64) -> f64 {
        libm::pow(value, self.powers[factor as usize]).max(FLOOR)
    }

    /// Способность по множителям в порядке `Factor::ALL`.
    pub fn value(&self, factors: &[f64; 6]) -> f64 {
        let parts = Factor::ALL.map(|factor| self.powered(factor, factors[factor as usize]));
        parts.into_iter().product()
    }

    pub fn ability(
        &self,
        norms: &Norms,
        staff: &Establishment,
        strength: &Strength,
        state: &FormationState,
    ) -> Ability {
        let (mut present, mut places) = (0, 0);
        for (class, count) in &staff.people {
            present += strength.people[class.index()].min(*count);
            places += count;
        }
        let manning = if places > 0 {
            present as f64 / places as f64
        } else {
            1.0
        };
        let factors = [
            manning,
            equipped(norms, staff, |class| strength.ready[class.index()] as f64),
            state.supplied(),
            mean_training(staff, &strength.people, &state.training),
            state.cohesion,
            1.0 - state.load,
        ];
        Ability {
            value: self.value(&factors),
            factors,
        }
    }

    /// Что сильнее всего ограничивает способность.
    pub fn limit(&self, ability: &Ability) -> Factor {
        let part = |factor: &Factor| self.powered(*factor, ability[*factor]);
        let weakest = Factor::ALL
            .into_iter()
            .min_by(|a, b| part(a).total_cmp(&part(b)));
        weakest.expect("множителей шесть")
    }

    /// Какой была бы способность, будь этот множитель полным.
    pub fn relieved(&self, ability: &Ability, factor: Factor) -> f64 {
        let others = Factor::ALL.into_iter().filter(|other| *other != factor);
        others
            .map(|other| self.powered(other, ability[other]))
            .product()
    }

    /// Какую часть изменения способности дал каждый множитель. Сумма равна изменению.
    ///
    /// Произведение раскладывается через логарифмы: вклад множителя равен его логарифмическому
    /// приросту, умноженному на логарифмическое среднее способностей. Порядок множителей на
    /// ответ не влияет.
    pub fn contributions(&self, before: &[f64; 6], after: &[f64; 6]) -> [f64; 6] {
        let (from, to) = (self.value(before), self.value(after));
        let mean = if (to - from).abs() <= 1e-9 * to.max(from) {
            (to + from) / 2.0
        } else {
            (to - from) / libm::log(to / from)
        };
        Factor::ALL.map(|factor| {
            let part = |values: &[f64; 6]| self.powered(factor, values[factor as usize]);
            mean * libm::log(part(after) / part(before))
        })
    }

    /// Чем заняться дальше: делом, которое сильнее всего поднимет способность, если довести его
    /// до конца. Нет, если прежнее дело почти не хуже.
    pub fn choose(
        &self,
        norms: &Norms,
        staff: &Establishment,
        strength: &Strength,
        state: &FormationState,
    ) -> Option<(Focus, Factor, f64)> {
        let ability = self.ability(norms, staff, strength, state);
        let all =
            |class: EquipmentId| strength.ready[class.index()] + strength.broken[class.index()];
        let all = equipped(norms, staff, |class| all(class) as f64);
        self.prefer(state.focus, &ability, all)
    }

    /// То же по готовым множителям. `all` — каким станет множитель техники, если починить всё.
    fn prefer(&self, now: Focus, ability: &Ability, all: f64) -> Option<(Focus, Factor, f64)> {
        let goal = |focus: Focus| match focus {
            Focus::Study => {
                let peak = self.peak_training.max(ability[Factor::Training]);
                (Factor::Training, peak)
            }
            Focus::Repair => (Factor::Equipment, all),
            Focus::Rest => (Factor::Freshness, 1.0),
        };
        let gain = |focus: Focus| {
            let (factor, value) = goal(focus);
            self.powered(factor, value) / self.powered(factor, ability[factor])
        };
        let best = Focus::ALL
            .into_iter()
            .max_by(|a, b| gain(*a).total_cmp(&gain(*b)).then(b.cmp(a)))?;
        let better = best != now && gain(best) >= gain(now) * self.margin;
        better.then(|| (best, goal(best).0, gain(best) - 1.0))
    }

    /// Когда покой вернёт подразделению девять десятых способности, которой оно достигло бы за
    /// два года с нынешними людьми, машинами и снабжением: через сколько дней и какой она будет.
    /// Нет, если снабжения нет и сил не вернуть.
    pub fn recovery(
        &self,
        norms: &Norms,
        staff: &Establishment,
        strength: &Strength,
        state: &FormationState,
    ) -> Option<(u32, f64)> {
        let mut state = state.clone();
        let quiet = Day {
            arrived: vec![Arrival::default(); self.recruits.len()],
            ..Day::default()
        };
        let repairers = fraction(norms.repair_manning(staff, strength));
        let counts = strength.ready.iter().zip(&strength.broken);
        let mut machines: Vec<[f64; 2]> = counts
            .map(|(ready, broken)| [*ready as f64, *broken as f64])
            .collect();
        let mut path = Vec::new();
        for day in 0..=HORIZON {
            let mut ability = self.ability(norms, staff, strength, &state);
            let ready = |class: EquipmentId| machines[class.index()][0];
            ability.factors[Factor::Equipment as usize] = equipped(norms, staff, ready);
            path.push(self.value(&ability.factors));
            if day % 7 == 0 {
                let all = |class: EquipmentId| machines[class.index()].iter().sum();
                let choice = self.prefer(state.focus, &ability, equipped(norms, staff, all));
                state.focus = choice.map_or(state.focus, |(focus, ..)| focus);
            }
            let pace = repairers * state.pace(Focus::Repair);
            for ((_, class), [ready, broken]) in norms.equipment.iter().zip(&mut machines) {
                let fixed = *broken * (pace / f64::from(class.repair_days)).min(1.0);
                let change = fixed - *ready * fraction(class.wear_rest);
                *ready += change;
                *broken -= change;
            }
            state.step(self, staff, strength, &quiet, ability[Factor::Training]);
        }
        let goal = 0.9 * path.last().expect("путь начинается с нынешнего дня");
        let days = path.iter().position(|value| *value >= goal)?;
        (goal > 1e-6).then_some((days as u32, goal))
    }
}

fn fraction(share: Share) -> f64 {
    share.raw() as f64 / Share::SCALE as f64
}

/// Доля исправной штатной техники с учётом важности классов.
fn equipped(norms: &Norms, staff: &Establishment, ready: impl Fn(EquipmentId) -> f64) -> f64 {
    let (mut sum, mut whole) = (0.0, 0.0);
    for (class, places) in &staff.equipment {
        let weight = norms.equipment[*class].weight.raw() as f64;
        let places = *places as f64;
        sum += weight * ready(*class).min(places) / places;
        whole += weight;
    }
    if whole > 0.0 { sum / whole } else { 1.0 }
}
