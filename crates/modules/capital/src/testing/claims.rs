//! The tries at each kind of record, for the tests of the stores.

use crate::domain::account::{AccountId, NewAccount};
use crate::domain::claim::Attempt;
use crate::domain::content;
use crate::domain::investment::{InvestmentId, NewInvestment};
use crate::domain::movement::{Movement, MovementId, NewMovement};
use crate::domain::movement_account::NamedAccount;
use crate::domain::transaction::{NewTransaction, TransactionDetails, TransactionId};
use crate::domain::transfer::{NewTransfer, TransferId};

/// A try at a transaction that starts no repetition and that its use case has nothing against, for
/// a test of a store.
pub fn transaction_attempt(
    id: TransactionId,
    details: TransactionDetails,
) -> Attempt<TransactionId, NewTransaction> {
    Attempt {
        id,
        sent: content::of_transaction(&details),
        judged: Ok(details.into()),
    }
}

/// A try at a transfer, as `transaction_attempt` is at a transaction.
pub fn transfer_attempt(id: TransferId, new: NewTransfer) -> Attempt<TransferId, NewTransfer> {
    Attempt {
        id,
        sent: content::of_transfer(&new),
        judged: Ok(new),
    }
}

/// A try at a movement of `investment` that names `account`, as `transaction_attempt` is at a
/// transaction.
#[allow(clippy::expect_used)] // test support: the figures of a movement fit its kind
pub fn movement_attempt(
    investment: InvestmentId,
    movement: Movement,
    account: Option<NamedAccount>,
) -> Attempt<MovementId, Movement> {
    let new = NewMovement::new(movement.kind(), movement.occurred_at(), movement.figures());
    let new = new.expect("a movement is one its constructor made");
    Attempt {
        id: movement.id(),
        sent: content::of_movement(investment, &new, account),
        judged: Ok(movement),
    }
}

/// A try at an account, as `transaction_attempt` is at a transaction.
pub fn account_attempt(new: NewAccount) -> Attempt<AccountId, NewAccount> {
    Attempt {
        id: new.id,
        sent: content::of_account(&new),
        judged: Ok(new),
    }
}

/// A try at an investment, as `transaction_attempt` is at a transaction.
pub fn investment_attempt(new: NewInvestment) -> Attempt<InvestmentId, NewInvestment> {
    Attempt {
        id: new.id,
        sent: content::of_investment(&new),
        judged: Ok(new),
    }
}
