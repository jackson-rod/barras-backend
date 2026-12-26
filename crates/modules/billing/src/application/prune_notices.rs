//! `PruneNotices`: the daily job that forgets the old notices (BAR-53 spec §3.18).

use std::sync::Arc;

use barras_kernel::Clock;
use time::Duration;

use crate::domain::errors::BillingError;
use crate::ports::NoticeStore;

/// How long a notice is kept: RevenueCat repeats one for some 80 minutes, and the rest is for
/// whoever looks into a purchase.
const KEPT_FOR: Duration = Duration::days(90);

/// Deletes the notices older than 90 days, and answers how many.
pub struct PruneNotices {
    pub notices: Arc<dyn NoticeStore>,
    pub clock: Arc<dyn Clock>,
}

impl PruneNotices {
    pub async fn execute(&self) -> Result<u64, BillingError> {
        self.notices.prune(self.clock.now() - KEPT_FOR).await
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;

    use super::*;
    use crate::domain::external_text::{NoticeId, NoticeKind};
    use crate::testing::Fakes;

    #[tokio::test]
    async fn a_notice_is_kept_90_days_and_no_more() {
        let fakes = Fakes::default();
        let id = NoticeId::parse("n-1").unwrap();
        let kind = NoticeKind::parse("RENEWAL").unwrap();
        let first_kept = fakes.clock.now();
        fakes.database.keep(&id, &kind, first_kept).await.unwrap();
        // Kept again by another request at once: the first stays.
        fakes
            .database
            .keep(&id, &kind, first_kept + Duration::days(1))
            .await
            .unwrap();

        fakes.clock.advance(KEPT_FOR);
        assert_eq!(fakes.prune_notices().execute().await.unwrap(), 0);
        fakes.clock.advance(Duration::nanoseconds(1));
        assert_eq!(fakes.prune_notices().execute().await.unwrap(), 1);
        assert_eq!(fakes.database.notices(), []);
    }

    #[tokio::test]
    async fn a_store_that_is_down_is_unavailable() {
        let fakes = Fakes::default();
        fakes.database.outage.set(true);

        let failed = fakes.prune_notices().execute().await;

        assert_eq!(failed.unwrap_err().code(), "BILLING_UNAVAILABLE");
    }
}
