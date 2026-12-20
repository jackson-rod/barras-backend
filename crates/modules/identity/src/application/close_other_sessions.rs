//! `CloseOtherSessions`: a live session closes every other one of its person's (BAR-97 spec §3.6).

use std::sync::Arc;

use barras_kernel::Clock;

use crate::domain::errors::IdentityError;
use crate::domain::session::{Asker, SessionLifetimes};
use crate::ports::SessionStore;

/// Closes every live session of the asker's but the one that asks, and answers how many. The
/// store checks the one that asks first, as it does for `CloseSession` (ADR-0047).
pub struct CloseOtherSessions {
    pub sessions: Arc<dyn SessionStore>,
    pub clock: Arc<dyn Clock>,
}

impl CloseOtherSessions {
    pub async fn execute(&self, asker: Asker) -> Result<u64, IdentityError> {
        self.sessions
            .close_others(asker, self.clock.now(), SessionLifetimes::STANDARD)
            .await
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;

    use super::*;
    use crate::domain::session::LISTED_SESSIONS;
    use crate::testing::Fakes;

    async fn close_others(fakes: &Fakes, asker: Asker) -> Result<u64, &'static str> {
        let closed = fakes.close_other_sessions().execute(asker).await;
        closed.map_err(|error| error.code())
    }

    #[tokio::test]
    async fn closes_every_live_session_but_the_one_that_asks_and_counts_them() {
        let fakes = Fakes::default();
        fakes.asker("ana@example.com").await;
        fakes.clock.advance(SessionLifetimes::STANDARD.idle);
        let asker = fakes.asker("ana@example.com").await;
        let eva = fakes.asker("eva@example.com").await;
        for _ in 0..=LISTED_SESSIONS {
            fakes.asker("ana@example.com").await;
        }

        // Neither the session past its idle end nor another person's is counted.
        let expected = u64::try_from(LISTED_SESSIONS).unwrap() + 1;
        assert_eq!(close_others(&fakes, asker).await, Ok(expected));
        assert_eq!(close_others(&fakes, asker).await, Ok(0));

        for (asker, left) in [(asker, asker.session), (eva, eva.session)] {
            let listed = fakes.list_sessions().execute(asker).await.unwrap();
            let listed: Vec<_> = listed.iter().map(|listed| listed.session.id).collect();
            assert_eq!(listed, [left]);
        }
    }

    #[tokio::test]
    async fn an_asker_whose_session_was_closed_closes_nothing() {
        let fakes = Fakes::default();
        let closed = fakes.asker("ana@example.com").await;
        let live = fakes.asker("ana@example.com").await;
        assert_eq!(close_others(&fakes, live).await, Ok(1));

        assert_eq!(close_others(&fakes, closed).await, Err("SESSION_ENDED"));

        assert_eq!(close_others(&fakes, live).await, Ok(0));
    }

    #[tokio::test]
    async fn a_store_that_is_down_is_unavailable() {
        let fakes = Fakes::default();
        let asker = fakes.asker("ana@example.com").await;
        fakes.database.outage.set(true);

        let refused = close_others(&fakes, asker).await;

        assert_eq!(refused, Err("IDENTITY_UNAVAILABLE"));
    }
}
