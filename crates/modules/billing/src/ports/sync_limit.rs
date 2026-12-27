//! `SyncLimit`, how often a person may ask for a reading.

use async_trait::async_trait;
use barras_kernel::UserId;

use crate::domain::errors::BillingError;

#[async_trait]
pub trait SyncLimit: Send + Sync {
    /// Counts one reading the person asks for: past 20 of theirs in an hour, or 240 of everybody's
    /// in a minute, it is `RateLimited`, with when the next one may be asked (BAR-53 spec §3.4;
    /// BAR-54 plan R8b).
    async fn sync(&self, user: UserId) -> Result<(), BillingError>;
}
