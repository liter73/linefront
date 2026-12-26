//! Войска внутри мира: снабжение, расход, поломки, увольнение и состояние подразделений.
//!
//! Нормы и формулы описаны в `lf-military`, здесь они соединяются с книгами и днём. Людей, технику
//! и запасы хранят только книги.

mod command;
mod supply;

use crate::scenario::{Activity, Army, CommandSetup, ForcesSetup};
use crate::system::System;
use command::Command;
use lf_core::book::{Asset, Book, BookError, PostCtx, Posting, PostingKind};
use lf_core::condition::{Factor, Focus, Term};
use lf_core::date::SimDate;
use lf_core::history::{Metric, SeriesKey};
use lf_core::id::{FormationId, GoodId, Id, OrgTypeId, PersonClassId, Rows, StockAccountId, Table};
use lf_core::journal::{CauseLink, CauseRef, CauseRole, EventKind, HoldingRef, Journal, Subject};
use lf_core::num::{Amount, Carry, NumError, Qty, Share};
use lf_core::phase::{Module, Phase};
use lf_military::org::{Formation, OrgType, Organization, Structure};
use lf_military::state::{Ability, Arrival, Change, Day, FormationState, StateRules};
use lf_military::supply::{Norms, Strength, Target};
use serde::{Deserialize, Serialize};
use supply::{Debt, Supply};

/// Знаменатель дневной доли увольнения.
const YEAR: i64 = 365 * Share::SCALE;
/// Знаменатель дневной доли поломок: доля, умноженная на участие.
const WEAR: i64 = Share::SCALE * Share::SCALE;
/// Допустимое расхождение величины и суммы её слагаемых за день.
const TERM_ERROR: f64 = 1e-9;

/// Величина изменилась не на сумму своих слагаемых.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("«{formation}»: {factor:?} расходится с суммой слагаемых на {gap}")]
pub struct ForcesError {
    formation: String,
    factor: Factor,
    gap: f64,
}

/// Что подразделение помнит между днями.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Unit {
    state: FormationState,
    /// Дробные остатки расхода, по товарам из `Norms::stocks`.
    spent: Vec<Carry>,
    /// Дробные остатки увольнения, по категориям из `Norms::leave`.
    left: Vec<Carry>,
    /// Дробные остатки поломок и ремонта, по классам техники.
    broken: Vec<Carry>,
    repaired: Vec<Carry>,
    /// Почему последняя заявка выполнена не полностью, по товарам.
    debts: Vec<Option<Debt>>,
}

impl Unit {
    fn new(setup: &ForcesSetup, id: FormationId) -> Self {
        let norms = &setup.norms;
        let carries = |count: usize| vec![Carry::default(); count];
        let opening = setup.opening[id];
        Self {
            state: FormationState::new(
                setup.rules.recruits.len(),
                norms.stocks.len(),
                fraction(opening.training),
                fraction(opening.cohesion),
            ),
            spent: carries(norms.stocks.len()),
            left: carries(norms.leave.len()),
            broken: carries(norms.equipment.len()),
            repaired: carries(norms.equipment.len()),
            debts: vec![None; norms.stocks.len()],
        }
    }

    fn fits(&self, setup: &ForcesSetup) -> bool {
        let norms = &setup.norms;
        let Self {
            state,
            spent,
            left,
            broken,
            repaired,
            debts,
        } = self;
        state.training.len() == setup.rules.recruits.len()
            && [state.supply.len(), spent.len(), debts.len()] == [norms.stocks.len(); 3]
            && [broken.len(), repaired.len()] == [norms.equipment.len(); 2]
            && left.len() == norms.leave.len()
    }
}

/// Раздел состояния.
#[derive(Serialize, Deserialize)]
struct State {
    organization: Organization,
    units: Table<FormationId, Unit>,
}

