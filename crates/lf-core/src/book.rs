//! Книги балансов. Количество товара, денег и людей хранится только здесь и меняется только
//! проводкой.

use crate::id::{CurrencyId, GoodId, Id, MoneyAccountId, PeopleAccountId, PersonClassId};
use crate::id::{StockAccountId, Table};
use crate::num::{Amount, Money, NumError, People, Qty};
use crate::phase::{Module, Phase};
use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BookKind {
    Goods,
    Money,
    People,
}

impl fmt::Display for BookKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Goods => "товары",
            Self::Money => "деньги",
            Self::People => "люди",
        })
    }
}

/// То, что лежит на счетах книги.
pub trait Asset: Id + Serialize + for<'de> Deserialize<'de> {
    type Amount: Amount + Serialize + for<'de> Deserialize<'de>;
    type Account: Id + Serialize + for<'de> Deserialize<'de>;
    const BOOK: BookKind;
    /// Сумма по всем счетам, включая граничные, обязана быть нулевой.
    const ZERO_SUM: bool;
}

impl Asset for GoodId {
    type Amount = Qty;
    type Account = StockAccountId;
    const BOOK: BookKind = BookKind::Goods;
    const ZERO_SUM: bool = false;
}

impl Asset for CurrencyId {
    type Amount = Money;
    type Account = MoneyAccountId;
    const BOOK: BookKind = BookKind::Money;
    const ZERO_SUM: bool = true;
}

impl Asset for PersonClassId {
    type Amount = People;
    type Account = PeopleAccountId;
    const BOOK: BookKind = BookKind::People;
    const ZERO_SUM: bool = false;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AccountKind {
    /// Часть мира. Остаток не бывает отрицательным.
    Internal,
    /// Граница модели: внешний поставщик, эмитент, заграница. Может уходить в минус.
    Boundary,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    pub key: String,
    pub name: String,
    pub kind: AccountKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PostingKind {
    /// Между внутренними счетами.
    Transfer,
    /// С граничного счёта на внутренний.
    Import,
    /// С внутреннего счёта на граничный.
    Export,
    /// Расход без получателя.
    Consume,
}

impl fmt::Display for PostingKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Transfer => "перевод",
            Self::Import => "ввоз",
            Self::Export => "вывоз",
            Self::Consume => "потребление",
        })
    }
}

/// Кто и когда вправе делать проводку, см. docs/MODULE_CONTRACTS.md.
pub fn is_allowed(book: BookKind, kind: PostingKind, module: Module, phase: Phase) -> bool {
    use PostingKind::{Consume, Export, Import, Transfer};
    match (module, kind) {
        (Module::Core, Import | Export) => phase == Phase::Open,
        (Module::Core, Transfer) => phase == Phase::Logistics,
        (Module::Core, Consume) => phase == Phase::Consumption && book == BookKind::Goods,
    }
}

