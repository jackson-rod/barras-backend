//! Billing's `PlanEvents`, bridged to the person's own channel of the realtime gateway (BAR-54 plan
//! R10): the app that hears it refreshes its session.

use std::sync::Arc;

use async_trait::async_trait;
use barras_adapter_realtime::ENTITLEMENTS_CHANGED;
use barras_adapter_redis::{EventLog, UserEvent};
use barras_billing::ports::PlanEvents;
use barras_bootstrap::with_sources;
use barras_kernel::{Clock, UserId};

pub(crate) struct UserPlanEvents {
    pub(crate) log: EventLog,
    pub(crate) clock: Arc<dyn Clock>,
}

#[async_trait]
impl PlanEvents for UserPlanEvents {
    async fn plan_changed(&self, user: UserId) {
        let event = UserEvent {
            kind: ENTITLEMENTS_CHANGED.to_owned(),
            at: self.clock.now(),
            data: serde_json::json!({}),
        };
        if let Err(error) = self.log.append(user, &event).await {
            // Without saying whose: the next refresh brings the plan.
            tracing::warn!(
                error = %with_sources(&error),
                "a change of plan was not sent to the person's app"
            );
        }
    }
}