pub struct Forces {
    types: Table<OrgTypeId, OrgType>,
    norms: Norms,
    rules: StateRules,
    armies: Vec<Army>,
    activity: Vec<Vec<Activity>>,
    state: State,
    /// Нет, если сценарий не описывает командование.
    command: Option<Command>,
    /// Ниже то, что следует из книг, структуры и состояния на конец дня.
    structure: Structure,
    strengths: Vec<Strength>,
    targets: Rows<FormationId, Target>,
    abilities: Vec<Ability>,
    /// Участие и слагаемые изменения состояния за последний день.
    levels: Vec<Share>,
    changes: Vec<Change>,
    /// Сколько людей пришло за последний день.
    arrived: Vec<i64>,
    supply: Supply,
}

fn fraction(share: Share) -> f64 {
    share.raw() as f64 / Share::SCALE as f64
}

/// Число для рядов и весов причин.
fn millionths(value: f64) -> i64 {
    (value * Share::SCALE as f64).round() as i64
}

fn holding(account: StockAccountId, good: GoodId) -> HoldingRef {
    HoldingRef {
        book: GoodId::BOOK,
        account: account.0,
        asset: good.0,
    }
}

fn context(phase: Phase) -> PostCtx {
    PostCtx {
        module: Module::Military,
        phase,
    }
}

/// Ошибка числа на счёте подразделения.
fn number<A: Asset>(formation: &Formation) -> impl Fn(NumError) -> BookError {
    let account = formation.key.clone();
    move |source| BookError::Number {
        book: A::BOOK,
        account: account.clone(),
        source,
    }
}

impl Forces {
    pub(crate) fn new(
        setup: &ForcesSetup,
        command: Option<&CommandSetup>,
        date: SimDate,
        goods: &Book<GoodId>,
        people: &Book<PersonClassId>,
    ) -> Self {
        let ids = setup.organization.formations().iter().map(|(id, _)| id);
        let state = State {
            units: ids.map(|id| Unit::new(setup, id)).collect(),
            organization: setup.organization.clone(),
        };
        let command = command.map(|setup| Command::new(&setup.rules, state.units.len()));
        Self::assemble(setup, state, command, date, goods, people)
    }

    /// `command` — правила командования и раздел штабов, если они в мире есть.
    pub(crate) fn restore(
        setup: &ForcesSetup,
        command: Option<(&CommandSetup, &[u8])>,
        bytes: &[u8],
        date: SimDate,
        goods: &Book<GoodId>,
        people: &Book<PersonClassId>,
    ) -> Result<Self, String> {
        let state: State = postcard::from_bytes(bytes).map_err(|e| e.to_string())?;
        setup.check(&state.organization, goods.accounts(), people.accounts())?;
        let fits = state.units.len() == state.organization.formations().len()
            && state.units.iter().all(|(_, unit)| unit.fits(setup));
        if !fits {
            return Err("состояние подразделений не совпадает со сценарием".to_owned());
        }
        let shape = [
            state.units.len(),
            setup.rules.recruits.len(),
            setup.norms.equipment.len(),
        ];
        let command = command.map(|(setup, bytes)| Command::restore(&setup.rules, bytes, shape));
        let command = command.transpose()?;
        Ok(Self::assemble(setup, state, command, date, goods, people))
    }

    fn assemble(
        setup: &ForcesSetup,
        state: State,
        command: Option<Command>,
        date: SimDate,
        goods: &Book<GoodId>,
        people: &Book<PersonClassId>,
    ) -> Self {
        let count = state.units.len();
        let mut activity = vec![Vec::new(); count];
        for patch in &setup.activity {
            activity[patch.formation.index()].push(*patch);
        }
        let mut forces = Self {
            types: setup.types.clone(),
            norms: setup.norms.clone(),
            rules: setup.rules.clone(),
            armies: setup.armies.clone(),
            activity,
            structure: state.organization.structure(date),
            state,
            command,
            strengths: Vec::new(),
            targets: Rows::default(),
            abilities: Vec::new(),
            levels: Vec::new(),
            changes: vec![Change::default(); count],
            arrived: vec![0; count],
            supply: Supply::new(count, setup.norms.stocks.len()),
        };
        forces.levels = forces.levels_on(date);
        forces.refresh(goods, people);
        forces.abilities = forces.assess();
        forces
    }

