//! Целые величины балансов и точное деление.

use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NumError {
    #[error("число не помещается в допустимый диапазон")]
    Overflow,
    #[error("«{0}» не является числом")]
    NotANumber(String),
    #[error("«{text}»: допустимо не более {max} знаков после точки")]
    TooPrecise { text: String, max: u32 },
    #[error("вес не может быть отрицательным")]
    NegativeWeight,
}

/// Величина, которая хранится целым числом наименьших долей.
pub trait Amount: Copy + Ord + fmt::Debug + fmt::Display + Default + Send + Sync {
    /// Сколько десятичных знаков скрыто в целом числе.
    const DECIMALS: u32;
    const ZERO: Self;

    fn raw(self) -> i64;
    fn from_raw(raw: i64) -> Self;

    fn checked_add(self, other: Self) -> Result<Self, NumError> {
        self.raw()
            .checked_add(other.raw())
            .map(Self::from_raw)
            .ok_or(NumError::Overflow)
    }

    fn checked_sub(self, other: Self) -> Result<Self, NumError> {
        self.raw()
            .checked_sub(other.raw())
            .map(Self::from_raw)
            .ok_or(NumError::Overflow)
    }

    fn parse(text: &str) -> Result<Self, NumError> {
        parse_decimal(text, Self::DECIMALS).map(Self::from_raw)
    }
}

/// Читает «-12.5» как целое число долей. Лишние знаки не округляются, а отвергаются.
fn parse_decimal(text: &str, decimals: u32) -> Result<i64, NumError> {
    let bad = || NumError::NotANumber(text.to_owned());
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    let all_digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if whole.is_empty() || !all_digits(whole) || !all_digits(fraction) || digits.ends_with('.') {
        return Err(bad());
    }
    if fraction.len() > decimals as usize {
        return Err(NumError::TooPrecise {
            text: text.to_owned(),
            max: decimals,
        });
    }
    let mut value: i128 = 0;
    let padding = decimals as usize - fraction.len();
    for byte in whole
        .bytes()
        .chain(fraction.bytes())
        .chain(std::iter::repeat_n(b'0', padding))
    {
        value = value
            .checked_mul(10)
            .and_then(|v| v.checked_add(i128::from(byte - b'0')))
            .ok_or(NumError::Overflow)?;
    }
    i64::try_from(if negative { -value } else { value }).map_err(|_| NumError::Overflow)
}

/// Печатает число с разделением тысяч неразрывным пробелом и без лишних нулей.
pub fn format_scaled(raw: i128, decimals: u32) -> String {
    let scale = 10u128.pow(decimals);
    let magnitude = raw.unsigned_abs();
    let whole = (magnitude / scale).to_string();
    let mut out = String::new();
    if raw < 0 {
        out.push('−');
    }
    for (index, digit) in whole.chars().enumerate() {
        if index > 0 && (whole.len() - index).is_multiple_of(3) {
            out.push('\u{a0}');
        }
        out.push(digit);
    }
    if decimals > 0 {
        let fraction = format!("{:0width$}", magnitude % scale, width = decimals as usize);
        let fraction = fraction.trim_end_matches('0');
        if !fraction.is_empty() {
            out.push(',');
            out.push_str(fraction);
        }
    }
    out
}

macro_rules! amount {
    ($(#[$doc:meta])* $name:ident, $decimals:expr) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(i64);

        impl Amount for $name {
            const DECIMALS: u32 = $decimals;
            const ZERO: Self = Self(0);

            fn raw(self) -> i64 {
                self.0
            }

            fn from_raw(raw: i64) -> Self {
                Self(raw)
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&format_scaled(i128::from(self.0), $decimals))
            }
        }
    };
}

amount!(
    /// Количество товара, тысячные доли единицы.
    Qty,
    3
);
amount!(
    /// Сумма денег, сотые доли денежной единицы.
    Money,
    2
);
amount!(
    /// Число людей.
    People,
    0
);
amount!(
    /// Доля, миллионные. Целое число одинаково на любой машине и не теряет единиц в `Carry`.
    Share,
    6
);

impl Share {
    /// Сколько наименьших долей в единице.
    pub const SCALE: i64 = 10i64.pow(Self::DECIMALS);
    pub const ONE: Self = Self(Self::SCALE);
}

impl Qty {
    /// Сколько наименьших долей в целой единице.
    pub const ONE: i64 = 10i64.pow(Self::DECIMALS);

    /// Целое число единиц: машины, штуки.
    pub fn whole(count: i64) -> Result<Self, NumError> {
        let raw = count.checked_mul(Self::ONE).ok_or(NumError::Overflow)?;
        Ok(Self(raw))
    }

    /// Сколько здесь целых единиц.
    pub fn units(self) -> i64 {
        self.0 / Self::ONE
    }
}

