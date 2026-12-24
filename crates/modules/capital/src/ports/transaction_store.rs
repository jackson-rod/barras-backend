//! `TransactionStore`, where a person's income and expenses live (BAR-43 spec §3.2, §3.3).

use async_trait::async_trait;
use barras_kernel::{Page, PageLimit, UserId};
use time::OffsetDateTime;

use crate::domain::account::Account;
use crate::domain::errors::CapitalError;
use crate::domain::ledger::Posting;
use crate::domain::transaction::{
    Transaction, TransactionDetails, TransactionFilter, TransactionId, TransactionKey,
};

/// A person's transactions, whose writes keep the balances of their accounts. Each write is one
/// step (ADR-0039) and happens at `at`, the time the use case read from the kernel's `Clock`. It
/// locks the transaction's row, then the accounts by id, then the category, so that no two writes
/// wait for each other in a circle, decides with `ledger::decide` on what it then holds, and
/// changes nothing when anything refuses it (BAR-44 plan R3, R4). Before any of these it holds the
/// person, whom a deletion of theirs holds first.
///
/// Another person's transaction, or none, is `TransactionNotFound`. An account the write names that
/// is another person's, archived or none is `AccountNotFound`, the one an edit leaves included. An
/// own category that is another person's, archived, of another kind or none is `CategoryNotFound`;
/// but an edit that keeps the category keeps it though it was archived since. Every failure of the
/// store is `Unavailable`.
#[async_trait]
pub trait TransactionStore: Send + Sync {
    /// Records the transaction under `id`, and answers it with its account. A person at the limit
    /// of `limits::may_record_transaction` is `TransactionLimitReached`, before anything else is
    /// looked at; records at once may each pass it, and leave a few over.
    async fn record(
        &self,
        user: UserId,
        id: TransactionId,
        details: TransactionDetails,
        at: OffsetDateTime,
    ) -> Result<TransactionRecorded, CapitalError>;

    /// Sets the person's transaction to `details`, and answers it with the accounts it changed.
    async fn edit(
        &self,
        user: UserId,
        id: TransactionId,
        details: TransactionDetails,
        at: OffsetDateTime,
    ) -> Result<TransactionRecorded, CapitalError>;

    /// Deletes the person's transaction for good, and answers the account without it.
    async fn delete(
        &self,
        user: UserId,
        id: TransactionId,
        at: OffsetDateTime,
    ) -> Result<Account, CapitalError>;

    /// The person's transactions that meet `filter`, newest first by date and then by id, those of
    /// archived accounts included: at most `limit`, from the one after `after`. An account or a
    /// category of the filter that is not the person's is `AccountNotFound` or `CategoryNotFound`;
    /// an archived one is still theirs.
    async fn list(
        &self,
        user: UserId,
        filter: TransactionFilter,
        limit: PageLimit,
        after: Option<TransactionKey>,
    ) -> Result<Page<Transaction>, CapitalError>;
}

/// A transaction as it was stored, and the accounts the write changed, after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransactionRecorded {
    pub transaction: Transaction,
    pub accounts: Posting,
}
