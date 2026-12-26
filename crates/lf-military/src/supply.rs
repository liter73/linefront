//! Потребности войск: сколько тратят люди и техника за день и сколько запаса держать.

use crate::org::{Establishment, Structure};
use lf_core::id::{EquipmentId, EstablishmentId, GoodId, Id, PersonClassId, Table};
use lf_core::num::{Amount, Qty, Share};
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

/// Сколько людей и исправной техники сейчас есть.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Strength {
    pub people: i64,
    /// Машин каждого класса.
    pub ready: Vec<i64>,
}

impl Norms {
    /// Во сколько раз числа `daily` больше наименьшей доли товара.
    pub const SCALE: i64 = 1_000_000_000;

    /// Расход за день по товарам из `stocks`, умноженный на `SCALE`: дробь нельзя потерять.
    pub fn daily(&self, strength: &Strength, activity: Share) -> Vec<i128> {
        let one = i128::from(Share::ONE.raw());
        let activity = i128::from(activity.raw());
        let need = |stock: &Stock| {
            let uses = self.uses.iter().filter(|norm| norm.good == stock.good);
            uses.map(|norm| {
                let rest = i128::from(norm.rest.raw()) * (one - activity);
                let rate = rest + i128::from(norm.active.raw()) * activity;
                let thousandths = match norm.by {
                    Consumer::ThousandPeople => i128::from(strength.people),
                    Consumer::Equipment(id) => i128::from(strength.ready[id.index()]) * 1000,
                };
                rate * thousandths
            })
            .sum()
        };
        self.stocks.iter().map(need).collect()
    }

    /// Сколько товара каждое подразделение хочет держать, в наименьших долях. Первый номер —
    /// подразделение, второй — товар из `stocks`.
    pub fn targets(&self, structure: &Structure, strengths: &[Strength]) -> Vec<Vec<i64>> {
        let own: Vec<Vec<i128>> = strengths
            .iter()
            .map(|strength| self.daily(strength, Share::ONE))
            .collect();
        // Расход всех, кого подразделение снабжает прямо или через другие штабы.
        let mut below = vec![vec![0i128; self.stocks.len()]; own.len()];
        for id in structure.supply_chain().into_iter().rev() {
            if let Some(supplier) = structure.supplier(id) {
                for good in 0..self.stocks.len() {
                    let need = own[id.index()][good] + below[id.index()][good];
                    below[supplier.index()][good] += need;
                }
            }
        }
        let scale = i128::from(Self::SCALE);
        let target = |(stock, (own, below)): (&Stock, (&i128, &i128))| {
            let need = own * i128::from(stock.days) + below * i128::from(stock.depot_days);
            i64::try_from((need + scale - 1) / scale).unwrap_or(i64::MAX)
        };
        own.iter()
            .zip(&below)
            .map(|(own, below)| {
                let needs = own.iter().zip(below);
                self.stocks.iter().zip(needs).map(target).collect()
            })
            .collect()
    }
}
