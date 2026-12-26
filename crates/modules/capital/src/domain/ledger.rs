//! What a move of money makes of the balances of the accounts it touches, and what a transaction
//! recorded, edited or deleted moves (BAR-43 spec §3.3; BAR-44 plan R3; BAR-114 plan R1; ADR-0055).

use std::fmt;

use barras_kernel::Currency;
use rust_decimal::Decimal;
use time::OffsetDateTime;

use crate::domain::account::{Account, AccountId};
use crate::domain::amount::Amount;
use crate::domain::errors::CapitalError;
use crate::domain::transaction::TransactionDetails;
use crate::domain::transaction_kind::TransactionKind;

/// A write of a transaction: what it was, as stored and locked, and what it is to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LedgerWrite<'a> {
    Record(&'a TransactionDetails),
    Edit {
        before: &'a TransactionDetails,
        after: &'a TransactionDetails,
    },
    Delete(&'a TransactionDetails),
}

/// What a write adds to an account, below 0 when it takes from it. A write says every move it makes
/// as one of these, and `apply` alone turns them into balances (ADR-0055).
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Posting {
    pub account: AccountId,
    pub net: Decimal,
}

/// Without the money, as the `Debug` of every amount.
impl fmt::Debug for Posting {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Posting")
            .field("account", &self.account)
            .field("net", &format_args!("******"))
            .finish()
    }
}

/// The accounts a write of a transaction changes, as it leaves them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Posted {
    /// The transaction's account; a deleted one's, that which held it.
    pub account: Account,
    /// The account the transaction left, when an edit moved it to another.
    pub left: Option<Account>,
}

impl LedgerWrite<'_> {
    /// The transaction's account, as `Posted::account` means it.
    fn account(self) -> AccountId {
        match self {
            Self::Record(details) | Self::Delete(details) => details.account,
            Self::Edit { after, .. } => after.account,
        }
    }

    /// The account an edit takes the transaction out of.
    fn left(self) -> Option<AccountId> {
        match self {
            Self::Edit { before, after } => {
                Some(before.account).filter(|before| *before != after.account)
            }
            Self::Record(_) | Self::Delete(_) => None,
        }
    }

    /// Every account the write changes, which the store locks before it decides: one, or two when
    /// an edit moves the transaction.
    pub fn accounts(self) -> impl Iterator<Item = AccountId> {
        std::iter::once(self.account()).chain(self.left())
    }

    /// What the write does to its accounts: an edit undoes what the transaction was and does what
    /// it is to be.
    fn postings(self) -> Vec<Posting> {
        let done = |details: &TransactionDetails| Posting {
            account: details.account,
            net: signed(details),
        };
        let undone = |details: &TransactionDetails| Posting {
            account: details.account,
            net: -signed(details),
        };
        match self {
            Self::Record(details) => vec![done(details)],
            Self::Edit { before, after } => vec![undone(before), done(after)],
            Self::Delete(details) => vec![undone(details)],
        }
    }
}

/// What a transaction adds to its account: its amount, or less than 0 for an expense.
fn signed(details: &TransactionDetails) -> Decimal {
    match details.kind() {
        TransactionKind::Income => details.amount.amount(),
        TransactionKind::Expense => -details.amount.amount(),
    }
}

/// The amount in the second currency of money that moves from `one` currency to `other`: what the
/// person wrote between two, and `None` within one, where what arrives is what left and the request
/// says it once (BAR-114 plan R3).
pub fn converted(
    one: Currency,
    other: Currency,
    written: Option<Amount>,
) -> Result<Option<Amount>, CapitalError> {
    if written.is_some() == (one != other) {
        Ok(written)
    } else {
        Err(CapitalError::ConvertedAmountNotValid)
    }
}

/// The account `id` of `locked`; one that is missing is another person's, archived or none.
pub fn among(locked: &[Account], id: AccountId) -> Result<&Account, CapitalError> {
    let account = locked.iter().find(|account| account.id == id);
    account.ok_or(CapitalError::AccountNotFound)
}

/// The account `id` after `postings` at `at`, decided on `locked`, the active accounts of the person
/// among those the write names. Its balance moves by the sum of the postings to it, so a write is
/// refused only by where it ends.
pub fn apply(
    postings: &[Posting],
    id: AccountId,
    locked: &[Account],
    at: OffsetDateTime,
) -> Result<Account, CapitalError> {
    let account = among(locked, id)?;
    let to_it = postings.iter().filter(|posting| posting.account == id);
    let net = to_it.map(|posting| posting.net).sum();
    account.clone().posted(net, at)
}

