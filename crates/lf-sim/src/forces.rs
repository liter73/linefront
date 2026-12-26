//! Войска внутри мира: потребности, выдача со складов, расход, поломки и увольнение.
//!
//! Нормы описаны в `lf-military`, здесь они соединяются с книгами и днём. Людей, технику и запасы
//! хранят только книги.

use crate::scenario::{Activity, Army, ForcesSetup};
use crate::system::System;
use lf_core::book::{Asset, Book, BookError, PostCtx, Posting, PostingKind};
use lf_core::date::SimDate;
use lf_core::id::{EpisodeId, FormationId, GoodId, Id, PersonClassId, Rows, StockAccountId, Table};
use lf_core::journal::{CauseLink, CauseRef, CauseRole, EpisodeKind, HoldingRef, Journal, Subject};
use lf_core::num::{Amount, Carry, NumError, Qty, Share, allocate};
use lf_core::phase::{Module, Phase};
use lf_military::org::{Formation, Organization, Structure};
use lf_military::supply::{Demand, Norms, Strength, Target};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Знаменатель дневной доли увольнения.
const YEAR: i64 = 365 * Share::SCALE;
/// Знаменатель дневной доли поломок: доля, умноженная на участие.
const WEAR: i64 = Share::SCALE * Share::SCALE;

/// Что подразделение помнит между днями.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
struct Unit {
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

/// Нехватка на складе, из-за которой подразделение получило меньше, чем просило.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct Debt {
    source: EpisodeId,
    /// Какая часть дневной потребности не покрыта.
    amount: i64,
}

impl Unit {
    fn new(norms: &Norms) -> Self {
        let carries = |count: usize| vec![Carry::default(); count];
        Self {
            spent: carries(norms.stocks.len()),
            left: carries(norms.leave.len()),
            broken: carries(norms.equipment.len()),
            repaired: carries(norms.equipment.len()),
            debts: vec![None; norms.stocks.len()],
        }
    }

