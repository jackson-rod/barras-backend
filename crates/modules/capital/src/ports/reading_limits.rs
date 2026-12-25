//! `ReadingLimits`, the limit on how many receipts a person has read.

use async_trait::async_trait;
use barras_kernel::UserId;

use crate::domain::errors::CapitalError;

/// The limit of BAR-49's plan (R5): 60 receipts an hour, by person.
#[async_trait]
pub trait ReadingLimits: Send + Sync {
    /// Counts a receipt the person sent to be read, and refuses it past the limit with
    /// `CapitalError::RateLimited`.
    async fn receipt(&self, user: UserId) -> Result<(), CapitalError>;
}
