//! Независимые потоки случайных чисел.
//!
//! Поток определяется seed мира и ключом «система, дата, сущность, назначение», поэтому новый
//! потребитель случайности не меняет чужие числа, а сохранять нужно только seed.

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

    pub fn stream(&self, system: &str, date: SimDate, entity: u64, purpose: &str) -> Stream {
        let mut hasher = blake3::Hasher::new();
        hasher.update(&self.seed.to_le_bytes());
        for text in [system, purpose] {
            hasher.update(&(text.len() as u64).to_le_bytes());
            hasher.update(text.as_bytes());
        }
        hasher.update(&date.days().to_le_bytes());
        hasher.update(&entity.to_le_bytes());
        Stream(ChaCha8Rng::from_seed(*hasher.finalize().as_bytes()))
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
            .stream(system, SimDate::from_days(day), entity, purpose)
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
            16_902_806_684_787_833_854
        );
    }

    #[test]
    fn range_is_covered_and_respected() {
        let mut stream = RngRoot::new(1).stream("test", SimDate::from_days(0), 0, "range");
        let mut seen = [0u32; 5];
        for _ in 0..5000 {
            seen[(stream.between(-2, 2) + 2) as usize] += 1;
        }
        assert!(seen.iter().all(|n| (800..1200).contains(n)), "{seen:?}");
        assert_eq!(stream.between(9, 9), 9);
        stream.between(i64::MIN, i64::MAX);
    }
}
