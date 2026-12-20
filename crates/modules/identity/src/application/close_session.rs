//! `CloseSession`: a live session closes one of its person's (BAR-97 spec §3.6).

use std::sync::Arc;

use barras_kernel::{Clock, SessionId};

use crate::domain::errors::IdentityError;
use crate::domain::session::{Asker, SessionLifetimes};
use crate::ports::SessionStore;

/// Closes the session given, which may be the one that asks. The access token alone does not
/// vouch for the asker, since it outlives a session closed: the store checks theirs first
/// (ADR-0047).
pub struct CloseSession {
    pub sessions: Arc<dyn SessionStore>,
    pub clock: Arc<dyn Clock>,
}

impl CloseSession {
    pub async fn execute(&self, asker: Asker, session: SessionId) -> Result<(), IdentityError> {
        self.sessions
            .close(asker, session, self.clock.now(), SessionLifetimes::STANDARD)
            .await
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::{AppError, UserId};

    use super::*;
    use crate::domain::email_address::EmailAddress;
    use crate::testing::{FakeIssuer, Fakes};

    async fn close(fakes: &Fakes, asker: Asker, session: SessionId) -> Result<(), &'static str> {
        let closed = fakes.close_session().execute(asker, session).await;
        closed.map_err(|error| error.code())
    }

    #[tokio::test]
    async fn closes_another_session_which_refreshes_no_more() {
        let fakes = Fakes::default();
        let address = EmailAddress::parse("ana@example.com").unwrap();
        let lost = fakes.sign_in(&address).await.unwrap();
        let asking = fakes.sign_in(&address).await.unwrap();
        let asker = FakeIssuer::asker(&asking.access_token);

        let target = FakeIssuer::asker(&lost.access_token).session;
        assert_eq!(close(&fakes, asker, target).await, Ok(()));

        let refused = fakes.refresh_session().execute(lost.refresh_token).await;
        assert_eq!(refused.unwrap_err().code(), "SESSION_ENDED");
        let refreshed = fakes.refresh_session().execute(asking.refresh_token).await;
        assert!(refreshed.is_ok());
    }

    #[tokio::test]
    async fn the_session_that_asks_closes_itself_and_then_closes_nothing() {
        let fakes = Fakes::default();
        let other = fakes.asker("ana@example.com").await;
        let asker = fakes.asker("ana@example.com").await;

        assert_eq!(close(&fakes, asker, asker.session).await, Ok(()));

        for target in [asker.session, other.session] {
            assert_eq!(close(&fakes, asker, target).await, Err("SESSION_ENDED"));
        }
    }

    #[tokio::test]
    async fn a_session_that_is_not_a_live_one_of_the_asker_s_is_not_found() {
        let fakes = Fakes::default();
        let idle = fakes.asker("ana@example.com").await;
        fakes.clock.advance(SessionLifetimes::STANDARD.idle);
        let (closed, asker) = (
            fakes.asker("ana@example.com").await,
            fakes.asker("ana@example.com").await,
        );
        close(&fakes, asker, closed.session).await.unwrap();
        let eva = fakes.asker("eva@example.com").await;

        for target in [
            idle.session,
            closed.session,
            eva.session,
            SessionId::generate(),
        ] {
            let refused = close(&fakes, asker, target).await;
            assert_eq!(refused, Err("SESSION_NOT_FOUND"));
        }
        assert_eq!(close(&fakes, eva, eva.session).await, Ok(()));
    }

    #[tokio::test]
    async fn an_asker_without_a_live_session_is_told_so_whatever_the_target() {
        let fakes = Fakes::default();
        let idle = fakes.asker("ana@example.com").await;
        fakes.clock.advance(SessionLifetimes::STANDARD.idle);
        let live = fakes.asker("ana@example.com").await;
        let eva = fakes.asker("eva@example.com").await;
        let borrowed = Asker {
            user: live.user,
            session: eva.session,
        };
        let gone = Asker {
            user: UserId::generate(),
            session: live.session,
        };

        for asker in [idle, borrowed, gone] {
            for target in [live.session, eva.session, SessionId::generate()] {
                assert_eq!(close(&fakes, asker, target).await, Err("SESSION_ENDED"));
            }
        }
        assert_eq!(close(&fakes, live, live.session).await, Ok(()));
        assert_eq!(close(&fakes, eva, eva.session).await, Ok(()));
    }

    #[tokio::test]
    async fn a_store_that_is_down_is_unavailable() {
        let fakes = Fakes::default();
        let asker = fakes.asker("ana@example.com").await;
        fakes.database.outage.set(true);

        let refused = close(&fakes, asker, asker.session).await;

        assert_eq!(refused, Err("IDENTITY_UNAVAILABLE"));
    }
}