    pub fn norms(&self) -> &Norms {
        &self.norms
    }

    pub fn rules(&self) -> &StateRules {
        &self.rules
    }

    pub fn organization(&self) -> &Organization {
        &self.state.organization
    }

    /// Сколько запаса подразделение хочет держать, по товарам из `Norms::stocks`.
    pub fn targets(&self, id: FormationId) -> &[Target] {
        &self.targets[id]
    }

    pub fn state(&self, id: FormationId) -> &FormationState {
        &self.state.units[id].state
    }

    pub fn ability(&self, id: FormationId) -> &Ability {
        &self.abilities[id.index()]
    }

    pub(crate) fn encode(&self) -> Vec<u8> {
        postcard::to_allocvec(&self.state).expect("состояние всегда можно записать")
    }

    /// Порядок значений, которые отдаёт `write_row`.
    pub(crate) fn series(&self) -> Vec<SeriesKey> {
        let mut metrics = vec![Metric::Ability];
        metrics.extend(Factor::ALL.map(Metric::Factor));
        metrics.extend(Term::ALL.map(Metric::Term));
        metrics.extend([Metric::Activity, Metric::Focus, Metric::Arrived]);
        let mut keys = Vec::new();
        for (id, formation) in self.state.organization.formations().iter() {
            let subject = Subject::Formation(id);
            keys.extend(metrics.iter().map(|metric| SeriesKey {
                subject,
                metric: *metric,
            }));
            for stock in &self.norms.stocks {
                let subject = Subject::Holding(holding(formation.goods, stock.good));
                keys.extend(
                    [Metric::Received, Metric::Used].map(|metric| SeriesKey { subject, metric }),
                );
            }
        }
        keys
    }

    pub(crate) fn write_row(&self, row: &mut Vec<i64>) {
        for id in self.ids() {
            let ability = self.ability(id);
            let change = &self.changes[id.index()];
            row.push(millionths(ability.value));
            row.extend(ability.factors.map(millionths));
            row.extend(Term::ALL.map(|term| millionths(change.get(term))));
            row.extend([
                self.levels[id.index()].raw(),
                self.state(id).focus as i64,
                self.arrived[id.index()],
            ]);
            let stocks = 0..self.norms.stocks.len();
            row.extend(stocks.flat_map(|index| self.supply.turnover(id, index)));
        }
    }

    fn formation(&self, id: FormationId) -> &Formation {
        &self.state.organization.formations()[id]
    }

    fn ids(&self) -> impl Iterator<Item = FormationId> + use<> {
        (0..self.state.units.len()).map(FormationId::from_index)
    }

    fn levels_on(&self, date: SimDate) -> Vec<Share> {
        let level = |id: FormationId| {
            let mut patches = self.activity[id.index()].iter();
            patches
                .find(|patch| (patch.from..=patch.until).contains(&date))
                .map_or(Share::ZERO, |patch| patch.level)
        };
        self.ids().map(level).collect()
    }

    /// Пересчитывает то, что следует из книг и структуры: наличие и нормы запаса.
    fn refresh(&mut self, goods: &Book<GoodId>, people: &Book<PersonClassId>) {
        let formations = self.state.organization.formations();
        self.strengths
            .resize_with(formations.len(), Strength::default);
        for ((_, formation), strength) in formations.iter().zip(&mut self.strengths) {
            strength.people.clear();
            strength.people.resize(self.rules.recruits.len(), 0);
            for (class, count) in people.holdings(formation.people) {
                strength.people[class.index()] = count.raw();
            }
            let machines = |good: GoodId| goods.balance(formation.goods, good).units();
            let classes = || self.norms.equipment.iter().map(|(_, class)| class);
            strength.ready.clear();
            let ready = classes().map(|class| machines(class.ready));
            strength.ready.extend(ready);
            strength.broken.clear();
            let broken = classes().map(|class| machines(class.broken));
            strength.broken.extend(broken);
        }
        let full = |_| Share::ONE;
        let full = self.norms.demand(&self.structure, &self.strengths, full);
        self.targets = self.norms.targets(&full, self.strengths.len());
    }