#[derive(Debug, Clone, Copy)]
pub struct PostCtx {
    pub module: Module,
    pub phase: Phase,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Posting<A: Asset> {
    pub kind: PostingKind,
    pub from: A::Account,
    pub to: Option<A::Account>,
    pub asset: A,
    pub amount: A::Amount,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BookError {
    #[error("{book}: {kind} не разрешён модулю {module:?} в фазе {phase}")]
    Forbidden {
        book: BookKind,
        kind: PostingKind,
        module: Module,
        phase: Phase,
    },
    #[error("{book}: {kind} между счетами «{from}» и «{to}» невозможен")]
    WrongAccounts {
        book: BookKind,
        kind: PostingKind,
        from: String,
        to: String,
    },
    #[error("{book}: на счёте «{account}» есть {available}, а нужно {needed}")]
    NotEnough {
        book: BookKind,
        account: String,
        available: String,
        needed: String,
    },
    #[error("{book}: сумма проводки не может быть отрицательной")]
    Negative { book: BookKind },
    #[error("{book}, счёт «{account}»: {source}")]
    Number {
        book: BookKind,
        account: String,
        source: NumError,
    },
    #[error("{book}: баланс не сходится, вид {asset}: на счетах {actual}, по проводкам {expected}")]
    Unbalanced {
        book: BookKind,
        asset: usize,
        actual: String,
        expected: String,
    },
    #[error("{book}: сумма всех счетов вида {asset} равна {total}, а должна быть нулевой")]
    NotZeroSum {
        book: BookKind,
        asset: usize,
        total: String,
    },
    #[error("{book}: состояние содержит {found} счетов, а в сценарии их {expected}")]
    WrongShape {
        book: BookKind,
        found: usize,
        expected: usize,
    },
}

/// Изменяемая часть книги. Описания счетов приходят из сценария и сюда не входят.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(bound = "")]
pub struct BookState<A: Asset> {
    /// Остатки каждого счёта, упорядочены по активу.
    balances: Vec<Vec<(A, A::Amount)>>,
    /// Сколько каждого актива должно быть на внутренних счетах согласно проводкам.
    internal: Vec<i128>,
}

#[derive(Debug, Clone)]
pub struct Book<A: Asset> {
    accounts: Table<A::Account, Account>,
    state: BookState<A>,
}

impl<A: Asset> Book<A> {
    pub fn new(accounts: Table<A::Account, Account>) -> Self {
        let state = BookState {
            balances: vec![Vec::new(); accounts.len()],
            internal: Vec::new(),
        };
        Self { accounts, state }
    }

    pub fn state(&self) -> &BookState<A> {
        &self.state
    }

    pub fn restore(
        accounts: Table<A::Account, Account>,
        state: BookState<A>,
    ) -> Result<Self, BookError> {
        if state.balances.len() != accounts.len() {
            return Err(BookError::WrongShape {
                book: A::BOOK,
                found: state.balances.len(),
                expected: accounts.len(),
            });
        }
        Ok(Self { accounts, state })
    }

    pub fn accounts(&self) -> &Table<A::Account, Account> {
        &self.accounts
    }

    pub fn balance(&self, account: A::Account, asset: A) -> A::Amount {
        let row = &self.state.balances[account.index()];
        match row.binary_search_by_key(&asset, |entry| entry.0) {
            Ok(found) => row[found].1,
            Err(_) => A::Amount::ZERO,
        }
    }

    pub fn holdings(&self, account: A::Account) -> &[(A, A::Amount)] {
        &self.state.balances[account.index()]
    }

    /// Начальный остаток. Используется только при создании мира, до первого дня.
    pub fn open_balance(
        &mut self,
        account: A::Account,
        asset: A,
        amount: A::Amount,
    ) -> Result<(), BookError> {
        let kind = self.accounts[account].kind;
        if kind == AccountKind::Internal && amount < A::Amount::ZERO {
            return Err(BookError::Negative { book: A::BOOK });
        }
        let updated = self
            .balance(account, asset)
            .checked_add(amount)
            .map_err(|source| self.number_error(account, source))?;
        self.set(account, asset, updated);
        if kind == AccountKind::Internal {
            *self.internal_mut(asset) += i128::from(amount.raw());
        }
        Ok(())
    }

    /// Выполняет проводку целиком или не меняет ничего.
    pub fn post(&mut self, ctx: PostCtx, posting: &Posting<A>) -> Result<(), BookError> {
        let Posting {
            kind,
            from,
            to,
            asset,
            amount,
        } = *posting;
        if !is_allowed(A::BOOK, kind, ctx.module, ctx.phase) {
            return Err(BookError::Forbidden {
                book: A::BOOK,
                kind,
                module: ctx.module,
                phase: ctx.phase,
            });
        }
        if amount < A::Amount::ZERO {
            return Err(BookError::Negative { book: A::BOOK });
        }
        if !self.accounts_fit(kind, from, to) {
            return Err(BookError::WrongAccounts {
                book: A::BOOK,
                kind,
                from: self.accounts[from].key.clone(),
                to: to.map_or_else(|| "—".to_owned(), |id| self.accounts[id].key.clone()),
            });
        }
        let available = self.balance(from, asset);
        if self.accounts[from].kind == AccountKind::Internal && available < amount {
            return Err(BookError::NotEnough {
                book: A::BOOK,
                account: self.accounts[from].key.clone(),
                available: available.to_string(),
                needed: amount.to_string(),
            });
        }
        let from_after = available
            .checked_sub(amount)
            .map_err(|source| self.number_error(from, source))?;
        let to_after = match to {
            Some(id) => Some((
                id,
                self.balance(id, asset)
                    .checked_add(amount)
                    .map_err(|source| self.number_error(id, source))?,
            )),
            None => None,
        };

        self.set(from, asset, from_after);
        if let Some((id, updated)) = to_after {
            self.set(id, asset, updated);
        }
        let raw = i128::from(amount.raw());
        match kind {
            PostingKind::Transfer => {}
            PostingKind::Import => *self.internal_mut(asset) += raw,
            PostingKind::Export | PostingKind::Consume => *self.internal_mut(asset) -= raw,
        }
        Ok(())
    }

    fn accounts_fit(&self, kind: PostingKind, from: A::Account, to: Option<A::Account>) -> bool {
        use AccountKind::{Boundary, Internal};
        let source = self.accounts[from].kind;
        let target = to.map(|id| self.accounts[id].kind);
        match kind {
            PostingKind::Transfer => {
                source == Internal && target == Some(Internal) && to != Some(from)
            }
            PostingKind::Import => source == Boundary && target == Some(Internal),
            PostingKind::Export => source == Internal && target == Some(Boundary),
            PostingKind::Consume => source == Internal && target.is_none(),
        }
    }

    /// Пересчитывает суммы с нуля и сверяет их с проводками.
    pub fn verify(&self) -> Result<(), BookError> {
        let mut internal = vec![0i128; self.state.internal.len()];
        let mut total = vec![0i128; self.state.internal.len()];
        for ((_, account), row) in self.accounts.iter().zip(&self.state.balances) {
            for (asset, amount) in row {
                let index = asset.index();
                if index >= total.len() {
                    total.resize(index + 1, 0);
                    internal.resize(index + 1, 0);
                }
                let raw = i128::from(amount.raw());
                total[index] += raw;
                if account.kind == AccountKind::Internal {
                    if raw < 0 {
                        return Err(BookError::NotEnough {
                            book: A::BOOK,
                            account: account.key.clone(),
                            available: amount.to_string(),
                            needed: A::Amount::ZERO.to_string(),
                        });
                    }
                    internal[index] += raw;
                }
            }
        }
        let print = |raw| crate::num::format_scaled(raw, A::Amount::DECIMALS);
        for (asset, actual) in internal.iter().enumerate() {
            let expected = self.state.internal.get(asset).copied().unwrap_or(0);
            if *actual != expected {
                return Err(BookError::Unbalanced {
                    book: A::BOOK,
                    asset,
                    actual: print(*actual),
                    expected: print(expected),
                });
            }
        }
        if A::ZERO_SUM
            && let Some((asset, sum)) = total.iter().enumerate().find(|(_, sum)| **sum != 0)
        {
            return Err(BookError::NotZeroSum {
                book: A::BOOK,
                asset,
                total: print(*sum),
            });
        }
        Ok(())
    }

    /// Сумма актива на внутренних счетах.
    pub fn internal_total(&self, asset: A) -> i128 {
        self.state.internal.get(asset.index()).copied().unwrap_or(0)
    }

    fn internal_mut(&mut self, asset: A) -> &mut i128 {
        let index = asset.index();
        if index >= self.state.internal.len() {
            self.state.internal.resize(index + 1, 0);
        }
        &mut self.state.internal[index]
    }

    fn set(&mut self, account: A::Account, asset: A, amount: A::Amount) {
        let row = &mut self.state.balances[account.index()];
        match row.binary_search_by_key(&asset, |entry| entry.0) {
            Ok(found) => row[found].1 = amount,
            Err(place) => row.insert(place, (asset, amount)),
        }
    }

    fn number_error(&self, account: A::Account, source: NumError) -> BookError {
        BookError::Number {
            book: A::BOOK,
            account: self.accounts[account].key.clone(),
            source,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPEN: PostCtx = PostCtx {
        module: Module::Core,
        phase: Phase::Open,
    };
    const MOVE: PostCtx = PostCtx {
        module: Module::Core,
        phase: Phase::Logistics,
    };
    const USE: PostCtx = PostCtx {
        module: Module::Core,
        phase: Phase::Consumption,
    };

    fn book<A: Asset>() -> (Book<A>, A::Account, A::Account, A::Account) {
        let account = |key: &str, kind| Account {
            key: key.to_owned(),
            name: key.to_owned(),
            kind,
        };
        let mut accounts = Table::default();
        let world = accounts.push(account("world", AccountKind::Boundary));
        let a = accounts.push(account("a", AccountKind::Internal));
        let b = accounts.push(account("b", AccountKind::Internal));
        (Book::new(accounts), world, a, b)
    }

    fn posting<A: Asset>(
        kind: PostingKind,
        from: A::Account,
        to: Option<A::Account>,
        raw: i64,
    ) -> Posting<A> {
        Posting {
            kind,
            from,
            to,
            asset: A::from_index(0),
            amount: A::Amount::from_raw(raw),
        }
    }

    #[test]
    fn goods_move_and_never_go_negative() {
        let (mut book, world, a, b) = book::<GoodId>();
        let fuel = GoodId(0);
        book.post(OPEN, &posting(PostingKind::Import, world, Some(a), 100))
            .unwrap();
        book.post(MOVE, &posting(PostingKind::Transfer, a, Some(b), 70))
            .unwrap();
        book.post(USE, &posting(PostingKind::Consume, b, None, 20))
            .unwrap();
        assert_eq!(book.balance(a, fuel).raw(), 30);
        assert_eq!(book.balance(b, fuel).raw(), 50);
        assert_eq!(book.balance(world, fuel).raw(), -100);
        assert_eq!(book.internal_total(fuel), 80);
        book.verify().unwrap();

        let before = book.state().clone();
        let error = book
            .post(MOVE, &posting(PostingKind::Transfer, a, Some(b), 31))
            .unwrap_err();
        assert!(matches!(error, BookError::NotEnough { .. }), "{error}");
        assert_eq!(book.state(), &before);
    }

    #[test]
    fn failed_posting_changes_nothing_on_overflow() {
        let (mut book, world, a, b) = book::<GoodId>();
        book.open_balance(a, GoodId(0), Qty::from_raw(10)).unwrap();
        book.open_balance(b, GoodId(0), Qty::from_raw(i64::MAX - 5))
            .unwrap();
        let before = book.state().clone();
        assert!(
            book.post(MOVE, &posting(PostingKind::Transfer, a, Some(b), 10))
                .is_err()
        );
        assert!(
            book.post(OPEN, &posting(PostingKind::Import, world, Some(b), 6))
                .is_err()
        );
        assert_eq!(book.state(), &before);
    }

    #[test]
    fn rights_and_shape_are_checked() {
        let (mut book, world, a, b) = book::<GoodId>();
        book.open_balance(a, GoodId(0), Qty::from_raw(10)).unwrap();
        let forbidden = [
            (OPEN, posting(PostingKind::Transfer, a, Some(b), 1)),
            (MOVE, posting(PostingKind::Import, world, Some(b), 1)),
            (MOVE, posting(PostingKind::Consume, a, None, 1)),
        ];
        for (ctx, item) in forbidden {
            assert!(matches!(
                book.post(ctx, &item),
                Err(BookError::Forbidden { .. })
            ));
        }
        let misshapen = [
            (MOVE, posting(PostingKind::Transfer, a, Some(a), 1)),
            (MOVE, posting(PostingKind::Transfer, world, Some(a), 1)),
            (MOVE, posting(PostingKind::Transfer, a, None, 1)),
            (OPEN, posting(PostingKind::Import, a, Some(b), 1)),
            (OPEN, posting(PostingKind::Export, a, Some(b), 1)),
            (USE, posting(PostingKind::Consume, a, Some(b), 1)),
        ];
        for (ctx, item) in misshapen {
            assert!(matches!(
                book.post(ctx, &item),
                Err(BookError::WrongAccounts { .. })
            ));
        }
        assert!(matches!(
            book.post(MOVE, &posting(PostingKind::Transfer, a, Some(b), -1)),
            Err(BookError::Negative { .. })
        ));
    }

    #[test]
    fn money_and_people_cannot_be_consumed() {
        let (mut money, _, a, _) = book::<CurrencyId>();
        assert!(matches!(
            money.post(USE, &posting(PostingKind::Consume, a, None, 0)),
            Err(BookError::Forbidden { .. })
        ));
        let (mut people, _, a, _) = book::<PersonClassId>();
        assert!(matches!(
            people.post(USE, &posting(PostingKind::Consume, a, None, 0)),
            Err(BookError::Forbidden { .. })
        ));
    }

    #[test]
    fn money_must_sum_to_zero() {
        let (mut book, issuer, a, _) = book::<CurrencyId>();
        book.open_balance(a, CurrencyId(0), Money::from_raw(500))
            .unwrap();
        assert!(matches!(book.verify(), Err(BookError::NotZeroSum { .. })));
        book.open_balance(issuer, CurrencyId(0), Money::from_raw(-500))
            .unwrap();
        book.verify().unwrap();
    }

    #[test]
    fn verify_notices_change_without_posting() {
        let (mut book, _, a, _) = book::<GoodId>();
        book.open_balance(a, GoodId(0), Qty::from_raw(10)).unwrap();
        book.set(a, GoodId(0), Qty::from_raw(11));
        assert!(matches!(book.verify(), Err(BookError::Unbalanced { .. })));
    }
}
