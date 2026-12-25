//! `DraftStore`, where what was read and not yet confirmed waits for its person (BAR-43 spec §3.9;
//! BAR-49 plan R2, R4 to R7).

use async_trait::async_trait;
use barras_kernel::{Page, PageLimit, UserId};
use time::OffsetDateTime;

use crate::domain::claim::{Attempt, Made};
use crate::domain::draft::{Draft, DraftId, DraftKey, NewReading};
use crate::domain::errors::CapitalError;
use crate::domain::transaction::{TransactionDetails, TransactionId};
use crate::ports::TransactionRecorded;

/// A person's drafts, one for each source they sent. Each write is one step (ADR-0039) at `at`, the
/// time of the use case's clock, and changes nothing when anything refuses it. It holds the person
/// first, whom a deletion of theirs holds first too, and takes the draft's row before any account:
/// the deletion of a transaction takes the draft it was made from last, its accounts held, and that
/// draft is confirmed, so whoever holds it waits for no account.
///
/// Another person's draft, a closed one or none is `DraftNotFound`. Whichever way a draft is closed,
/// nothing of what it read stays but its fingerprint. Every failure of the store is `Unavailable`.
#[async_trait]
pub trait DraftStore: Send + Sync {
    /// Keeps what was read of a source, as `draft::decide` says by the draft the source made before:
    /// a new draft, or what was read now on the same one, is `Made::First`; one that waits for its
    /// person already is `Made::Repeat`, as it is; and one confirmed, whose transaction is still
    /// there, is `ReceiptAlreadyRecorded`. Two readings of a person's run one after the other.
    ///
    /// Only a source never read before meets the limits of `limits::may_draft`, before anything
    /// else. An account that is not an active one of the person's is `AccountNotFound`, and an own
    /// category proposed that is not is `CategoryNotFound`.
    async fn keep(
        &self,
        user: UserId,
        reading: NewReading,
        at: OffsetDateTime,
    ) -> Result<Made<Draft>, CapitalError>;

    /// The person's drafts that wait for them, the `Ready` ones, newest first by when each was read
    /// and then by id: at most `limit`, from the one after `after`.
    async fn list(
        &self,
        user: UserId,
        limit: PageLimit,
        after: Option<DraftKey>,
    ) -> Result<Page<Draft>, CapitalError>;

    /// The person's open draft of that id.
    async fn find(&self, user: UserId, id: DraftId) -> Result<Draft, CapitalError>;

    /// Records the transaction of `attempt` as `TransactionStore::record` does, and closes the
    /// draft with it. The id is claimed first, so a repeat answers the transaction as it is now,
    /// the draft closed since. For a first try, what `judged` refuses is refused, then a draft that
    /// is not open, then whatever refuses the transaction; and the draft stays open.
    async fn confirm(
        &self,
        user: UserId,
        id: DraftId,
        attempt: Attempt<TransactionId, TransactionDetails>,
        at: OffsetDateTime,
    ) -> Result<Made<TransactionRecorded>, CapitalError>;

    /// Closes the person's open draft, and records nothing.
    async fn discard(
        &self,
        user: UserId,
        id: DraftId,
        at: OffsetDateTime,
    ) -> Result<(), CapitalError>;

    /// Closes some of everyone's drafts that have waited since before `before`, the oldest first,
    /// and says how many: 0 when none is left. One that another step holds is passed over, so that
    /// the job waits for no one.
    async fn expire(&self, before: OffsetDateTime, at: OffsetDateTime)
    -> Result<u64, CapitalError>;
}
