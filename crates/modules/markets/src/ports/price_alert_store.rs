//! `PriceAlertStore`: what each person asked to be told of.

use async_trait::async_trait;
use barras_kernel::UserId;
use time::OffsetDateTime;

use crate::domain::claim::{Attempt, Made};
use crate::domain::errors::MarketsError;
use crate::domain::price_alert::{AlertLevel, NewPriceAlert, PriceAlert, PriceAlertId};

/// Each person's price alerts, `ALERT_LIMIT` at most. Every method reads what the last write left,
/// and an alert of another person's is not found. Failures answer `MarketsError::Unavailable`.
#[async_trait]
pub trait PriceAlertStore: Send + Sync {
    /// The person's alerts, the newest first, in one query.
    async fn list(&self, user: UserId) -> Result<Vec<PriceAlert>, MarketsError>;

    async fn find(&self, user: UserId, id: PriceAlertId) -> Result<PriceAlert, MarketsError>;

    /// Makes the alert, turned on at `at`, once: a repeat answers it as it is now, before anything
    /// refuses it. A first try is refused by what it was judged, then by `price_alert::may_add`, in
    /// one step that no other write of the person's that adds a waiting one crosses.
    async fn create(
        &self,
        user: UserId,
        attempt: Attempt<PriceAlertId, NewPriceAlert>,
        at: OffsetDateTime,
    ) -> Result<Made<PriceAlert>, MarketsError>;

    /// Gives the alert another price and turns it on at `at`, whether it waited or had fired, unless
    /// `price_alert::may_wait` refuses it beside the others.
    async fn turn_on(
        &self,
        user: UserId,
        id: PriceAlertId,
        level: AlertLevel,
        at: OffsetDateTime,
    ) -> Result<PriceAlert, MarketsError>;

    /// Deletes the alert, whose id stays spent.
    async fn delete(
        &self,
        user: UserId,
        id: PriceAlertId,
        at: OffsetDateTime,
    ) -> Result<(), MarketsError>;
}
