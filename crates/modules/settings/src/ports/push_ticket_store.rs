//! `PushTicketStore`, where the messages whose receipt is still to be read wait (BAR-57 plan R11).

use async_trait::async_trait;
use time::OffsetDateTime;

use crate::domain::errors::SettingsError;
use crate::domain::push_ticket::PushTicket;

/// Every failure of the store is `Unavailable`. A ticket that another transaction holds, as the purge
/// of its person does, is passed over by every write, never waited for.
#[async_trait]
pub trait PushTicketStore: Send + Sync {
    /// Keeps the tickets, in one statement. One of a session that is gone, or that a deletion holds,
    /// is passed over: its token goes with it.
    async fn keep(&self, tickets: &[PushTicket]) -> Result<(), SettingsError>;

    /// The tickets sent at `sent_by` or before, the oldest first and then by id, those after `after`
    /// alone.
    async fn due(
        &self,
        sent_by: OffsetDateTime,
        after: Option<&PushTicket>,
        limit: u16,
    ) -> Result<Vec<PushTicket>, SettingsError>;

    /// Forgets the tickets, whose receipts were read.
    async fn forget(&self, tickets: &[PushTicket]) -> Result<(), SettingsError>;

    /// Forgets the tickets sent at `sent_by` or before, and answers how many.
    async fn prune(&self, sent_by: OffsetDateTime) -> Result<u64, SettingsError>;
}
