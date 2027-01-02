//! `TrackerPlans`: whose plan includes Pro's tracker, which billing knows.

use std::collections::HashSet;

use async_trait::async_trait;
use barras_kernel::UserId;

use crate::domain::errors::MarketsError;

#[async_trait]
pub trait TrackerPlans: Send + Sync {
    /// Those of `users` whose plan includes the lists and the alerts now, in one query, whatever their
    /// number.
    async fn with_the_tracker(
        &self,
        users: &HashSet<UserId>,
    ) -> Result<HashSet<UserId>, MarketsError>;
}
