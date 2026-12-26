//! Потребности войск: сколько тратят люди и техника за день и сколько запаса держать.

use crate::org::{Establishment, Status, Structure};
use lf_core::id::{
    EquipmentId, EstablishmentId, FormationId, GoodId, Id, PersonClassId, Rows, Table,
};
use lf_core::num::{Amount, Qty, Share, divide};
use serde::{Deserialize, Serialize};

/// Класс техники. Исправная и неисправная техника — два вида товара, поломка превращает один в
/// другой.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Equipment {
    pub key: String,
    pub name: String,
    pub ready: GoodId,
    pub broken: GoodId,
    /// Доля исправных машин, которая ломается за день в покое.
    pub wear_rest: Share,
    /// То же при полном участии.
    pub wear_active: Share,
    pub repair_days: u32,
    /// Насколько этот класс важен для способности подразделения.
    pub weight: Share,
}

/// Кто тратит товар.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Consumer {
    ThousandPeople,
    /// Одна исправная машина.
    Equipment(EquipmentId),
}

/// Расход одного потребителя за день.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Use {
    pub good: GoodId,
    pub by: Consumer,
    pub rest: Qty,
    pub active: Qty,
}

/// Сколько запаса держать, в днях полного участия.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stock {
    pub good: GoodId,
    /// Для собственных нужд.
    pub days: u32,
    /// Для всех, кого подразделение снабжает.
    pub depot_days: u32,
}

/// Штаты и нормы. Числа приходят из сценария.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Norms {
    pub equipment: Table<EquipmentId, Equipment>,
    pub establishments: Table<EstablishmentId, Establishment>,
    pub uses: Vec<Use>,
    /// Товары, которыми снабжают войска. Порядок задаёт порядок товаров во всех ответах.
    pub stocks: Vec<Stock>,
    /// Доля людей каждой категории, которая уходит со службы за год.
    pub leave: Vec<(PersonClassId, Share)>,
    /// Кто ремонтирует технику. Их нехватка замедляет ремонт.
    pub repairers: Option<PersonClassId>,
}

/// Сколько людей и техники сейчас есть.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Strength {
    /// По видам людей.
    pub people: Vec<i64>,
    /// Исправных и неисправных машин, по классам.
    pub ready: Vec<i64>,
    pub broken: Vec<i64>,
}

/// Расход за день, умноженный на `Norms::SCALE`. Столбцы идут в порядке `Norms::stocks`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Demand {
    pub own: Rows<FormationId, i128>,
    /// Расход всех, кого подразделение снабжает прямо или через другие штабы.
    pub below: Rows<FormationId, i128>,
}

impl Demand {
    /// Нужно самому подразделению и всем, кого оно снабжает, в наименьших долях товара.
    pub fn total(&self, id: FormationId, good: usize) -> i64 {
        whole(self.own[id][good] + self.below[id][good])
    }
}

/// Сколько товара держать, в наименьших долях.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Target {
    /// Собственный запас. Подчинённым он не выдаётся.
    pub own: i64,
    /// Запас для всех, кого подразделение снабжает.
    pub depot: i64,
}

impl Target {
    pub fn total(self) -> i64 {
        self.own.saturating_add(self.depot)
    }
}

/// Число долей товара с округлением вверх.
fn whole(scaled: i128) -> i64 {
    let (whole, _) = divide(scaled + i128::from(Norms::SCALE - 1), Norms::SCALE);
    i64::try_from(whole).unwrap_or(i64::MAX)
}

static NOTHING: Establishment = Establishment {
    key: String::new(),
    name: String::new(),
    people: Vec::new(),
    equipment: Vec::new(),
};

impl Norms {
    /// Что положено подразделению. Тому, кого расформировывают, уже ничего.
    pub fn staff(&self, establishment: EstablishmentId, status: Status) -> &Establishment {
        match status {
            Status::Disbanding => &NOTHING,
            _ => &self.establishments[establishment],
        }
    }

    /// Во сколько раз числа `Demand` больше наименьшей доли товара: дробь нельзя потерять.
    pub const SCALE: i64 = 1_000_000_000;

    /// Укомплектованность ремонтниками. Если сценарий их не назвал, ремонт идёт в полную силу.
    pub fn repair_manning(&self, staff: &Establishment, strength: &Strength) -> Share {
        let mut rows = staff.people.iter();
        let row = rows.find(|(class, _)| Some(*class) == self.repairers);
        let Some((class, places)) = row else {
            return Share::ONE;
        };
        let present = strength.people[class.index()].min(*places);
        let share = i128::from(present) * i128::from(Share::SCALE) / i128::from(*places);
        Share::from_raw(i64::try_from(share).expect("доля не больше единицы"))
    }

    /// Расход всех подразделений за день при заданном участии каждого.
    pub fn demand(
        &self,
        structure: &Structure,
        strengths: &[Strength],
        activity: impl Fn(FormationId) -> Share,
    ) -> Demand {
        let width = self.stocks.len();
        let mut own = Rows::new(strengths.len(), width);
        for (index, strength) in strengths.iter().enumerate() {
            let id = FormationId::from_index(index);
            self.daily(strength, activity(id), &mut own[id]);
        }
        let mut below: Rows<FormationId, i128> = Rows::new(strengths.len(), width);
        for id in structure.supply_chain().into_iter().rev() {
            if let Some(supplier) = structure.supplier(id) {
                for good in 0..width {
                    let need = own[id][good] + below[id][good];
                    below[supplier][good] += need;
                }
            }
        }
        Demand { own, below }
    }

    fn daily(&self, strength: &Strength, activity: Share, needs: &mut [i128]) {
        let one = i128::from(Share::SCALE);
        let activity = i128::from(activity.raw());
        let people: i64 = strength.people.iter().sum();
        for (stock, need) in self.stocks.iter().zip(needs) {
            let uses = self.uses.iter().filter(|norm| norm.good == stock.good);
            let uses = uses.map(|norm| {
                let rest = i128::from(norm.rest.raw()) * (one - activity);
                let rate = rest + i128::from(norm.active.raw()) * activity;
                let thousandths = match norm.by {
                    Consumer::ThousandPeople => i128::from(people),
                    Consumer::Equipment(id) => i128::from(strength.ready[id.index()]) * 1000,
                };
                rate * thousandths
            });
            *need = uses.sum();
        }
    }

    /// Сколько товара держать каждому подразделению. `full` — расход при полном участии всех.
    pub fn targets(&self, full: &Demand, count: usize) -> Rows<FormationId, Target> {
        let mut targets: Rows<FormationId, Target> = Rows::new(count, self.stocks.len());
        for id in (0..count).map(FormationId::from_index) {
            for (index, stock) in self.stocks.iter().enumerate() {
                targets[id][index] = Target {
                    own: whole(full.own[id][index] * i128::from(stock.days)),
                    depot: whole(full.below[id][index] * i128::from(stock.depot_days)),
                };
            }
        }
        targets
    }
}
