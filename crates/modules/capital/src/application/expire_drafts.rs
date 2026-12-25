//! `ExpireDrafts`: what no one confirmed in 30 days is erased (BAR-43 spec §3.9; BAR-49 plan R7).

use std::sync::Arc;

use barras_kernel::Clock;

use crate::domain::draft;
use crate::domain::errors::CapitalError;
use crate::ports::DraftStore;

/// Closes every draft that has waited for more than 30 days, and erases what each holds.
pub struct ExpireDrafts {
    pub drafts: Arc<dyn DraftStore>,
    pub clock: Arc<dyn Clock>,
}

impl ExpireDrafts {
    /// How many were closed. It asks the store until none is left: each closed is one fewer, and
    /// none grows old enough meanwhile, since the clock is read once.
    pub async fn execute(&self) -> Result<u64, CapitalError> {
        let now = self.clock.now();
        let before = draft::expired_before(now);
        let mut expired = 0;
        loop {
            match self.drafts.expire(before, now).await? {
                0 => return Ok(expired),
                more => expired += more,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::UserId;
    use time::Duration;

    use crate::application::tests::{
        ago, assert_unavailable, discard, drafts_of, purchase, read, receipt,
    };
    use crate::testing::Fakes;

    #[tokio::test]
    async fn everyone_s_drafts_of_more_than_30_days_are_closed_and_no_other() {
        let fakes = Fakes::default();
        let (ana, bea) = (UserId::generate(), UserId::generate());
        let parts = || Some(purchase(100, ago(1)));
        // More than one batch of the fake.
        for text in ["one", "two", "three"] {
            read(&fakes, receipt(ana, text, parts())).await;
        }
        read(&fakes, receipt(bea, "one", parts())).await;
        let closed = read(&fakes, receipt(bea, "closed", parts())).await;
        discard(&fakes, bea, closed.id).await.unwrap();
        fakes.clock.advance(Duration::microseconds(1));
        let kept = read(&fakes, receipt(ana, "four", parts())).await;
        fakes.clock.advance(Duration::days(30));

        assert_eq!(fakes.expire_drafts().execute().await.unwrap(), 4);

        assert_eq!(drafts_of(&fakes, ana).await, [kept]);
        assert_eq!(drafts_of(&fakes, bea).await, []);
        assert_eq!(fakes.expire_drafts().execute().await.unwrap(), 0);
    }

    #[tokio::test]
    async fn a_store_that_is_down_is_unavailable() {
        let fakes = Fakes::default();
        fakes.drafts.outage.set(true);
        assert_unavailable(fakes.expire_drafts().execute().await);
    }
}
