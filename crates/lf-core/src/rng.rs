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
        let seed = *hasher.finalize().as_bytes();
        let (words, _) = seed.as_chunks::<4>();
        Family {
            key: std::array::from_fn(|index| u32::from_le_bytes(words[index])),
            rng: ChaCha8Rng::from_seed(seed),
        }
    }
}

/// Потоки всех сущностей одной системы на один день.
pub struct Family {
    key: [u32; 8],
    rng: ChaCha8Rng,
}

impl Family {
    pub fn stream(&self, entity: u64) -> Stream {
        let mut rng = self.rng.clone();
        rng.set_stream(entity);
        Stream(rng)
    }

    /// Равномерное целое из [lo, hi] по первому числу потока сущности.
    ///
    /// Результат тот же, что у [`Stream::between`], но вчетверо быстрее. Обычно сущности нужно
    /// одно число в день, а поток ради него готовит тридцать два.
    pub fn between(&self, entity: u64, lo: i64, hi: i64) -> i64 {
        fit(self.first(entity), lo, hi).unwrap_or_else(|| self.stream(entity).between(lo, hi))
    }

    /// Начало первого блока ChaCha8 для потока сущности.
    fn first(&self, entity: u64) -> u64 {
        let [k0, k1, k2, k3, k4, k5, k6, k7] = self.key;
        let [c0, c1, c2, c3] = CONSTANT;
        let (low, high) = (entity as u32, (entity >> 32) as u32);
        let mut state = [
            c0, c1, c2, c3, k0, k1, k2, k3, k4, k5, k6, k7, 0, 0, low, high,
        ];
        for _ in 0..4 {
            quarter(&mut state, 0, 4, 8, 12);
            quarter(&mut state, 1, 5, 9, 13);
            quarter(&mut state, 2, 6, 10, 14);
            quarter(&mut state, 3, 7, 11, 15);
            quarter(&mut state, 0, 5, 10, 15);
            quarter(&mut state, 1, 6, 11, 12);
            quarter(&mut state, 2, 7, 8, 13);
            quarter(&mut state, 3, 4, 9, 14);
        }
        let word = |place: usize| u64::from(state[place].wrapping_add(CONSTANT[place]));
        word(0) | word(1) << 32
    }
}

/// Начало состояния ChaCha: «expand 32-byte k».
const CONSTANT: [u32; 4] = [0x6170_7865, 0x3320_646e, 0x7962_2d32, 0x6b20_6574];

/// Четверть раунда ChaCha.
#[inline(always)]
fn quarter(state: &mut [u32; 16], a: usize, b: usize, c: usize, d: usize) {
    state[a] = state[a].wrapping_add(state[b]);
    state[d] = (state[d] ^ state[a]).rotate_left(16);
    state[c] = state[c].wrapping_add(state[d]);
    state[b] = (state[b] ^ state[c]).rotate_left(12);
    state[a] = state[a].wrapping_add(state[b]);
    state[d] = (state[d] ^ state[a]).rotate_left(8);
    state[c] = state[c].wrapping_add(state[d]);
    state[b] = (state[b] ^ state[c]).rotate_left(7);
}

/// Число из [lo, hi] без перекоса. Нет, если случайное число надо взять заново.
fn fit(value: u64, lo: i64, hi: i64) -> Option<i64> {
    let span = hi.wrapping_sub(lo) as u64;
    if span == u64::MAX {
        return Some(value as i64);
    }
    let count = span + 1;
    // Отбрасываем начало диапазона, которое не делится нацело.
    let reject_below = count.wrapping_neg() % count;
    (value >= reject_below).then(|| lo.wrapping_add((value % count) as i64))
}

pub struct Stream(ChaCha8Rng);

impl Stream {
    pub fn next_u64(&mut self) -> u64 {
        self.0.next_u64()
    }

    /// Равномерное целое из [lo, hi], без перекоса.
    pub fn between(&mut self, lo: i64, hi: i64) -> i64 {
        assert!(lo <= hi, "пустой диапазон");
        loop {
            if let Some(found) = fit(self.next_u64(), lo, hi) {
                return found;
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

    /// Быстрый путь обязан давать те же числа, что и поток, даже когда первое число не подходит.
    #[test]
    fn one_number_equals_the_start_of_the_stream() {
        let family = RngRoot::new(42).family("flow", SimDate::from_days(100), "jitter");
        let far = [u64::from(u32::MAX), 1 << 32, u64::MAX];
        for entity in (0..200).chain(far) {
            assert_eq!(family.first(entity), family.stream(entity).next_u64());
            // В последнем диапазоне заново берётся почти половина чисел.
            for (lo, hi) in [(-100, 100), (7, 7), (i64::MIN, i64::MAX), (i64::MIN, 0)] {
                let expected = family.stream(entity).between(lo, hi);
                assert_eq!(
                    family.between(entity, lo, hi),
                    expected,
                    "сущность {entity}"
                );
            }
        }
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