    /// Способность каждого подразделения по нынешнему наличию и состоянию.
    fn assess(&self) -> Vec<Ability> {
        let ability = |id: FormationId| {
            let staff = &self.norms.establishments[self.formation(id).establishment];
            let strength = &self.strengths[id.index()];
            self.rules
                .ability(&self.norms, staff, strength, self.state(id))
        };
        self.ids().map(ability).collect()
    }

    /// Начало дня: кто кому подчинён сегодня.
    pub(crate) fn open_day(&mut self, date: SimDate) {
        self.structure = self.state.organization.structure(date);
    }

    /// P15: у части людей закончилась служба.
    pub(crate) fn discharge(&mut self, people: &mut Book<PersonClassId>) -> Result<(), BookError> {
        let State {
            organization,
            units,
        } = &mut self.state;
        for (id, formation) in organization.formations().iter() {
            let army = self
                .armies
                .iter()
                .find(|army| army.state == formation.state);
            let home = army
                .expect("у каждой страны с войсками есть запись об армии")
                .home;
            for ((class, yearly), carry) in self.norms.leave.iter().zip(&mut units[id].left) {
                let count = people.balance(formation.people, *class).raw();
                let leaving = i128::from(count) * i128::from(yearly.raw());
                let leaving = carry.take(leaving, YEAR);
                let leaving = leaving.map_err(number::<PersonClassId>(formation))?;
                if leaving > 0 {
                    let posting = Posting {
                        kind: PostingKind::Export,
                        from: formation.people,
                        to: Some(home),
                        asset: *class,
                        amount: Amount::from_raw(leaving),
                    };
                    people.post(context(Phase::Effect), &posting)?;
                }
            }
        }
        Ok(())
    }

    /// Чем заняться прежде всего на этой неделе.
    fn choose_tasks(&mut self, date: SimDate, journal: &mut Journal) {
        for id in self.ids() {
            let staff = &self.norms.establishments[self.formation(id).establishment];
            let strength = &self.strengths[id.index()];
            let choice = self
                .rules
                .choose(&self.norms, staff, strength, self.state(id));
            if let Some((to, factor, gain)) = choice {
                let cause = CauseLink {
                    source: CauseRef::Factor(factor),
                    role: CauseRole::Trigger,
                    weight: millionths(gain).max(1),
                };
                let (kind, subject) = (EventKind::FocusChanged { to }, Subject::Formation(id));
                journal.event(date, Phase::Planning, kind, subject, vec![cause]);
                self.state.units[id].state.focus = to;
            }
        }
    }

    /// P45: как день изменил подготовку, организованность, усталость и обеспеченность.
    pub(crate) fn live(&mut self, people: &System<PersonClassId>) {
        let recruit = |training: &f64| Arrival {
            count: 0,
            training: *training,
            cohesion: 0.0,
        };
        let mut day = Day {
            arrived: self.rules.recruits.iter().map(recruit).collect(),
            ..Day::default()
        };
        for id in self.ids() {
            let formation = &self.state.organization.formations()[id];
            let staff = &self.norms.establishments[formation.establishment];
            let strength = &self.strengths[id.index()];
            day.activity = fraction(self.levels[id.index()]);
            for (class, arrival) in day.arrived.iter_mut().enumerate() {
                let class = PersonClassId::from_index(class);
                arrival.count = people.received(formation.people, class);
            }
            self.arrived[id.index()] = day.arrived.iter().map(|arrival| arrival.count).sum();
            day.fed.clear();
            day.fed.extend_from_slice(self.supply.fed(id));
            let training = self.abilities[id.index()][Factor::Training];
            let state = &mut self.state.units[id].state;
            self.changes[id.index()] = state.step(&self.rules, staff, strength, &day, training);
        }
    }

