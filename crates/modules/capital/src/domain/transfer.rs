//! `Transfer`: money a person moves between two of their accounts, neither income nor expense
//! (BAR-114 plan R2 to R4; ADR-0055).

use barras_kernel::{Currency, define_id};
use thiserror::Error;
use time::OffsetDateTime;

use crate::domain::account::{Account, AccountId};
use crate::domain::amount::Amount;
use crate::domain::errors::CapitalError;
use crate::domain::ledger::{self, Posting};
use crate::domain::note::Note;
use crate::domain::record_key::{Keyed, RecordId, RecordKey};

define_id!(
    /// Identifies a transfer.
    TransferId
);

impl RecordId for TransferId {
    fn read(text: &str) -> Option<Self> {
        Self::parse(text).ok()
    }
}

/// The account a transfer leaves and the one it reaches, never the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransferAccounts {
    from: AccountId,
    to: AccountId,
}

/// A transfer names one account twice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("a transfer goes from one account to another")]
pub struct SameAccountError;

impl TransferAccounts {
    pub fn new(from: AccountId, to: AccountId) -> Result<Self, SameAccountError> {
        if from == to {
            return Err(SameAccountError);
        }
        Ok(Self { from, to })
    }

    pub fn from(self) -> AccountId {
        self.from
    }

    pub fn to(self) -> AccountId {
        self.to
    }

    /// Both, which the store locks before it decides.
    pub fn ids(self) -> [AccountId; 2] {
        [self.from, self.to]
    }
}

/// A transfer to record, as the person says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewTransfer {
    pub accounts: TransferAccounts,
    /// In the currency of the account it leaves.
    pub sent: Amount,
    /// In the currency of the account it reaches: written between two currencies alone
    /// (`ledger::converted`).
    pub received: Option<Amount>,
    pub occurred_at: OffsetDateTime,
    pub note: Option<Note>,
}

/// The money a transfer moved, each side in its account's currency.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MovedMoney {
    pub accounts: TransferAccounts,
    pub sent: Amount,
    pub received: Amount,
}

/// A transfer, as recorded: it is never edited.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transfer {
    pub id: TransferId,
    pub money: MovedMoney,
    /// Its accounts', which never change: the list of accounts lacks an archived one, whose
    /// transfers are still shown.
    pub sent_currency: Currency,
    pub received_currency: Currency,
    pub occurred_at: OffsetDateTime,
    pub note: Option<Note>,
}

/// The two accounts of a transfer, as a write of it leaves them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferSides {
    pub from: Account,
    pub to: Account,
}

/// A transfer recorded, and its accounts after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transferred {
    pub transfer: Transfer,
    pub sides: TransferSides,
}

/// Where a transfer stands among those of its person.
pub type TransferKey = RecordKey<TransferId>;

impl Keyed<TransferId> for Transfer {
    fn key(&self) -> TransferKey {
        RecordKey::new(self.occurred_at, self.id)
    }
}

impl MovedMoney {
    /// What it does to each of its accounts.
    fn postings(self) -> [Posting; 2] {
        [
            Posting {
                account: self.accounts.from,
                net: -self.sent.amount(),
            },
            Posting {
                account: self.accounts.to,
                net: self.received.amount(),
            },
        ]
    }

    fn sides(
        self,
        postings: &[Posting],
        locked: &[Account],
        at: OffsetDateTime,
    ) -> Result<TransferSides, CapitalError> {
        let after = |id| ledger::apply(postings, id, locked, at);
        Ok(TransferSides {
            from: after(self.accounts.from)?,
            to: after(self.accounts.to)?,
        })
    }
}

/// The transfer `new` under `id`, and its accounts after it at `at`, decided on `locked`, the active
/// accounts of the person among the two: one that is missing is another person's, archived or none.
/// The amounts are judged once both accounts are found, and the balances last.
pub fn record(
    id: TransferId,
    new: NewTransfer,
    locked: &[Account],
    at: OffsetDateTime,
) -> Result<Transferred, CapitalError> {
    let currency = |id| ledger::among(locked, id).map(|account| account.currency);
    let sent_currency = currency(new.accounts.from)?;
    let received_currency = currency(new.accounts.to)?;
    let written = ledger::converted(sent_currency, received_currency, new.received)?;
    let money = MovedMoney {
        accounts: new.accounts,
        sent: new.sent,
        received: written.unwrap_or(new.sent),
    };
    Ok(Transferred {
        sides: money.sides(&money.postings(), locked, at)?,
        transfer: Transfer {
            id,
            money,
            sent_currency,
            received_currency,
            occurred_at: new.occurred_at,
            note: new.note,
        },
    })
}

