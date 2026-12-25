//! `TransferStore`, where the money a person moves between their accounts is kept (BAR-114 plan R2
//! to R4, R8, R11).

use async_trait::async_trait;
use barras_kernel::{Page, PageLimit, UserId};
use time::OffsetDateTime;

use crate::domain::account::AccountId;
use crate::domain::claim::{Attempt, Made};
use crate::domain::errors::CapitalError;
use crate::domain::transfer::{
    NewTransfer, Transfer, TransferId, TransferKey, TransferSides, Transferred,
};

/// A person's transfers, whose writes keep the balances of both accounts. Each write is one step
/// (ADR-0039) and happens at `at`, the time the use case read from the kernel's `Clock`. It holds
/// the person, then the claim of the transfer's id, then its row, then the accounts by id, as a write
/// of a transaction does, decides with the functions of `domain::transfer` on what it then holds, and changes nothing when
/// anything refuses it.
///
/// Another person's transfer, or none, is `TransferNotFound`. An account of a write that is another
/// person's, archived or none is `AccountNotFound`. Every failure of the store is `Unavailable`.
#[async_trait]
pub trait TransferStore: Send + Sync {
    /// Records the transfer under the id of `attempt`, once, as
    /// [`TransactionStore::record`](crate::ports::TransactionStore::record) does, and answers it
    /// with both accounts. For a first try that `judged` does not refuse, a person at a limit of
    /// `limits::may_record_transfer`, as of a transaction's, is `TransferLimitReached`, before anything
    /// else is looked at;
    /// records at once may each pass it, and leave a few over.
    async fn record(
        &self,
        user: UserId,
        attempt: Attempt<TransferId, NewTransfer>,
        at: OffsetDateTime,
    ) -> Result<Made<Transferred>, CapitalError>;

    /// Deletes the person's transfer for good, and answers both accounts without it. Its id stays
    /// claimed, as a deleted transaction's does.
    async fn delete(
        &self,
        user: UserId,
        id: TransferId,
        at: OffsetDateTime,
    ) -> Result<TransferSides, CapitalError>;

    /// The person's transfers, those that leave or reach `account` alone when it is given, newest
    /// first by date and then by id, those of archived accounts included: at most `limit`, from the
    /// one after `after`. An account that is not the person's is `AccountNotFound`; an archived one
    /// is still theirs.
    async fn list(
        &self,
        user: UserId,
        account: Option<AccountId>,
        limit: PageLimit,
        after: Option<TransferKey>,
    ) -> Result<Page<Transfer>, CapitalError>;
}
