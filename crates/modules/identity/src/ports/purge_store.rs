//! `PurgeStore`, what the job reads and writes of the deletions (BAR-112 plan S3).

use async_trait::async_trait;
use barras_kernel::UserId;
use time::OffsetDateTime;

use crate::domain::email_address::EmailAddress;
use crate::domain::errors::IdentityError;

/// What the job reads and writes. Pages are in keyset order, so that a row the run could not
/// finish is never read twice in one run.
#[async_trait]
pub trait PurgeStore: Send + Sync {
    /// Deletions not completed and not warned, by `(requested_at, user)` after the cursor, with
    /// the address to warn.
    async fn unwarned(
        &self,
        after: Option<(OffsetDateTime, UserId)>,
        limit: u16,
    ) -> Result<Vec<UnwarnedDeletion>, IdentityError>;

    /// Writes `warned_at` and `due_at` on the deletion only when its `requested_at` and
    /// `due_at` are still those read. Answers whether it did.
    async fn mark_warned(&self, warned: Warned) -> Result<bool, IdentityError>;

    /// Deletions that `may_go` at `now`, by `(due_at, user)` after the cursor.
    async fn due(
        &self,
        now: OffsetDateTime,
        after: Option<(OffsetDateTime, UserId)>,
        limit: u16,
    ) -> Result<Vec<DueDeletion>, IdentityError>;

    /// One transaction (S7): the person locked `FOR UPDATE SKIP LOCKED`, then their deletion
    /// `FOR UPDATE`, which a request and a cancel change only under the person's lock; `may_go`
    /// asked again, the consents copied, the user deleted, the deletion completed.
    async fn purge(&self, user: UserId, now: OffsetDateTime) -> Result<Purge, IdentityError>;
}

/// A deletion the job warns, as it read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnwarnedDeletion {
    pub user: UserId,
    pub address: EmailAddress,
    pub requested_at: OffsetDateTime,
    pub due_at: OffsetDateTime,
}

/// A warning that left: the deletion as it was read, the due time the email named, and when.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Warned {
    pub user: UserId,
    pub requested_at: OffsetDateTime,
    pub due_at: OffsetDateTime,
    pub new_due_at: OffsetDateTime,
    pub at: OffsetDateTime,
}

/// A deletion that may go, as the job read it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DueDeletion {
    pub user: UserId,
    pub due_at: OffsetDateTime,
    /// Whether its warning is marked: `warned_at` is set.
    pub warned: bool,
}

/// What became of a purge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Purge {
    /// Deleted; the address it had, for the last email, and whether it had been warned.
    Deleted { address: EmailAddress, warned: bool },
    /// Someone else holds the person, or the person is gone: the next run sees.
    Passed,
    /// Cancelled, made again or moved later since it was read.
    NotDue,
}