/// The accounts of a deleted transfer after it at `at`, decided on `locked` as `record` does.
pub fn undo(
    money: MovedMoney,
    locked: &[Account],
    at: OffsetDateTime,
) -> Result<TransferSides, CapitalError> {
    let undone = money.postings().map(|posting| Posting {
        net: -posting.net,
        ..posting
    });
    money.sides(&undone, locked, at)
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;
    use rust_decimal::Decimal;

    use super::*;
    use crate::domain::account::NewAccount;
    use crate::domain::account_kind::AccountKind;
    use crate::domain::balance::Balance;
    use crate::domain::name::Name;

    const AT: OffsetDateTime = OffsetDateTime::UNIX_EPOCH;

    fn decimal(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    fn amount(text: &str) -> Amount {
        Amount::new(decimal(text)).unwrap()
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

    fn between(from: &Account, to: &Account, sent: &str, received: Option<&str>) -> NewTransfer {
        NewTransfer {
            accounts: TransferAccounts::new(from.id, to.id).unwrap(),
            sent: amount(sent),
            received: received.map(amount),
            occurred_at: AT,
            note: Some(Note::parse("Pago de Ana").unwrap()),
        }
    }

    fn held(sides: &TransferSides) -> [Decimal; 2] {
        [sides.from.balance.amount(), sides.to.balance.amount()]
    }

    #[test]
    fn an_account_never_transfers_to_itself() {
        let id = AccountId::generate();
        assert_eq!(TransferAccounts::new(id, id), Err(SameAccountError));
    }

    #[test]
    fn it_takes_from_one_account_and_brings_to_the_other_and_undone_leaves_them_as_they_were() {
        let (from, to) = (account(Currency::COP, "10"), account(Currency::COP, "-7"));
        // Whichever order they were locked in.
        let locked = [to.clone(), from.clone()];
        let id = TransferId::generate();
        let done = record(id, between(&from, &to, "12.5", None), &locked, AT).unwrap();

        assert_eq!((done.sides.from.id, done.sides.to.id), (from.id, to.id));
        assert_eq!(held(&done.sides), [decimal("-2.5"), decimal("5.5")]);
        assert_eq!(done.sides.from.opening_balance, Some(from.balance));
        assert_eq!(done.transfer.id, id);
        assert_eq!(done.transfer.money.received, amount("12.5"));

        let after = [done.sides.from, done.sides.to];
        let undone = undo(done.transfer.money, &after, AT).unwrap();
        assert_eq!(held(&undone), [decimal("10"), decimal("-7")]);
    }

    #[test]
    fn between_two_currencies_each_account_moves_by_its_own_amount() {
        let (from, to) = (account(Currency::USD, "10"), account(Currency::COP, "0"));
        let locked = [from.clone(), to.clone()];
        let new = between(&from, &to, "2", Some("8000"));
        let done = record(TransferId::generate(), new, &locked, AT).unwrap();
        assert_eq!(held(&done.sides), [decimal("8"), decimal("8000")]);
        assert_eq!(
            (done.transfer.sent_currency, done.transfer.received_currency),
            (Currency::USD, Currency::COP)
        );
    }

    #[test]
    fn it_refuses_an_account_not_locked_then_the_amounts_then_a_balance_past_its_bound() {
        let most = "999999999999999999.99";
        let (pesos, full) = (account(Currency::COP, "1"), account(Currency::COP, most));
        let dollars = account(Currency::USD, most);
        let locked = [pesos.clone(), full.clone(), dollars.clone()];
        let none = account(Currency::COP, "1");
        for (new, code) in [
            (
                between(&none, &dollars, "1", None),
                CapitalError::ACCOUNT_NOT_FOUND,
            ),
            (
                between(&dollars, &none, "1", None),
                CapitalError::ACCOUNT_NOT_FOUND,
            ),
            (
                between(&pesos, &dollars, "1", None),
                CapitalError::CONVERTED_AMOUNT_NOT_VALID,
            ),
            (
                between(&pesos, &full, "1", Some("1")),
                CapitalError::CONVERTED_AMOUNT_NOT_VALID,
            ),
            (
                between(&pesos, &full, "1", None),
                CapitalError::BALANCE_OUT_OF_RANGE,
            ),
        ] {
            let refused = record(TransferId::generate(), new, &locked, AT).unwrap_err();
            assert_eq!(refused.code(), code);
        }
    }

    #[test]
    fn debug_hides_the_amounts_and_the_note() {
        let (from, to) = (account(Currency::USD, "0"), account(Currency::COP, "0"));
        let shown = format!("{:?}", between(&from, &to, "7654", Some("9871")));
        assert!(shown.contains("Note(******)"), "{shown}");
        for hidden in ["7654", "9871", "Ana"] {
            assert!(!shown.contains(hidden), "{shown}");
        }
    }
}
