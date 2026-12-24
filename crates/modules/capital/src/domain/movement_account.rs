//! The account the money of a movement comes out of or goes into, and what recording and deleting
//! the movement make of it (BAR-114 plan R3, R5 to R7; ADR-0055).

use barras_kernel::Currency;
use time::OffsetDateTime;

use crate::domain::account::{Account, AccountId};
use crate::domain::amount::{Amount, Value};
use crate::domain::errors::CapitalError;
use crate::domain::ledger::{self, Posting};
use crate::domain::movement::Movement;

/// The account a person names for a movement to record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NamedAccount {
    pub id: AccountId,
    /// What moves there, in the account's currency: written when it is not the investment's, and
    /// only then (`ledger::converted`).
    pub amount: Option<Amount>,
}

/// The account of a movement recorded, and what the movement took from it or brought to it, in the
/// account's currency. It may be 0, as what a trade is worth may round to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MovedAccount {
    pub id: AccountId,
    pub amount: Value,
}

/// `movement`, of an investment in `currency`, with the account named, and that account after it at
/// `at`, decided on `locked`, the person's active account of that id. In the investment's own
/// currency what moves is what the movement is worth. The account is found first, then the amount
/// is judged, and the balance last.
pub fn record(
    movement: Movement,
    named: NamedAccount,
    currency: Currency,
    locked: &[Account],
    at: OffsetDateTime,
) -> Result<(Movement, Account), CapitalError> {
    let account = ledger::among(locked, named.id)?;
    let amount = match ledger::converted(currency, account.currency, named.amount)? {
        Some(written) => written.into(),
        None => movement
            .figures()
            .worth()
            .ok_or(CapitalError::BalanceOutOfRange)?,
    };
    let moved = MovedAccount {
        id: named.id,
        amount,
    };
    // The boundary refuses an account for a kind that takes none, as a field.
    let movement = movement
        .moving(moved)
        .map_err(|_| CapitalError::MovementKindNotAllowed)?;
    let postings = movement.posting().into_iter().collect::<Vec<_>>();
    let account = ledger::apply(&postings, named.id, locked, at)?;
    Ok((movement, account))
}