/// Делит `total` пропорционально весам методом наибольших остатков.
///
/// Сумма долей равна `total`, если хотя бы один вес положителен, иначе все доли нулевые.
/// При равных остатках единицу получает меньший номер. Если `total` не больше суммы весов,
/// ни одна доля не превышает своего веса.
pub fn allocate(total: i64, weights: &[i64]) -> Result<Vec<i64>, NumError> {
    if total < 0 || weights.iter().any(|w| *w < 0) {
        return Err(NumError::NegativeWeight);
    }
    let sum: i128 = weights.iter().map(|w| i128::from(*w)).sum();
    if sum == 0 {
        return Ok(vec![0; weights.len()]);
    }
    let mut shares = Vec::with_capacity(weights.len());
    let mut remainders = Vec::with_capacity(weights.len());
    let mut given: i128 = 0;
    for (index, weight) in weights.iter().enumerate() {
        let product = i128::from(total) * i128::from(*weight);
        let share = product / sum;
        given += share;
        shares.push(i64::try_from(share).map_err(|_| NumError::Overflow)?);
        remainders.push((product % sum, index));
    }
    remainders.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    let left = usize::try_from(i128::from(total) - given).map_err(|_| NumError::Overflow)?;
    for (_, index) in remainders.into_iter().take(left) {
        shares[index] += 1;
    }
    Ok(shares)
}

/// Частное, округлённое вниз, и остаток. Делитель положительный.
pub fn divide(num: i128, den: i64) -> (i128, i64) {
    // Обычно число помещается в 64 бита, а такое деление в несколько раз быстрее.
    if let Ok(num) = i64::try_from(num) {
        return (i128::from(num.div_euclid(den)), num.rem_euclid(den));
    }
    let wide = i128::from(den);
    let remainder = i64::try_from(num.rem_euclid(wide)).expect("остаток меньше делителя");
    (num.div_euclid(wide), remainder)
}

/// Копит дробный остаток между днями, чтобы округление не теряло и не создавало единиц.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Carry {
    remainder: i64,
}

impl Carry {
    /// Возвращает целую часть `(num + остаток) / den` и запоминает новый остаток.
    /// Знаменатель у одного накопителя должен быть постоянным.
    pub fn take(&mut self, num: i128, den: i64) -> Result<i64, NumError> {
        let total = num
            .checked_add(i128::from(self.remainder))
            .ok_or(NumError::Overflow)?;
        let (whole, remainder) = divide(total, den);
        let whole = i64::try_from(whole).map_err(|_| NumError::Overflow)?;
        self.remainder = remainder;
        Ok(whole)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_exact_decimals_only() {
        assert_eq!(Qty::parse("0.5").unwrap().raw(), 500);
        assert_eq!(Qty::parse("-12.345").unwrap().raw(), -12_345);
        assert_eq!(Money::parse("7").unwrap().raw(), 700);
        assert_eq!(People::parse("42").unwrap().raw(), 42);
        assert!(matches!(
            Qty::parse("1.2345"),
            Err(NumError::TooPrecise { max: 3, .. })
        ));
        for text in ["", "-", "1.", ".5", "1,5", "1e3", "+1", " 1", "--1", "1.-5"] {
            assert!(
                matches!(Qty::parse(text), Err(NumError::NotANumber(_))),
                "{text:?}"
            );
        }
        assert_eq!(Qty::parse("99999999999999999999"), Err(NumError::Overflow));
    }

    #[test]
    fn prints_for_people() {
        assert_eq!(Qty::from_raw(1_234_500).to_string(), "1\u{a0}234,5");
        assert_eq!(Qty::from_raw(-500).to_string(), "−0,5");
        assert_eq!(
            People::from_raw(1_000_000).to_string(),
            "1\u{a0}000\u{a0}000"
        );
        assert_eq!(Money::ZERO.to_string(), "0");
    }

    #[test]
    fn allocation_gives_leftovers_to_lower_index() {
        assert_eq!(allocate(10, &[1, 1, 1]).unwrap(), [4, 3, 3]);
        assert_eq!(allocate(5, &[0, 0]).unwrap(), [0, 0]);
        assert_eq!(allocate(0, &[3, 4]).unwrap(), [0, 0]);
        assert_eq!(allocate(1, &[-1]), Err(NumError::NegativeWeight));
    }

    #[test]
    fn carry_keeps_fractions() {
        let mut carry = Carry::default();
        let total: i64 = (0..1000).map(|_| carry.take(1, 3).unwrap()).sum();
        assert_eq!(total, 333);
    }

    #[test]
    fn addition_reports_overflow() {
        let max = Qty::from_raw(i64::MAX);
        assert_eq!(max.checked_add(Qty::from_raw(1)), Err(NumError::Overflow));
    }
}
