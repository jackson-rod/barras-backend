//! `PersonZone`, where a person's time zone comes from (BAR-43 spec §3.5). Settings keeps it, so the
//! composition root bridges the two.

use async_trait::async_trait;
use barras_kernel::{TimeZone, UserId};

use crate::domain::errors::CapitalError;

/// The time zone a person's months are counted in. Every failure is `Unavailable`.
#[async_trait]
pub trait PersonZone: Send + Sync {
    /// The person's zone, `TimeZone::DEFAULT` until they have one.
    async fn of(&self, user: UserId) -> Result<TimeZone, CapitalError>;
}
