//! `PushReceipts`, the push service asked what became of the messages it took (BAR-57 plan R11).

use std::collections::HashMap;

use async_trait::async_trait;

use crate::domain::errors::SettingsError;
use crate::domain::push_ticket::{PushTicketId, Receipt};

/// The most tickets the service answers for at once.
pub const RECEIPTS_AT_ONCE: u16 = 1_000;

/// A failure is `PushUnavailable`, or `PushRefused` when the service refuses our credentials.
#[async_trait]
pub trait PushReceipts: Send + Sync {
    /// The receipt of each of the tickets, `RECEIPTS_AT_ONCE` at most, that has one. The service does
    /// not tell one not ready yet from one it no longer keeps: both are left out.
    async fn read(
        &self,
        tickets: &[PushTicketId],
    ) -> Result<HashMap<PushTicketId, Receipt>, SettingsError>;
}
