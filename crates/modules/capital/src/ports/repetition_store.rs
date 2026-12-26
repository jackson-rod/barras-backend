//! `RepetitionStore`, where what a person asked to repeat every month lives (BAR-43 spec §3.17;
//! BAR-115 plan R2 to R9). `TransactionStore::record` starts one.

use async_trait::async_trait;
use barras_kernel::UserId;
use time::OffsetDateTime;

use crate::domain::errors::CapitalError;
use crate::domain::repetition::{DueRepetition, Repetition, RepetitionDetails, RepetitionId};
use crate::domain::transaction::TransactionId;

/// People's repetitions. The store reads each person's time zone itself, `TimeZone::DEFAULT` until
/// they have one, since the database alone knows the zones: from it come the day it is there, the
/// time their clock says and the start of a day, and the domain decides on those. Where
/// midnight happens twice, it is the one Postgres gives, the later, as for the start of a month.
///
/// Each write is one step (ADR-0039) at `at`, the time of the use case's clock, and changes nothing
/// when anything refuses it. It holds the person first, then locks the repetition's row, then the
/// accounts by id, then the category. The archive of an account takes no lock of a repetition: the
/// state of one is read from its account and never stored.
///
/// Another person's repetition, or none, is `RepetitionNotFound`. Every failure of the store is
/// `Unavailable`.
#[async_trait]
pub trait RepetitionStore: Send + Sync {
    /// Every repetition of the person's, those of archived accounts included, in the order they
    /// were started. No page: they are at most `limits::REPETITION_LIMIT`.
    async fn list(&self, user: UserId) -> Result<Vec<Repetition>, CapitalError>;

    /// Sets the repetition to `Repetition::changed` with `details`, and nothing it recorded. An
    /// account that is not an active one of the person's is `AccountNotFound`, the one it has
    /// included. A category of the other kind is `CategoryNotFound`, and so is an own one that is
    /// not an active one of the person's, unless it is the one the repetition has already.
    async fn change(
        &self,
        user: UserId,
        id: RepetitionId,
        details: RepetitionDetails,
        at: OffsetDateTime,
    ) -> Result<Repetition, CapitalError>;

    /// Deletes the repetition. What it recorded stays.
    async fn stop(&self, user: UserId, id: RepetitionId) -> Result<(), CapitalError>;

    /// Everyone's repetitions that are due at `at`, as `Repetition::is_due` says with the time in
    /// each person's zone, by id: at most 1,000, from the one after `after`. Empty when none is
    /// left.
    async fn due(
        &self,
        at: OffsetDateTime,
        after: Option<RepetitionId>,
    ) -> Result<Vec<DueRepetition>, CapitalError>;

    /// Records one month of a repetition, the next, as the transaction `transaction`, and moves
    /// `next_on` to `Repetition::following`, in one step. The transaction is
    /// `Repetition::occurrence` at the start of `next_on` in the person's zone, says it was
    /// repeated, and takes no claim. Its category may have been archived since.
    ///
    /// The locked row is judged again. One no longer due, as when another run recorded it, or its
    /// person changed or stopped it, archived its account, or was deleted or is being deleted, is
    /// `RepetitionStep::NotDue`, and nothing changes. What refuses a transaction made by hand
    /// refuses this one, in the same order: `TransactionLimitReached`, then `BalanceOutOfRange`.
    /// The repetition then stays due.
    async fn record_next(
        &self,
        due: DueRepetition,
        transaction: TransactionId,
        at: OffsetDateTime,
    ) -> Result<RepetitionStep, CapitalError>;
}

/// What a step of the job did with a repetition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepetitionStep {
    /// It recorded one month. A later one may be due too.
    Recorded,
    NotDue,
}