    fn fits(&self, norms: &Norms) -> bool {
        let Self {
            spent,
            left,
            broken,
            repaired,
            debts,
        } = self;
        [spent.len(), debts.len()] == [norms.stocks.len(); 2]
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

/// Снабжение внутри одного дня.
#[derive(Default)]
struct Supply {
    demand: Demand,
    requested: Rows<FormationId, i64>,
    granted: Rows<FormationId, i64>,
}

pub struct Forces {
    norms: Norms,
    armies: Vec<Army>,
    activity: Vec<Vec<Activity>>,
    state: State,
    /// Ниже то, что следует из книг и структуры.
    structure: Structure,
    strengths: Vec<Strength>,
    targets: Rows<FormationId, Target>,
    supply: Supply,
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
        date: SimDate,
        goods: &Book<GoodId>,
        people: &Book<PersonClassId>,
    ) -> Self {
        let count = setup.organization.formations().len();
        let state = State {
            organization: setup.organization.clone(),
            units: (0..count).map(|_| Unit::new(&setup.norms)).collect(),
        };
        Self::assemble(setup, state, date, goods, people)
    }

    pub(crate) fn restore(
        setup: &ForcesSetup,
        bytes: &[u8],
        date: SimDate,
        goods: &Book<GoodId>,
        people: &Book<PersonClassId>,
    ) -> Result<Self, String> {
        let state: State = postcard::from_bytes(bytes).map_err(|e| e.to_string())?;
        setup.check(&state.organization, goods.accounts(), people.accounts())?;
        let fits = state.units.len() == state.organization.formations().len()
            && state.units.iter().all(|(_, unit)| unit.fits(&setup.norms));
        if !fits {
            return Err("состояние подразделений не совпадает со сценарием".to_owned());
        }
        Ok(Self::assemble(setup, state, date, goods, people))
    }

    fn assemble(
        setup: &ForcesSetup,
        state: State,
        date: SimDate,
        goods: &Book<GoodId>,
        people: &Book<PersonClassId>,
    ) -> Self {
        let mut activity = vec![Vec::new(); state.units.len()];
        for patch in &setup.activity {
            activity[patch.formation.index()].push(*patch);
        }
        let mut forces = Self {
            norms: setup.norms.clone(),
            armies: setup.armies.clone(),
            activity,
            structure: state.organization.structure(date),
            state,
            strengths: Vec::new(),
            targets: Rows::default(),
            supply: Supply::default(),
        };
        forces.refresh(date, goods, people);
        forces
    }

    pub fn norms(&self) -> &Norms {
        &self.norms
    }

    pub fn organization(&self) -> &Organization {
        &self.state.organization
    }

    /// Сколько запаса подразделение хочет держать, по товарам из `Norms::stocks`.
    pub fn targets(&self, id: FormationId) -> &[Target] {
        &self.targets[id]
    }

    pub(crate) fn encode(&self) -> Vec<u8> {
        postcard::to_allocvec(&self.state).expect("состояние всегда можно записать")
    }

    fn formation(&self, id: FormationId) -> &Formation {
        &self.state.organization.formations()[id]
    }

    fn ids(&self) -> impl Iterator<Item = FormationId> + use<> {
        (0..self.state.units.len()).map(FormationId::from_index)
    }

    fn activity(&self, id: FormationId, date: SimDate) -> Share {
        let mut patches = self.activity.get(id.index()).into_iter().flatten();
        patches
            .find(|patch| (patch.from..=patch.until).contains(&date))
            .map_or(Share::ZERO, |patch| patch.level)
    }

    /// Пересчитывает то, что следует из книг и структуры: наличие и нормы запаса.
    fn refresh(&mut self, date: SimDate, goods: &Book<GoodId>, people: &Book<PersonClassId>) {
        self.structure = self.state.organization.structure(date);
        let formations = self.state.organization.formations();
        self.strengths
            .resize_with(formations.len(), Strength::default);
        for ((_, formation), strength) in formations.iter().zip(&mut self.strengths) {
            let holdings = people.holdings(formation.people).iter();
            strength.people = holdings.map(|(_, count)| count.raw()).sum();
            strength.ready.clear();
            let classes = self.norms.equipment.iter();
            let ready = classes.map(|(_, class)| goods.balance(formation.goods, class.ready));
            strength.ready.extend(ready.map(Qty::units));
        }
        let full = |_| Share::ONE;
        let full = self.norms.demand(&self.structure, &self.strengths, full);
        self.targets = self.norms.targets(&full, self.strengths.len());
    }

    /// Сколько ввоз может привезти сегодня: столько, сколько вчера вечером не хватало до нормы.
    pub(crate) fn ceilings(
        &self,
        goods: &System<GoodId>,
    ) -> BTreeMap<(StockAccountId, GoodId), i64> {
        let mut ceilings = BTreeMap::new();
        for id in self.ids() {
            let account = self.formation(id).goods;
            for (stock, target) in self.norms.stocks.iter().zip(&self.targets[id]) {
                let key = (account, stock.good);
                if goods.has_inflow(key) {
                    let have = goods.book.balance(account, stock.good).raw();
                    ceilings.insert(key, (target.total() - have).max(0));
                }
            }
        }
        ceilings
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

    /// P25: сколько подразделение истратит сегодня и сколько просит у того, кто его снабжает.
    pub(crate) fn plan(
        &mut self,
        date: SimDate,
        goods: &Book<GoodId>,
        people: &Book<PersonClassId>,
    ) {
        self.refresh(date, goods, people);
        let activity = |id| self.activity(id, date);
        let demand = self
            .norms
            .demand(&self.structure, &self.strengths, activity);
        let (count, width) = (self.strengths.len(), self.norms.stocks.len());
        let mut requested: Rows<FormationId, i64> = Rows::new(count, width);
        for id in self.ids() {
            let account = self.formation(id).goods;
            for (index, stock) in self.norms.stocks.iter().enumerate() {
                let have = goods.balance(account, stock.good).raw();
                requested[id][index] = (self.targets[id][index].total() - have).max(0);
            }
        }
        self.supply = Supply {
            demand,
            requested,
            granted: Rows::new(count, width),
        };
    }

    /// P30: каждый склад выдаёт по заявкам то, что лежало на нём утром, кроме собственного запаса.
    /// Полученное сегодня он раздаст завтра.
    pub(crate) fn hand_out(&mut self, goods: &mut Book<GoodId>) -> Result<(), BookError> {
        for supplier in self.ids() {
            let juniors = self.structure.supplied(supplier);
            if juniors.is_empty() {
                continue;
            }
            for (index, stock) in self.norms.stocks.iter().enumerate() {
                let wanted = juniors.iter().map(|id| self.supply.requested[*id][index]);
                let wanted: Vec<i64> = wanted.collect();
                let total: i128 = wanted.iter().copied().map(i128::from).sum();
                let have = goods.balance(self.formation(supplier).goods, stock.good);
                let free = (have.raw() - self.targets[supplier][index].own).max(0);
                let shares = if total <= i128::from(free) {
                    wanted
                } else {
                    let holder = self.formation(supplier);
                    allocate(free, &wanted).map_err(number::<GoodId>(holder))?
                };
                for (id, share) in juniors.iter().zip(shares) {
                    self.supply.granted[*id][index] = share;
                }
            }
        }
        for id in self.ids() {
            let Some(supplier) = self.structure.supplier(id) else {
                continue;
            };
            for (index, stock) in self.norms.stocks.iter().enumerate() {
                let granted = self.supply.granted[id][index];
                if granted > 0 {
                    let posting = Posting {
                        kind: PostingKind::Transfer,
                        from: self.formation(supplier).goods,
                        to: Some(self.formation(id).goods),
                        asset: stock.good,
                        amount: Amount::from_raw(granted),
                    };
                    goods.post(context(Phase::Logistics), &posting)?;
                }
            }
        }
        Ok(())
    }

    /// Чего подразделению не выдали против дневной потребности. Нет, если заявка выполнена.
    fn unpaid(&self, id: FormationId, index: usize) -> Option<i64> {
        let granted = self.supply.granted[id][index];
        let left = self.supply.requested[id][index] - granted;
        let need = self.supply.demand.total(id, index);
        (left > 0).then(|| left.min(need - granted).max(0))
    }

    /// P40: расход за день. Здесь же открываются и закрываются эпизоды нехватки: сначала у
    /// снабжающих, чтобы нехватка у подчинённого сослалась на нехватку на складе.
    pub(crate) fn consume(
        &mut self,
        date: SimDate,
        goods: &mut System<GoodId>,
        journal: &mut Journal,
    ) -> Result<(), BookError> {
        let (count, width) = (self.strengths.len(), self.norms.stocks.len());
        let mut debts: Rows<FormationId, Option<Debt>> = Rows::new(count, width);
        for id in self.structure.supply_chain() {
            for index in 0..width {
                let good = self.norms.stocks[index].good;
                let formation = &self.state.organization.formations()[id];
                let unit = &mut self.state.units[id];
                let need = unit.spent[index].take(self.supply.demand.own[id][index], Norms::SCALE);
                let need = need.map_err(number::<GoodId>(formation))?;
                let used = need.min(goods.book.balance(formation.goods, good).raw());
                if used > 0 {
                    let posting = Posting {
                        kind: PostingKind::Consume,
                        from: formation.goods,
                        to: None,
                        asset: good,
                        amount: Amount::from_raw(used),
                    };
                    goods.book.post(context(Phase::Consumption), &posting)?;
                }

                let account = formation.goods;
                let juniors = self.structure.supplied(id).iter();
                let unpaid: Vec<(FormationId, i64)> = juniors
                    .filter_map(|id| Some((*id, self.unpaid(*id, index)?)))
                    .collect();
                let missing = need - used + unpaid.iter().map(|(_, amount)| amount).sum::<i64>();
                // Склад мог опустеть и из-за вчерашней недостачи, если сегодня ему выдали всё.
                let before =
                    std::mem::replace(&mut self.state.units[id].debts[index], debts[id][index]);
                let holding = Subject::Holding(HoldingRef {
                    book: GoodId::BOOK,
                    account: account.0,
                    asset: good.0,
                });
                let kind = EpisodeKind::AccountDeficit;
                if need == used && unpaid.is_empty() {
                    journal.close(kind, holding, date);
                    continue;
                }
                let debt = debts[id][index].or(before).map(|debt| CauseLink {
                    source: CauseRef::Episode(debt.source),
                    role: CauseRole::Limit,
                    weight: debt.amount.max(1),
                });
                let mut causes: Vec<CauseLink> = debt.into_iter().collect();
                causes.extend(goods.flow_causes(account, good, journal));
                if causes.is_empty() {
                    causes.push(CauseLink {
                        source: CauseRef::Initial,
                        role: CauseRole::Limit,
                        weight: missing.max(1),
                    });
                }
                let source = journal.report(kind, holding, date, missing, &causes);
                for (junior, amount) in unpaid {
                    debts[junior][index] = Some(Debt { source, amount });
                }
            }
        }
        Ok(())
    }

    /// P45: часть исправных машин ломается, часть неисправных возвращается из ремонта.
    pub(crate) fn wear(
        &mut self,
        date: SimDate,
        goods: &mut Book<GoodId>,
        people: &Book<PersonClassId>,
    ) -> Result<(), BookError> {
        for id in self.ids() {
            let activity = i128::from(self.activity(id, date).raw());
            let formation = &self.state.organization.formations()[id];
            let manning = i128::from(self.repairers(formation, people).raw());
            let unit = &mut self.state.units[id];
            let account = formation.goods;
            let carries = unit.broken.iter_mut().zip(&mut unit.repaired);
            for ((_, class), (broken, repaired)) in self.norms.equipment.iter().zip(carries) {
                let count = |good: GoodId| i128::from(goods.balance(account, good).units());
                let wear = i128::from(class.wear_rest.raw())
                    * (i128::from(Share::SCALE) - activity)
                    + i128::from(class.wear_active.raw()) * activity;
                let days = i64::from(class.repair_days) * Share::SCALE;
                let failed = broken.take(count(class.ready) * wear, WEAR);
                let fixed = repaired.take(count(class.broken) * manning, days);
                let whole = |count: Result<i64, NumError>| {
                    count
                        .and_then(Qty::whole)
                        .map_err(number::<GoodId>(formation))
                };
                let (failed, fixed) = (whole(failed)?, whole(fixed)?);
                if failed > Qty::ZERO || fixed > Qty::ZERO {
                    goods.transform(
                        context(Phase::State),
                        account,
                        &[(class.ready, failed), (class.broken, fixed)],
                        &[(class.broken, failed), (class.ready, fixed)],
                    )?;
                }
            }
        }
        self.refresh(date, goods, people);
        Ok(())
    }

    /// Укомплектованность ремонтниками. Если сценарий их не назвал, ремонт идёт в полную силу.
    fn repairers(&self, formation: &Formation, people: &Book<PersonClassId>) -> Share {
        let staff = &self.norms.establishments[formation.establishment];
        let places = |class: PersonClassId| {
            let mut rows = staff.people.iter();
            rows.find(|(id, _)| *id == class).map(|(_, count)| *count)
        };
        let Some((class, places)) = self
            .norms
            .repairers
            .and_then(|class| Some((class, places(class)?)))
        else {
            return Share::ONE;
        };
        let present = people.balance(formation.people, class).raw().min(places);
        let share = i128::from(present) * i128::from(Share::SCALE) / i128::from(places);
        Share::from_raw(i64::try_from(share).expect("доля не больше единицы"))
    }
}