    /// P45: часть исправных машин ломается, часть неисправных возвращается из ремонта.
    pub(crate) fn wear(&mut self, goods: &mut Book<GoodId>) -> Result<(), BookError> {
        for id in self.ids() {
            let formation = &self.state.organization.formations()[id];
            let activity = i128::from(self.levels[id.index()].raw());
            let staff = &self.norms.establishments[formation.establishment];
            let repairers = self
                .norms
                .repair_manning(staff, &self.strengths[id.index()]);
            let unit = &mut self.state.units[id];
            let pace = i128::from(repairers.raw()) * i128::from(unit.state.effort(Focus::Repair));
            let carries = unit.broken.iter_mut().zip(&mut unit.repaired);
            for ((_, class), (broken, repaired)) in self.norms.equipment.iter().zip(carries) {
                let count = |good: GoodId| i128::from(goods.balance(formation.goods, good).units());
                let rest = i128::from(class.wear_rest.raw());
                let active = i128::from(class.wear_active.raw());
                let wear = rest * (i128::from(Share::SCALE) - activity) + active * activity;
                let days = i64::from(class.repair_days) * FormationState::PACE * Share::SCALE;
                // Если срок короче дня, все неисправные машины возвращаются за день.
                let pace = pace.min(i128::from(days));
                let failed = broken.take(count(class.ready) * wear, WEAR);
                let fixed = repaired.take(count(class.broken) * pace, days);
                let whole = |count: Result<i64, NumError>| {
                    let count = count.and_then(Qty::whole);
                    count.map_err(number::<GoodId>(formation))
                };
                let (failed, fixed) = (whole(failed)?, whole(fixed)?);
                if failed > Qty::ZERO || fixed > Qty::ZERO {
                    goods.transform(
                        context(Phase::State),
                        formation.goods,
                        &[(class.ready, failed), (class.broken, fixed)],
                        &[(class.broken, failed), (class.ready, fixed)],
                    )?;
                }
            }
        }
        Ok(())
    }

    /// Конец дня для войск: наличие, нормы и способность, сверка способности со слагаемыми.
    pub(crate) fn close_day(
        &mut self,
        goods: &Book<GoodId>,
        people: &Book<PersonClassId>,
    ) -> Result<(), ForcesError> {
        self.refresh(goods, people);
        let abilities = self.assess();
        let before = std::mem::replace(&mut self.abilities, abilities);
        for id in self.ids() {
            let (before, change) = (&before[id.index()], &self.changes[id.index()]);
            check_terms(before, self.ability(id), change).map_err(|(factor, gap)| ForcesError {
                formation: self.formation(id).key.clone(),
                factor,
                gap,
            })?;
        }
        Ok(())
    }
}

/// Сумма слагаемых обязана равняться изменению величины.
fn check_terms(before: &Ability, after: &Ability, change: &Change) -> Result<(), (Factor, f64)> {
    for factor in [Factor::Training, Factor::Cohesion, Factor::Freshness] {
        let terms = Term::ALL.into_iter().filter(|term| term.factor() == factor);
        let sum: f64 = terms.map(|term| change.get(term)).sum();
        let gap = after[factor] - before[factor] - sum;
        if gap.is_nan() || gap.abs() > TERM_ERROR {
            return Err((factor, gap));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_without_a_term_is_noticed() {
        let before = Ability {
            value: 0.5,
            factors: [0.5; 6],
        };
        let mut after = before;
        after.factors[Factor::Cohesion as usize] = 0.6;
        let mut change = Change {
            cohesion_people: -0.1,
            cohesion_bond: 0.2,
            ..Change::default()
        };
        assert_eq!(check_terms(&before, &after, &change), Ok(()));
        change.cohesion_bond = 0.2 + 1e-8;
        let (factor, gap) = check_terms(&before, &after, &change).unwrap_err();
        assert!(factor == Factor::Cohesion && (gap + 1e-8).abs() < 1e-12);
        change.cohesion_bond = f64::NAN;
        assert!(check_terms(&before, &after, &change).is_err());
    }
}
