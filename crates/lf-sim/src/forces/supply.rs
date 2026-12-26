//! Снабжение войск: заявки, выдача со складов, расход и причины нехватки.

use super::command::Command;
use super::{Forces, context, holding, number};
use crate::system::System;
use lf_core::book::{Book, BookError, Posting, PostingKind};
use lf_core::date::SimDate;
use lf_core::id::{EpisodeId, FormationId, GoodId, PersonClassId, Rows, StockAccountId};
use lf_core::journal::{CauseLink, CauseRef, CauseRole, EpisodeKind, Journal, Subject};
use lf_core::num::{Amount, NumError, allocate};
use lf_core::phase::Phase;
use lf_military::supply::{Demand, Norms};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Нехватка на складе, из-за которой подразделение получило меньше, чем просило.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Debt {
    source: EpisodeId,
    /// Какая часть дневной потребности не покрыта.
    amount: i64,
}

/// Снабжение внутри одного дня. Столбцы идут в порядке `Norms::stocks`.
pub(super) struct Supply {
    demand: Demand,
    requested: Rows<FormationId, i64>,
    granted: Rows<FormationId, i64>,
    /// Израсходовано и нужно.
    fed: Rows<FormationId, (i64, i64)>,
}

impl Supply {
    pub fn new(count: usize, width: usize) -> Self {
        Self {
            demand: Demand::default(),
            requested: Rows::new(count, width),
            granted: Rows::new(count, width),
            fed: Rows::new(count, width),
        }
    }

    /// Получено от снабжающего и израсходовано за день.
    pub fn turnover(&self, id: FormationId, index: usize) -> [i64; 2] {
        [self.granted[id][index], self.fed[id][index].0]
    }

    pub fn fed(&self, id: FormationId) -> &[(i64, i64)] {
        &self.fed[id]
    }

    /// Чего подразделению не выдали против дневной потребности. Нет, если заявка выполнена.
    fn unpaid(&self, id: FormationId, index: usize) -> Option<i64> {
        let granted = self.granted[id][index];
        let left = self.requested[id][index] - granted;
        let need = self.demand.total(id, index);
        (left > 0).then(|| left.min(need - granted).max(0))
    }
}

/// Делит то, чего не хватает на всех: сначала между первыми, потом между остальными.
fn ration(free: i64, wanted: &[i64], first: &[bool]) -> Result<Vec<i64>, NumError> {
    let part = |urgent: bool| -> Vec<i64> {
        let pairs = wanted.iter().zip(first);
        let amounts = pairs.map(|(amount, first)| if *first == urgent { *amount } else { 0 });
        amounts.collect()
    };
    let urgent = part(true);
    let total: i128 = urgent.iter().copied().map(i128::from).sum();
    let given = i64::try_from(total.min(i128::from(free))).expect("не больше остатка на складе");
    let shares = allocate(given, &urgent)?;
    let others = allocate(free - given, &part(false))?;
    Ok(shares.iter().zip(others).map(|(a, b)| a + b).collect())
}

impl Forces {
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

    /// P25: сколько подразделение истратит сегодня и сколько просит у того, кто его снабжает.
    /// По понедельникам оно решает, чем заняться прежде всего.
    pub(crate) fn plan(
        &mut self,
        date: SimDate,
        goods: &Book<GoodId>,
        people: &Book<PersonClassId>,
        journal: &mut Journal,
    ) {
        self.refresh(goods, people);
        self.levels = self.levels_on(date);
        if date.weekday() == 0 {
            self.choose_tasks(date, journal);
        }
        let level = |id: FormationId| self.levels[id.0 as usize];
        let demand = self.norms.demand(&self.structure, &self.strengths, level);
        let mut supply = Supply::new(self.strengths.len(), self.norms.stocks.len());
        supply.demand = demand;
        for id in self.ids() {
            let account = self.formation(id).goods;
            for (index, stock) in self.norms.stocks.iter().enumerate() {
                let have = goods.balance(account, stock.good).raw();
                supply.requested[id][index] = (self.targets[id][index].total() - have).max(0);
            }
        }
        self.supply = supply;
    }

