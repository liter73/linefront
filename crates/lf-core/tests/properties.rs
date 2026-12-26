use lf_core::book::{Account, AccountKind, Book, PostCtx, Posting, PostingKind};
use lf_core::id::{GoodId, StockAccountId, Table};
use lf_core::num::{Amount, Carry, Qty, allocate};
use lf_core::phase::{Module, Phase};
use proptest::prelude::*;

fn carry_keeps_the_sum(steps: &[i128], den: i64) -> Result<(), TestCaseError> {
    let mut carry = Carry::default();
    let (mut taken, mut sum) = (0i128, 0i128);
    for step in steps {
        sum += step;
        taken += i128::from(carry.take(*step, den).unwrap());
        prop_assert_eq!(taken, sum / i128::from(den));
    }
    Ok(())
}

proptest! {
    #[test]
    fn allocation_is_exact(total in 0i64..=i64::MAX, weights in prop::collection::vec(0i64..=i64::MAX, 1..20)) {
        let shares = allocate(total, &weights).unwrap();
        let sum: i128 = shares.iter().map(|s| i128::from(*s)).sum();
        let weight_sum: i128 = weights.iter().map(|w| i128::from(*w)).sum();
        if weight_sum > 0 {
            prop_assert_eq!(sum, i128::from(total));
        }
        if i128::from(total) <= weight_sum {
            for (share, weight) in shares.iter().zip(&weights) {
                prop_assert!(share <= weight);
            }
        }
    }

    #[test]
    fn carry_never_loses_units(steps in prop::collection::vec(0i128..1_000_000, 1..200), den in 1i64..10_000) {
        carry_keeps_the_sum(&steps, den)?;
    }

    /// Числа по обе стороны от предела в 64 бита идут вперемешку.
    #[test]
    fn carry_is_exact_for_long_numbers(
        steps in prop::collection::vec(prop_oneof![0i128..1 << 40, 0i128..1 << 64, 0i128..1 << 80], 1..100),
        den in 1i64 << 24..=i64::MAX,
    ) {
        carry_keeps_the_sum(&steps, den)?;
    }

    /// Удачные и неудачные проводки вперемешку: баланс сходится всегда.
    #[test]
    fn book_stays_balanced(steps in prop::collection::vec((0u8..4, 0u32..4, 0u32..4, 0u32..2, 0i64..500), 200)) {
        let accounts: Table<StockAccountId, Account> = (0..4)
            .map(|i| Account {
                key: format!("a{i}"),
                name: String::new(),
                kind: if i == 0 { AccountKind::Boundary } else { AccountKind::Internal },
            })
            .collect();
        let mut book = Book::<GoodId>::new(accounts);
        let mut expected = [0i128; 2];
        for (kind, from, to, good, amount) in steps {
            let (kind, phase, sign) = match kind {
                0 => (PostingKind::Import, Phase::Open, 1),
                1 => (PostingKind::Export, Phase::Open, -1),
                2 => (PostingKind::Transfer, Phase::Logistics, 0),
                _ => (PostingKind::Consume, Phase::Consumption, -1),
            };
            let posting = Posting {
                kind,
                from: StockAccountId(from),
                to: (kind != PostingKind::Consume).then_some(StockAccountId(to)),
                asset: GoodId(good),
                amount: Qty::from_raw(amount),
            };
            if book.post(PostCtx { module: Module::Core, phase }, &posting).is_ok() {
                expected[good as usize] += i128::from(sign * amount);
            }
            prop_assert!(book.verify().is_ok());
        }
        for (good, total) in expected.into_iter().enumerate() {
            prop_assert_eq!(book.internal_total(GoodId(good as u32)), total);
        }
    }
}
