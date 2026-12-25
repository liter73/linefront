//! Независимые потоки случайных чисел.
//!
//! Поток определяется seed мира и ключом «система, дата, назначение, сущность», поэтому новый
//! потребитель случайности не меняет чужие числа, а сохранять нужно только seed.
//!
//! Ключ ChaCha выводится через blake3 один раз на систему, дату и назначение. Сущность задаёт
//! номер потока ChaCha: разные номера при одном ключе дают независимые ряды.

use crate::date::SimDate;
use rand_chacha::ChaCha8Rng;
use rand_chacha::rand_core::{Rng, SeedableRng};

#[derive(Debug, Clone, Copy)]
pub struct RngRoot {
    seed: u64,
}

impl RngRoot {
    pub fn new(seed: u64) -> Self {
        Self { seed }
    }

    pub fn family(&self, system: &str, date: SimDate, purpose: &str) -> Family {
        let mut hasher = blake3::Hasher::new();
        hasher.update(&self.seed.to_le_bytes());
        for text in [system, purpose] {
            hasher.update(&(text.len() as u64).to_le_bytes());
            hasher.update(text.as_bytes());
        }
        hasher.update(&date.days().to_le_bytes());
        Family(ChaCha8Rng::from_seed(*hasher.finalize().as_bytes()))
    }
}

/// Потоки всех сущностей одной системы на один день.
pub struct Family(ChaCha8Rng);

impl Family {
    pub fn stream(&self, entity: u64) -> Stream {
        let mut rng = self.0.clone();
        rng.set_stream(entity);
        Stream(rng)
    }
}

pub struct Stream(ChaCha8Rng);

impl Stream {
    pub fn next_u64(&mut self) -> u64 {
        self.0.next_u64()
    }

    /// Равномерное целое из [lo, hi], без перекоса.
    pub fn between(&mut self, lo: i64, hi: i64) -> i64 {
        assert!(lo <= hi, "пустой диапазон");
        let span = hi.wrapping_sub(lo) as u64;
        if span == u64::MAX {
            return self.next_u64() as i64;
        }
        let count = span + 1;
        // Отбрасываем начало диапазона, которое не делится нацело.
        let reject_below = count.wrapping_neg() % count;
        loop {
            let value = self.next_u64();
            if value >= reject_below {
                return lo.wrapping_add((value % count) as i64);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn first(seed: u64, system: &str, day: i32, entity: u64, purpose: &str) -> u64 {
        RngRoot::new(seed)
            .family(system, SimDate::from_days(day), purpose)
            .stream(entity)
            .next_u64()
    }

    #[test]
    fn stream_depends_on_every_part_of_key() {
        let base = first(42, "flow", 100, 7, "jitter");
        assert_eq!(base, first(42, "flow", 100, 7, "jitter"));
        for other in [
            first(43, "flow", 100, 7, "jitter"),
            first(42, "flo", 100, 7, "wjitter"),
            first(42, "flow", 101, 7, "jitter"),
            first(42, "flow", 100, 8, "jitter"),
            first(42, "flow", 100, 7, "delay"),
        ] {
            assert_ne!(base, other);
        }
    }

    /// Число закреплено: его изменение означает, что старые миры пойдут иначе.
    #[test]
    fn first_number_is_pinned() {
        assert_eq!(
            first(42, "flow", 100, 7, "jitter"),
            5_133_249_978_667_327_586
        );
    }

    #[test]
    fn range_is_covered_and_respected() {
        let mut stream = RngRoot::new(1)
            .family("test", SimDate::from_days(0), "range")
            .stream(0);
        let mut seen = [0u32; 5];
        for _ in 0..5000 {
            seen[(stream.between(-2, 2) + 2) as usize] += 1;
        }
        assert!(seen.iter().all(|n| (800..1200).contains(n)), "{seen:?}");
        assert_eq!(stream.between(9, 9), 9);
        stream.between(i64::MIN, i64::MAX);
    }
}