    /// P30: каждый склад выдаёт по заявкам то, что лежало на нём утром, кроме собственного запаса.
    /// Полученное сегодня он раздаст завтра. Если на всех не хватает, первыми получают те, кого
    /// приказано снабжать раньше остальных.
    pub(crate) fn hand_out(&mut self, goods: &mut Book<GoodId>) -> Result<(), BookError> {
        let urgent = self.command.as_ref().map(Command::urgent);
        let urgent = urgent.unwrap_or_default();
        for supplier in self.ids() {
            let juniors = self.structure.supplied(supplier);
            if juniors.is_empty() {
                continue;
            }
            let holder = &self.state.organization.formations()[supplier];
            for (index, stock) in self.norms.stocks.iter().enumerate() {
                let wanted = juniors.iter().map(|id| self.supply.requested[*id][index]);
                let wanted: Vec<i64> = wanted.collect();
                let total: i128 = wanted.iter().copied().map(i128::from).sum();
                let have = goods.balance(holder.goods, stock.good).raw();
                let free = (have - self.targets[supplier][index].own).max(0);
                let shares = if total <= i128::from(free) {
                    wanted
                } else {
                    let first = juniors.iter().map(|id| urgent.contains(id));
                    let first: Vec<bool> = first.collect();
                    ration(free, &wanted, &first).map_err(number::<GoodId>(holder))?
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
                let (used, need) = self.spend(id, index, &mut goods.book)?;
                self.supply.fed[id][index] = (used, need);

                let juniors = self.structure.supplied(id).iter();
                let unpaid: Vec<(FormationId, i64)> = juniors
                    .filter_map(|id| Some((*id, self.supply.unpaid(*id, index)?)))
                    .collect();
                // Склад мог опустеть и из-за вчерашней недостачи, если сегодня ему выдали всё.
                let today = debts[id][index];
                let before = std::mem::replace(&mut self.state.units[id].debts[index], today);
                let account = self.formation(id).goods;
                let holding = Subject::Holding(holding(account, good));
                let kind = EpisodeKind::AccountDeficit;
                if need == used && unpaid.is_empty() {
                    journal.close(kind, holding, date);
                    continue;
                }
                let missing = need - used + unpaid.iter().map(|(_, amount)| amount).sum::<i64>();
                let debt = today.or(before).map(|debt| CauseLink {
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

    /// Дневной расход одного товара. Возвращает, сколько израсходовано и сколько было нужно.
    fn spend(
        &mut self,
        id: FormationId,
        index: usize,
        goods: &mut Book<GoodId>,
    ) -> Result<(i64, i64), BookError> {
        let good = self.norms.stocks[index].good;
        let formation = &self.state.organization.formations()[id];
        let carry = &mut self.state.units[id].spent[index];
        let need = carry.take(self.supply.demand.own[id][index], Norms::SCALE);
        let need = need.map_err(number::<GoodId>(formation))?;
        let used = need.min(goods.balance(formation.goods, good).raw());
        if used > 0 {
            let posting = Posting {
                kind: PostingKind::Consume,
                from: formation.goods,
                to: None,
                asset: good,
                amount: Amount::from_raw(used),
            };
            goods.post(context(Phase::Consumption), &posting)?;
        }
        Ok((used, need))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_are_served_in_full() {
        let wanted = [80, 60, 40];
        let share = |free, first: [bool; 3]| ration(free, &wanted, &first).unwrap();
        assert_eq!(share(100, [false, true, false]), [27, 60, 13]);
        assert_eq!(share(50, [false, true, false]), [0, 50, 0]);
        assert_eq!(share(70, [true, true, false]), [40, 30, 0]);
        // Без очереди нехватку делят поровну, как и раньше.
        assert_eq!(share(90, [false; 3]), allocate(90, &wanted).unwrap());
    }
}
