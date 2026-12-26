//! Поток: регулярное движение актива. Единственная механика этапа 1.

use lf_core::book::{Asset, PostingKind};
use lf_core::date::SimDate;
use lf_core::id::PeopleAccountId;
use lf_core::num::{Carry, NumError};
use lf_core::phase::Phase;
use serde::{Deserialize, Serialize};

/// За какой срок задана норма потока.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Per {
    Day,
    Week,
    Month,
    /// В день на каждую тысячу человек на счёте людей.
    ThousandPeople(PeopleAccountId),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(bound = "")]
pub struct FlowDef<A: Asset> {
    pub key: String,
    pub name: String,
    pub kind: PostingKind,
    pub from: A::Account,
    pub to: Option<A::Account>,
    pub asset: A,
    pub amount: A::Amount,
    pub per: Per,
    /// Первый день потока. Пусто: идёт с начала сценария.
    pub starts: Option<SimDate>,
    /// Первый день без потока.
    pub stops: Option<SimDate>,
    /// Меньшее число обслуживается раньше.
    pub priority: u8,
    /// Наибольшее случайное отклонение дневного плана, тысячные доли.
    pub jitter: u16,
}

impl<A: Asset> FlowDef<A> {
    pub fn runs_on(&self, date: SimDate) -> bool {
        self.starts.is_none_or(|day| day <= date) && self.stops.is_none_or(|day| day > date)
    }
}

pub fn phase_of(kind: PostingKind) -> Phase {
    match kind {
        PostingKind::Import | PostingKind::Export => Phase::Open,
        PostingKind::Transfer => Phase::Logistics,
        PostingKind::Consume => Phase::Consumption,
        PostingKind::Transform => Phase::State,
    }
}

impl Per {
    /// План на день. Недельная и месячная норма делится так, что сумма за срок точна.
    pub fn planned(
        self,
        amount: i64,
        date: SimDate,
        headcount: &[i64],
        carry: &mut Carry,
    ) -> Result<i64, NumError> {
        let part = |number: u32, count: u32| {
            let until = |k: u32| i128::from(amount) * i128::from(k) / i128::from(count);
            i64::try_from(until(number) - until(number - 1)).map_err(|_| NumError::Overflow)
        };
        match self {
            Self::Day => Ok(amount),
            Self::Week => part(date.weekday() + 1, 7),
            Self::Month => part(date.ymd().2, date.days_in_month()),
            Self::ThousandPeople(account) => {
                let people = headcount[account.0 as usize];
                carry.take(i128::from(amount) * i128::from(people), 1000)
            }
        }
    }

    /// Средняя дневная величина нормы, нужна для веса причины.
    pub fn daily_average(self, amount: i64, date: SimDate, headcount: &[i64]) -> i64 {
        let amount = i128::from(amount);
        let average = match self {
            Self::Day => amount,
            Self::Week => amount / 7,
            Self::Month => amount / i128::from(date.days_in_month()),
            Self::ThousandPeople(account) => {
                amount * i128::from(headcount[account.0 as usize]) / 1000
            }
        };
        i64::try_from(average).unwrap_or(i64::MAX)
    }
}
