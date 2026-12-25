//! Календарная дата: целое число дней от 1970-01-01 по григорианскому календарю.

use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("«{0}» не является датой в виде ГГГГ-ММ-ДД")]
pub struct DateError(pub String);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SimDate(i32);

impl SimDate {
    pub fn from_days(days: i32) -> Self {
        Self(days)
    }

    pub fn days(self) -> i32 {
        self.0
    }

    /// Алгоритм days_from_civil Говарда Хиннанта.
    pub fn from_ymd(year: i32, month: u32, day: u32) -> Option<Self> {
        if !(1..=9999).contains(&year)
            || !(1..=12).contains(&month)
            || day == 0
            || day > days_in(year, month)
        {
            return None;
        }
        let y = if month <= 2 { year - 1 } else { year };
        let era = y.div_euclid(400);
        let yoe = y.rem_euclid(400);
        let mp = (month as i32 + 9) % 12;
        let doy = (153 * mp + 2) / 5 + day as i32 - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        Some(Self(era * 146_097 + doe - 719_468))
    }

    pub fn ymd(self) -> (i32, u32, u32) {
        let z = self.0 + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z.rem_euclid(146_097);
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
        let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
        let year = yoe + era * 400 + i32::from(month <= 2);
        (year, month, day)
    }

    pub fn parse(text: &str) -> Result<Self, DateError> {
        let bad = || DateError(text.to_owned());
        let bytes = text.as_bytes();
        if bytes.len() != 10
            || bytes[4] != b'-'
            || bytes[7] != b'-'
            || !bytes
                .iter()
                .enumerate()
                .all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit())
        {
            return Err(bad());
        }
        let number = |range: std::ops::Range<usize>| text[range].parse::<u32>().map_err(|_| bad());
        let year = i32::try_from(number(0..4)?).map_err(|_| bad())?;
        Self::from_ymd(year, number(5..7)?, number(8..10)?).ok_or_else(bad)
    }

    pub fn add_days(self, days: i32) -> Self {
        Self(self.0 + days)
    }

    pub fn next(self) -> Self {
        self.add_days(1)
    }

    /// Понедельник 0, воскресенье 6.
    pub fn weekday(self) -> u32 {
        (self.0 + 3).rem_euclid(7) as u32
    }

    pub fn days_in_month(self) -> u32 {
        let (year, month, _) = self.ymd();
        days_in(year, month)
    }
}

fn days_in(year: i32, month: u32) -> u32 {
    match month {
        4 | 6 | 9 | 11 => 30,
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        _ => 31,
    }
}

impl fmt::Display for SimDate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (year, month, day) = self.ymd();
        write!(f, "{year:04}-{month:02}-{day:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_days() {
        assert_eq!(SimDate::parse("1970-01-01").unwrap().days(), 0);
        assert_eq!(SimDate::parse("2000-03-01").unwrap().days(), 11_017);
        // 25 декабря 2026 года — пятница.
        assert_eq!(SimDate::parse("2026-12-25").unwrap().weekday(), 4);
    }

    #[test]
    fn every_day_round_trips() {
        let first = SimDate::from_ymd(1900, 1, 1).unwrap();
        let last = SimDate::from_ymd(2100, 12, 31).unwrap();
        let mut expected = (1900, 1, 1);
        for days in first.days()..=last.days() {
            let date = SimDate::from_days(days);
            assert_eq!(date.ymd(), expected);
            assert_eq!(SimDate::parse(&date.to_string()).unwrap(), date);
            let (y, m, d) = expected;
            expected = if d < days_in(y, m) {
                (y, m, d + 1)
            } else if m < 12 {
                (y, m + 1, 1)
            } else {
                (y + 1, 1, 1)
            };
        }
    }

    #[test]
    fn rejects_impossible_dates() {
        assert!(SimDate::parse("2000-02-29").is_ok());
        for text in [
            "2100-02-29",
            "2024-13-01",
            "2024-00-10",
            "2024-01-00",
            "2024-1-1",
            "01.01.2024",
            "",
            "2024-01-0я",
            "0000-01-01",
        ] {
            assert!(SimDate::parse(text).is_err(), "{text}");
        }
    }
}
