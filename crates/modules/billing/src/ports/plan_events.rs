//! `PlanEvents`, which tells a person's app that their plan changed.

use async_trait::async_trait;
use barras_kernel::UserId;

#[async_trait]
pub trait PlanEvents: Send + Sync {
    /// Sends `entitlements.changed` to the person, with no data. It is called after the change is
    /// committed, and has no answer: an event lost is logged by the adapter, without saying whose,
    /// and the next refresh brings the plan (BAR-54 plan R10).
    async fn plan_changed(&self, user: UserId);
}
