//! The claims of ids, which the fakes of every store share, as the table `record_claims` is one.

use std::sync::Mutex;

use barras_kernel::UserId;
use time::OffsetDateTime;

use super::lock;
use crate::domain::account::{AccountId, NewAccount};
use crate::domain::claim::{self, Attempt, Claim, ClaimId, RecordKind};
use crate::domain::content::Content;
use crate::domain::errors::CapitalError;
use crate::domain::investment::{InvestmentId, NewInvestment};
use crate::domain::movement::{Movement, MovementId, NewMovement};
use crate::domain::movement_account::NamedAccount;
use crate::domain::transaction::{TransactionDetails, TransactionId};
use crate::domain::transfer::{NewTransfer, TransferId};

/// A try at a transaction that its use case has nothing against, for a test of a store.
pub fn transaction_attempt(
    id: TransactionId,
    details: TransactionDetails,
) -> Attempt<TransactionId, TransactionDetails> {
    Attempt {
        id,
        sent: Content::of_transaction(&details),
        judged: Ok(details),
    }
}

/// A try at a transfer, as `transaction_attempt` is at a transaction.
pub fn transfer_attempt(id: TransferId, new: NewTransfer) -> Attempt<TransferId, NewTransfer> {
    Attempt {
        id,
        sent: Content::of_transfer(&new),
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
        sent: Content::of_movement(investment, &new, account),
        judged: Ok(movement),
    }
}

/// A try at an account, as `transaction_attempt` is at a transaction.
pub fn account_attempt(new: NewAccount) -> Attempt<AccountId, NewAccount> {
    Attempt {
        id: new.id,
        sent: Content::of_account(&new),
        judged: Ok(new),
    }
}

/// A try at an investment, as `transaction_attempt` is at a transaction.
pub fn investment_attempt(new: NewInvestment) -> Attempt<InvestmentId, NewInvestment> {
    Attempt {
        id: new.id,
        sent: Content::of_investment(&new),
        judged: Ok(new),
    }
}

/// A row of the table `record_claims`, which here holds what was sent rather than its digest.
#[derive(Debug)]
struct ClaimRow {
    id: ClaimId,
    user: UserId,
    kind: RecordKind,
    claim: Claim<Content>,
    deleted_at: Option<OffsetDateTime>,
}

/// Everyone's claims.
#[derive(Debug, Default)]
pub(super) struct FakeClaims(Mutex<Vec<ClaimRow>>);

impl FakeClaims {
    /// Whether a try under `id` is a repeat, or why it is refused. A first one writes no claim
    /// here: its store calls `keep` once nothing refused the record, as a step refused is dropped.
    pub(super) fn is_repeat(
        &self,
        user: UserId,
        id: ClaimId,
        sent: &Content,
    ) -> Result<bool, CapitalError> {
        let rows = lock(&self.0);
        let Some(row) = rows.iter().find(|row| row.id == id) else {
            return Ok(false);
        };
        let own = (row.user == user).then_some(&row.claim);
        claim::decide(own, sent)?;
        Ok(true)
    }

    /// Claims `id` for the record made from what was `sent`.
    pub(super) fn keep(&self, user: UserId, id: ClaimId, sent: Content) {
        lock(&self.0).push(ClaimRow {
            id,
            user,
            kind: sent.kind(),
            claim: Claim::Kept(sent),
            deleted_at: None,
        });
    }

    /// Leaves `id` claimed by a deleted record, and forgets the person's claims that guard nothing
    /// any more.
    pub(super) fn delete(&self, user: UserId, kind: RecordKind, id: ClaimId, at: OffsetDateTime) {
        let mut rows = lock(&self.0);
        let spent = claim::spent_before(at);
        rows.retain(|row| row.user != user || row.deleted_at.is_none_or(|gone| gone >= spent));
        let Some(row) = rows.iter_mut().find(|row| row.id == id) else {
            rows.push(ClaimRow {
                id,
                user,
                kind,
                claim: Claim::Deleted,
                deleted_at: Some(at),
            });
            return;
        };
        if (row.user, row.kind) == (user, kind) {
            row.claim = Claim::Deleted;
            row.deleted_at = Some(at);
        }
    }
}