/// The accounts after `write` at `at`, decided on `locked` as `apply` does.
pub fn decide(
    write: LedgerWrite<'_>,
    locked: &[Account],
    at: OffsetDateTime,
) -> Result<Posted, CapitalError> {
    let postings = write.postings();
    let after = |id| apply(&postings, id, locked, at);
    Ok(Posted {
        account: after(write.account())?,
        left: write.left().map(after).transpose()?,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use barras_kernel::AppError;
    use time::Duration;

    use super::*;
    use crate::domain::account::NewAccount;
    use crate::domain::account_kind::AccountKind;
    use crate::domain::balance::Balance;
    use crate::domain::category_choice::{CategoryChoice, DefaultCategory};
    use crate::domain::movement::{Movement, MovementFigures, MovementId};
    use crate::domain::movement_account::{self, NamedAccount};
    use crate::domain::movement_kind::MovementKind;
    use crate::domain::name::Name;
    use crate::domain::quantity::{Quantity, UnitPrice};
    use crate::domain::transaction_kind::TransactionKind::{Expense, Income};
    use crate::domain::transfer::{
        self, MovedMoney, NewTransfer, TransferAccounts, TransferId, TransferSides,
    };

    const AT: OffsetDateTime = OffsetDateTime::UNIX_EPOCH;
    const MOST: &str = "999999999999999999.99";
    const LEAST: &str = "-999999999999999999.99";

    fn balance(text: &str) -> Balance {
        Balance::new(text.parse().unwrap()).unwrap()
    }

    fn account(opening: Option<&str>, now: &str) -> Account {
        let opened = NewAccount {
            id: AccountId::generate(),
            name: Name::parse("Billetera").unwrap(),
            kind: AccountKind::Cash,
            institution: None,
            currency: Currency::COP,
            balance: Balance::new(Decimal::ZERO).unwrap(),
        }
        .open(AT);
        Account {
            balance: balance(now),
            opening_balance: opening.map(balance),
            ..opened
        }
    }

    fn details(account: &Account, kind: TransactionKind, amount: &str) -> TransactionDetails {
        TransactionDetails {
            account: account.id,
            amount: Amount::new(amount.parse().unwrap()).unwrap(),
            category: CategoryChoice::Default(DefaultCategory::read(kind, "other").unwrap()),
            occurred_at: AT,
            note: None,
        }
    }

    fn held(account: &Account) -> (Option<Balance>, Balance) {
        (account.opening_balance, account.balance)
    }

    #[track_caller]
    fn assert_refused(write: LedgerWrite<'_>, locked: &[Account], code: &str) {
        assert_eq!(decide(write, locked, AT).unwrap_err().code(), code);
    }

    fn posting(account: &Account, net: &str) -> Posting {
        Posting {
            account: account.id,
            net: net.parse().unwrap(),
        }
    }

    #[test]
    fn debug_hides_what_a_posting_moves() {
        let posting = Posting {
            account: AccountId::generate(),
            net: Decimal::new(765_432, 2),
        };
        let shown = format!("{posting:?}");
        assert!(shown.contains("net: ******"), "{shown}");
        assert!(shown.contains(&posting.account.to_string()), "{shown}");
        assert!(!shown.contains("7654.32"), "{shown}");
    }

    #[test]
    fn postings_move_each_account_by_the_sum_of_its_own() {
        let [one, two] = ["10", "20"].map(|now| account(None, now));
        let postings = [
            posting(&one, "-4"),
            posting(&two, "4"),
            posting(&one, "0.5"),
        ];
        let locked = [two.clone(), one.clone()];
        for (before, after) in [(&one, "6.5"), (&two, "24")] {
            let moved = apply(&postings, before.id, &locked, AT).unwrap();
            assert_eq!(moved.id, before.id);
            assert_eq!(held(&moved), (Some(before.balance), balance(after)));
        }
    }

    #[test]
    fn postings_that_pass_a_bound_on_the_way_are_judged_by_their_sum() {
        let full = account(Some("0"), MOST);
        let postings = [posting(&full, "5"), posting(&full, "-6")];
        let locked = std::slice::from_ref(&full);
        let moved = apply(&postings, full.id, locked, AT).unwrap();
        assert_eq!(moved.balance, balance("999999999999999998.99"));
        let refused = apply(&postings[..1], full.id, locked, AT).unwrap_err();
        assert_eq!(refused.code(), CapitalError::BALANCE_OUT_OF_RANGE);
    }

    #[test]
    fn postings_to_an_account_that_was_not_locked_find_none() {
        let [one, two] = ["1", "2"].map(|now| account(None, now));
        let refused = apply(&[posting(&one, "1")], one.id, &[two], AT).unwrap_err();
        assert_eq!(refused.code(), CapitalError::ACCOUNT_NOT_FOUND);
    }

    #[test]
    fn the_first_transaction_stores_the_opening_balance_and_moves_the_balance() {
        for (kind, after) in [(Income, "12.5"), (Expense, "7.5")] {
            let before = account(None, "10");
            let later = AT + Duration::HOUR;
            let new = details(&before, kind, "2.5");
            let posting = decide(
                LedgerWrite::Record(&new),
                std::slice::from_ref(&before),
                later,
            )
            .unwrap();
            let expected = Account {
                balance: balance(after),
                opening_balance: Some(balance("10")),
                updated_at: later,
                ..before
            };
            assert_eq!((posting.account, posting.left), (expected, None));
        }
    }

    #[test]
    fn a_later_transaction_keeps_the_opening_balance_and_may_pass_below_0() {
        let before = account(Some("10"), "4");
        let new = details(&before, Expense, "4.01");
        let posting = decide(LedgerWrite::Record(&new), &[before], AT).unwrap();
        assert_eq!(
            held(&posting.account),
            (Some(balance("10")), balance("-0.01"))
        );
    }

    #[test]
    fn an_edit_within_an_account_moves_it_by_the_difference() {
        // Opened with 10, and an expense of 4 left it at 6.
        let before = account(Some("10"), "6");
        let old = details(&before, Expense, "4");
        for (kind, amount, after) in [
            (Expense, "4", "6"),
            (Expense, "1", "9"),
            (Income, "4", "14"),
        ] {
            let new = details(&before, kind, amount);
            let edit = LedgerWrite::Edit {
                before: &old,
                after: &new,
            };
            let posting = decide(edit, std::slice::from_ref(&before), AT).unwrap();
            assert_eq!(
                held(&posting.account),
                (Some(balance("10")), balance(after))
            );
            assert_eq!(posting.left, None);
        }
    }

    #[test]
    fn an_edit_that_moves_it_undoes_it_in_one_account_and_does_it_in_the_other() {
        let old_account = account(Some("10"), "6");
        let new_account = account(None, "100");
        let old = details(&old_account, Expense, "4");
        let new = details(&new_account, Income, "1");
        let edit = LedgerWrite::Edit {
            before: &old,
            after: &new,
        };
        assert_eq!(
            edit.accounts().collect::<Vec<_>>(),
            [new_account.id, old_account.id]
        );
        // Whichever order they were locked in.
        for locked in [
            [old_account.clone(), new_account.clone()],
            [new_account.clone(), old_account.clone()],
        ] {
            let posting = decide(edit, &locked, AT).unwrap();
            assert_eq!(posting.account.id, new_account.id);
            assert_eq!(
                held(&posting.account),
                (Some(balance("100")), balance("101"))
            );
            let left = posting.left.unwrap();
            assert_eq!(left.id, old_account.id);
            assert_eq!(held(&left), (Some(balance("10")), balance("10")));
        }
    }

    #[test]
    fn a_deletion_undoes_the_transaction_and_keeps_the_opening_balance() {
        let before = account(Some("10"), "6");
        let old = details(&before, Expense, "4");
        let posting = decide(LedgerWrite::Delete(&old), &[before], AT).unwrap();
        assert_eq!(held(&posting.account), (Some(balance("10")), balance("10")));
        assert_eq!(posting.left, None);
    }

    #[test]
    fn an_account_that_was_not_locked_is_not_found_whichever_it_is() {
        let [one, two] = ["1", "2"].map(|now| account(Some("0"), now));
        let (old, new) = (details(&one, Income, "1"), details(&two, Income, "1"));
        let edit = LedgerWrite::Edit {
            before: &old,
            after: &new,
        };
        let not_found = CapitalError::ACCOUNT_NOT_FOUND;
        assert_refused(
            LedgerWrite::Record(&new),
            std::slice::from_ref(&one),
            not_found,
        );
        assert_refused(
            LedgerWrite::Delete(&old),
            std::slice::from_ref(&two),
            not_found,
        );
        assert_refused(edit, &[one], not_found);
        assert_refused(edit, &[two], not_found);
    }

    #[test]
    fn a_balance_reaches_its_bounds_and_never_passes_them() {
        for (kind, bound, inside) in [
            (Income, MOST, "999999999999999999.98"),
            (Expense, LEAST, "-999999999999999999.98"),
        ] {
            let at_the_bound = account(Some("0"), bound);
            let near = account(Some("0"), inside);
            let cent = details(&near, kind, "0.01");
            let posting = decide(LedgerWrite::Record(&cent), &[near], AT).unwrap();
            assert_eq!(posting.account.balance, balance(bound));
            let cent = details(&at_the_bound, kind, "0.01");
            assert_refused(
                LedgerWrite::Record(&cent),
                &[at_the_bound],
                CapitalError::BALANCE_OUT_OF_RANGE,
            );
        }
    }

    #[test]
    fn an_edit_is_judged_by_where_it_ends_not_by_what_undoing_first_would_pass() {
        // Undoing the expense alone would take the balance past the bound.
        let full = account(Some("0"), MOST);
        let old = details(&full, Expense, "5");
        let new = details(&full, Expense, "6");
        let edit = LedgerWrite::Edit {
            before: &old,
            after: &new,
        };
        let posting = decide(edit, std::slice::from_ref(&full), AT).unwrap();
        assert_eq!(posting.account.balance, balance("999999999999999998.99"));
        assert_refused(
            LedgerWrite::Delete(&old),
            &[full],
            CapitalError::BALANCE_OUT_OF_RANGE,
        );
    }

    #[test]
    fn a_second_amount_is_written_between_two_currencies_and_only_then() {
        let written = Amount::new(Decimal::TWO).ok();
        let (cop, usd) = (Currency::COP, Currency::USD);
        assert_eq!(converted(cop, usd, written).unwrap(), written);
        assert_eq!(converted(cop, cop, None).unwrap(), None);
        for (other, written) in [(usd, None), (cop, written)] {
            let refused = converted(cop, other, written).unwrap_err();
            assert_eq!(refused.code(), CapitalError::CONVERTED_AMOUNT_NOT_VALID);
        }
    }

    /// Numbers that look random and are the same on every run (SplitMix64), so that a failure
    /// comes back under its seed.
    struct Numbers(u64);

    impl Numbers {
        fn below(&mut self, limit: u64) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut mixed = self.0;
            mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            (mixed ^ (mixed >> 31)) % limit
        }
    }

    /// The accounts, the transactions, the transfers and the movements a run of writes has left, kept by the decision.
    struct Book {
        accounts: Vec<Account>,
        /// What each account opened with, set apart from the decision's own figure.
        openings: BTreeMap<AccountId, Decimal>,
        transactions: Vec<TransactionDetails>,
        transfers: Vec<MovedMoney>,
        /// Of any investment, each with its account.
        movements: Vec<Movement>,
        archived: BTreeSet<AccountId>,
    }

    impl Book {
        fn new(numbers: &mut Numbers) -> Self {
            // The last two are a few units from a bound, so that some writes are refused.
            let near = ["999999999999999000", "-999999999999999000"].map(str::to_owned);
            let small =
                (0..3).map(|_| Decimal::new(numbers.below(1_000_000) as i64, 2).to_string());
            let holdings: Vec<String> = small.chain(near).collect();
            let currencies = [Currency::COP, Currency::USD, Currency::EUR];
            let accounts: Vec<Account> = holdings
                .iter()
                .zip(currencies.into_iter().cycle())
                .map(|(held, currency)| Account {
                    currency,
                    ..account(None, held)
                })
                .collect();
            Self {
                openings: accounts
                    .iter()
                    .map(|account| (account.id, account.balance.amount()))
                    .collect(),
                accounts,
                transactions: Vec::new(),
                transfers: Vec::new(),
                movements: Vec::new(),
                archived: BTreeSet::new(),
            }
        }

        fn random(&self, numbers: &mut Numbers) -> TransactionDetails {
            let account = &self.accounts[numbers.below(5) as usize];
            let kind = [Income, Expense][numbers.below(2) as usize];
            let amount = Decimal::new(1 + numbers.below(50_000) as i64, 2);
            details(account, kind, &amount.to_string())
        }

        /// Between two accounts whose currencies differ but for the first and the fourth, and the
        /// second and the fifth.
        fn random_transfer(&self, numbers: &mut Numbers) -> NewTransfer {
            let from = numbers.below(5) as usize;
            let to = (from + 1 + numbers.below(4) as usize) % 5;
            let (from, to) = (&self.accounts[from], &self.accounts[to]);
            let mut amount =
                || Amount::new(Decimal::new(1 + numbers.below(50_000) as i64, 2)).unwrap();
            NewTransfer {
                accounts: TransferAccounts::new(from.id, to.id).unwrap(),
                sent: amount(),
                received: (from.currency != to.currency).then(amount),
                occurred_at: AT,
                note: None,
            }
        }

        /// Those a write may lock.
        fn active(&self) -> Vec<Account> {
            let active = |account: &&Account| !self.archived.contains(&account.id);
            self.accounts.iter().filter(active).cloned().collect()
        }

        /// Empties an account and archives it, as a person does with one they closed.
        fn archive(&mut self, numbers: &mut Numbers) {
            let account = self.accounts[numbers.below(5) as usize].clone();
            let held = account.balance.amount();
            if held != Decimal::ZERO && !self.archived.contains(&account.id) {
                let kind = if held > Decimal::ZERO {
                    Expense
                } else {
                    Income
                };
                let last = details(&account, kind, &held.abs().to_string());
                assert!(self.take(LedgerWrite::Record(&last)));
                self.transactions.push(last);
            }
            self.archived.insert(account.id);
        }

        /// A buy, a sell, a deposit or a withdrawal of an investment in pesos.
        fn random_movement(&self, numbers: &mut Numbers) -> (Movement, NamedAccount) {
            let account = &self.accounts[numbers.below(5) as usize];
            let mut amount =
                || Amount::new(Decimal::new(1 + numbers.below(50_000) as i64, 2)).unwrap();
            let named = NamedAccount {
                id: account.id,
                amount: (account.currency != Currency::COP).then(&mut amount),
            };
            let cash = MovementFigures::Cash { amount: amount() };
            // Its worth has more places than money, and may round to 0.
            let trade = MovementFigures::Trade {
                quantity: Quantity::new(Decimal::new(1 + numbers.below(9_999) as i64, 4)).unwrap(),
                unit_price: UnitPrice::new(Decimal::new(numbers.below(9_999) as i64, 3)).unwrap(),
            };
            let (kind, figures) = [
                (MovementKind::Buy, trade),
                (MovementKind::Sell, trade),
                (MovementKind::Deposit, cash),
                (MovementKind::Withdrawal, cash),
            ][numbers.below(4) as usize];
            let movement = Movement::new(MovementId::generate(), kind, AT, figures);
            (movement.unwrap(), named)
        }

        /// One random write of a movement: whether it was taken.
        fn step_movements(&mut self, numbers: &mut Numbers) -> bool {
            let held = self.movements.len() as u64;
            if held > 0 && numbers.below(3) == 0 {
                let index = numbers.below(held) as usize;
                let gone = self.movements[index];
                let id = gone.account().unwrap().id;
                let account = among(&self.accounts, id).unwrap().clone();
                let archived = self.archived.contains(&id);
                let undone = movement_account::undo(&gone, account, archived, AT);
                let taken = self.keep(undone.map(|account| vec![account]));
                if taken {
                    self.movements.remove(index);
                }
                return taken;
            }
            let (movement, named) = self.random_movement(numbers);
            let done = movement_account::record(movement, named, Currency::COP, &self.active(), AT);
            self.movements.extend(done.as_ref().ok().map(|done| done.0));
            self.keep(done.map(|(_, account)| vec![account]))
        }

        /// Keeps the accounts a write leaves, or nothing when a bound refused it; whether it was
        /// taken.
        fn keep(&mut self, after: Result<Vec<Account>, CapitalError>) -> bool {
            match after {
                Ok(after) => {
                    for changed in after {
                        let kept = self.accounts.iter_mut().find(|kept| kept.id == changed.id);
                        *kept.unwrap() = changed;
                    }
                    true
                }
                Err(CapitalError::AccountNotFound) => {
                    assert!(!self.archived.is_empty(), "every account is active");
                    false
                }
                Err(error) => {
                    assert_eq!(error.code(), CapitalError::BALANCE_OUT_OF_RANGE);
                    false
                }
            }
        }

        /// Decides `write` on every active account; whether it was taken.
        fn take(&mut self, write: LedgerWrite<'_>) -> bool {
            let after = decide(write, &self.active(), AT);
            self.keep(
                after.map(|posted| std::iter::once(posted.account).chain(posted.left).collect()),
            )
        }

        /// One random write of a transfer: whether it was taken.
        fn step_transfers(&mut self, numbers: &mut Numbers) -> bool {
            let both = |sides: TransferSides| vec![sides.from, sides.to];
            let held = self.transfers.len() as u64;
            if held > 0 && numbers.below(3) == 0 {
                let index = numbers.below(held) as usize;
                let undone = transfer::undo(self.transfers[index], &self.active(), AT);
                let taken = self.keep(undone.map(both));
                if taken {
                    self.transfers.remove(index);
                }
                return taken;
            }
            let new = self.random_transfer(numbers);
            let done = transfer::record(TransferId::generate(), new, &self.active(), AT);
            let money = done.as_ref().ok().map(|done| done.transfer.money);
            self.transfers.extend(money);
            self.keep(done.map(|done| both(done.sides)))
        }

        /// One random write of a transaction: whether it was taken.
        fn step_transactions(&mut self, numbers: &mut Numbers) -> bool {
            let new = self.random(numbers);
            let held = self.transactions.len() as u64;
            match numbers.below(4) {
                1 | 2 if held > 0 => {
                    let index = numbers.below(held) as usize;
                    let old = self.transactions[index].clone();
                    let taken = self.take(LedgerWrite::Edit {
                        before: &old,
                        after: &new,
                    });
                    if taken {
                        self.transactions[index] = new;
                    }
                    taken
                }
                3 if held > 0 => {
                    let index = numbers.below(held) as usize;
                    let old = self.transactions[index].clone();
                    let taken = self.take(LedgerWrite::Delete(&old));
                    if taken {
                        self.transactions.remove(index);
                    }
                    taken
                }
                _ => {
                    let taken = self.take(LedgerWrite::Record(&new));
                    if taken {
                        self.transactions.push(new);
                    }
                    taken
                }
            }
        }

        #[track_caller]
        fn assert_adds_up(&self, seed: u64) {
            for account in &self.accounts {
                // An archived one holds 0, and what it opened with moves instead: whatever is left
                // still adds up to the 0.
                let archived = self.archived.contains(&account.id);
                assert!(!archived || account.balance.is_zero(), "seed {seed}");
                let opening = self.openings[&account.id];
                let kept = account.opening_balance.map_or(opening, Balance::amount);
                assert!(archived || kept == opening, "seed {seed}");
                let mut expected = kept;
                for transaction in &self.transactions {
                    if transaction.account == account.id {
                        match transaction.kind() {
                            Income => expected += transaction.amount.amount(),
                            Expense => expected -= transaction.amount.amount(),
                        }
                    }
                }
                for money in &self.transfers {
                    if money.accounts.from() == account.id {
                        expected -= money.sent.amount();
                    }
                    if money.accounts.to() == account.id {
                        expected += money.received.amount();
                    }
                }
                for posting in self.movements.iter().filter_map(Movement::posting) {
                    if posting.account == account.id {
                        expected += posting.net;
                    }
                }
                assert_eq!(account.balance.amount(), expected, "seed {seed}");
            }
        }
    }

    #[test]
    fn after_any_writes_each_balance_is_its_opening_one_and_all_that_moved_it() {
        let (mut refused, mut moved_openings) = (0, 0);
        for seed in 0..50 {
            let mut numbers = Numbers(seed);
            let mut book = Book::new(&mut numbers);
            for _ in 0..200 {
                // One account in some of the runs, late enough for it to have a history.
                if numbers.below(400) == 0 {
                    book.archive(&mut numbers);
                }
                let taken = match numbers.below(4) {
                    0 => book.step_transfers(&mut numbers),
                    1 => book.step_movements(&mut numbers),
                    _ => book.step_transactions(&mut numbers),
                };
                if !taken {
                    refused += 1;
                }
                book.assert_adds_up(seed);
            }
            let moved = |account: &&Account| {
                let opening = account.opening_balance.map(Balance::amount);
                opening.is_some_and(|opening| opening != book.openings[&account.id])
            };
            moved_openings += book.accounts.iter().filter(moved).count();
        }
        assert!(
            moved_openings > 0,
            "no movement of an archived account went"
        );
        assert!(refused > 0, "no write met a bound");
    }
}
