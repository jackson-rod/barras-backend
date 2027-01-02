//! `ReachedAlertStore`: the alerts of everybody, as the job that fires them sees them.

use async_trait::async_trait;
use time::OffsetDateTime;

use crate::domain::errors::MarketsError;
use crate::domain::price_alert::PriceAlertId;
use crate::domain::reached_alert::ReachedAlert;

/// Failures answer `MarketsError::Unavailable`.
#[async_trait]
pub trait ReachedAlertStore: Send + Sync {
    /// The waiting alerts that a minute bar of the last `LOOKED_BACK_MINUTES` reached, one that starts
    /// at or after the moment they were turned on, the first turned on first. In one query, however
    /// many wait.
    async fn reached(&self, now: OffsetDateTime) -> Result<Vec<ReachedAlert>, MarketsError>;

    /// Marks as fired at `at`, in one step, those of `alerts` that still wait since the same moment,
    /// and answers which. One that another step holds is passed over, never waited for.
    async fn fire(
        &self,
        alerts: &[ReachedAlert],
        at: OffsetDateTime,
    ) -> Result<Vec<PriceAlertId>, MarketsError>;

    /// Makes those of `alerts` that `fire` marked at `fired_at` wait again, since they were turned on,
    /// in one step, and answers how many. One changed since, or that another step holds, is passed
    /// over.
    async fn put_back(
        &self,
        alerts: &[ReachedAlert],
        fired_at: OffsetDateTime,
    ) -> Result<usize, MarketsError>;
}