/// The account of a deleted movement after it at `at`. An active one gets back what the movement
/// moved. An `archived` one, which holds 0 for good, keeps its balance, and its opening balance
/// moves instead, so that the two still add up: a movement recorded by mistake can be deleted
/// whatever became of its account (BAR-114 plan R7).
pub fn undo(
    movement: &Movement,
    account: Account,
    archived: bool,
    at: OffsetDateTime,
) -> Result<Account, CapitalError> {
    let Some(posting) = movement.posting() else {
        return Ok(account);
    };
    if archived {
        account.unposted(posting.net, at)
    } else {
        let given_back = Posting {
            net: -posting.net,
            ..posting
        };
        ledger::apply(
            &[given_back],
            account.id,
            std::slice::from_ref(&account),
            at,
        )
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;
    use rust_decimal::Decimal;

    use super::*;
    use crate::domain::account::NewAccount;
    use crate::domain::account_kind::AccountKind;
    use crate::domain::balance::Balance;
    use crate::domain::movement::{MovementFigures, MovementId};
    use crate::domain::movement_kind::MovementKind::{self, Buy, Deposit, Sell, Withdrawal};
    use crate::domain::name::Name;
    use crate::domain::quantity::{Quantity, UnitPrice};

    const AT: OffsetDateTime = OffsetDateTime::UNIX_EPOCH;

    fn decimal(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    fn account(currency: Currency, held: &str) -> Account {
        NewAccount {
            id: AccountId::generate(),
            name: Name::parse("Billetera").unwrap(),
            kind: AccountKind::Cash,
            institution: None,
            currency,
            balance: Balance::new(decimal(held)).unwrap(),
        }
        .open(AT)
    }

    fn trade(kind: MovementKind, quantity: &str, unit_price: &str) -> Movement {
        let figures = MovementFigures::Trade {
            quantity: Quantity::new(decimal(quantity)).unwrap(),
            unit_price: UnitPrice::new(decimal(unit_price)).unwrap(),
        };
        Movement::new(MovementId::generate(), kind, AT, figures).unwrap()
    }

    fn cash(kind: MovementKind, amount: &str) -> Movement {
        let amount = Amount::new(decimal(amount)).unwrap();
        let figures = MovementFigures::Cash { amount };
        Movement::new(MovementId::generate(), kind, AT, figures).unwrap()
    }

    fn named(account: &Account, amount: Option<&str>) -> NamedAccount {
        NamedAccount {
            id: account.id,
            amount: amount.map(|amount| Amount::new(decimal(amount)).unwrap()),
        }
    }

    /// What `movement`, of an investment in pesos, makes of an account that holds 10.
    fn after(movement: Movement, currency: Currency, amount: Option<&str>) -> (Decimal, Decimal) {
        let held = account(currency, "10");
        let locked = [held.clone()];
        let named = named(&held, amount);
        let (kept, after) = record(movement, named, Currency::COP, &locked, AT).unwrap();
        let moved = kept.account().unwrap();
        assert_eq!((moved.id, after.id), (held.id, held.id));
        assert_eq!(after.opening_balance, Some(held.balance));
        let undone = undo(&kept, after.clone(), false, AT).unwrap();
        assert_eq!(undone.balance, held.balance);
        (moved.amount.amount(), after.balance.amount())
    }

    #[test]
    fn buys_and_deposits_take_what_they_are_worth_and_sells_and_withdrawals_bring_it() {
        for (movement, moved, balance) in [
            (trade(Buy, "2", "7.5"), "15", "-5"),
            (trade(Sell, "2", "7.5"), "15", "25"),
            (cash(Deposit, "4"), "4", "6"),
            (cash(Withdrawal, "4"), "4", "14"),
            // Half a cent rounds away from zero, and less than that to nothing.
            (trade(Buy, "0.5", "0.01"), "0.01", "9.99"),
            (trade(Buy, "0.4", "0.01"), "0", "10"),
            (trade(Sell, "3", "0"), "0", "10"),
        ] {
            let expected = (decimal(moved), decimal(balance));
            assert_eq!(after(movement, Currency::COP, None), expected);
        }
    }

    #[test]
    fn between_two_currencies_the_account_moves_by_what_the_person_wrote() {
        let bought = after(trade(Buy, "2", "7000"), Currency::USD, Some("3.5"));
        assert_eq!(bought, (decimal("3.5"), decimal("6.5")));
        // What it is worth is not looked at: no value holds this one.
        let huge = trade(Sell, "900000000000", "900000000000");
        let sold = after(huge, Currency::USD, Some("1"));
        assert_eq!(sold, (decimal("1"), decimal("11")));
    }

    #[test]
    fn the_account_is_found_then_the_amount_judged_then_the_balance() {
        let pesos = account(Currency::COP, "999999999999999999");
        let dollars = account(Currency::USD, "0");
        let locked = [pesos.clone(), dollars.clone()];
        let none = account(Currency::COP, "0");
        for (movement, named, code) in [
            (
                cash(Deposit, "1"),
                named(&none, Some("1")),
                CapitalError::ACCOUNT_NOT_FOUND,
            ),
            (
                cash(Deposit, "1"),
                named(&dollars, None),
                CapitalError::CONVERTED_AMOUNT_NOT_VALID,
            ),
            (
                cash(Deposit, "1"),
                named(&pesos, Some("1")),
                CapitalError::CONVERTED_AMOUNT_NOT_VALID,
            ),
            (
                cash(Withdrawal, "1"),
                named(&pesos, None),
                CapitalError::BALANCE_OUT_OF_RANGE,
            ),
            // Worth more than any balance holds.
            (
                trade(Buy, "900000000000", "900000000000"),
                named(&pesos, None),
                CapitalError::BALANCE_OUT_OF_RANGE,
            ),
            (
                cash(MovementKind::Interest, "1"),
                named(&pesos, None),
                CapitalError::MOVEMENT_KIND_NOT_ALLOWED,
            ),
        ] {
            let refused = record(movement, named, Currency::COP, &locked, AT).unwrap_err();
            assert_eq!(refused.code(), code);
        }
    }

    #[test]
    fn an_archived_account_keeps_its_balance_of_0_and_its_opening_one_moves() {
        for (kind, opening) in [(Deposit, "4"), (Withdrawal, "-4")] {
            let held = account(Currency::COP, opening);
            let locked = [held.clone()];
            let named = named(&held, None);
            let (kept, emptied) =
                record(cash(kind, "4"), named, Currency::COP, &locked, AT).unwrap();
            assert!(emptied.balance.is_zero());

            // Nothing is left that moved it, so what it opened with is what it holds.
            let after = undo(&kept, emptied, true, AT).unwrap();

            assert!(after.balance.is_zero());
            assert_eq!(after.opening_balance, Some(after.balance));
        }
    }

    #[test]
    fn an_opening_balance_past_its_bound_is_refused() {
        let held = account(Currency::COP, "0");
        let withdrawn = cash(Withdrawal, "0.01").moving(MovedAccount {
            id: held.id,
            amount: Amount::new(decimal("0.01")).unwrap().into(),
        });
        let opening = Balance::new(decimal("999999999999999999.99")).ok();
        let archived = Account {
            opening_balance: opening,
            ..held
        };
        let refused = undo(&withdrawn.unwrap(), archived, true, AT).unwrap_err();
        assert_eq!(refused.code(), CapitalError::BALANCE_OUT_OF_RANGE);
    }

    #[test]
    fn a_movement_without_an_account_gives_nothing_back() {
        let held = account(Currency::COP, "10");
        let undone = undo(&cash(Deposit, "4"), held.clone(), false, AT).unwrap();
        assert_eq!(undone, held);
    }
}
