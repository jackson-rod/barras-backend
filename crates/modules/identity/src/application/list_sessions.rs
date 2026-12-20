//! `ListSessions`: a person's live sessions (BAR-97 spec §3.6).

use std::sync::Arc;

use barras_kernel::Clock;

use crate::domain::errors::IdentityError;
use crate::domain::session::{Asker, LiveSession, SessionLifetimes};
use crate::ports::SessionStore;

/// A session of the list, and whether it is the one that asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedSession {
    pub session: LiveSession,
    pub current: bool,
}

/// Lists the asker's live sessions, the last used first. It checks no session: one that has ended
/// since its access token was issued still reads the list, in which none is current (ADR-0047).
pub struct ListSessions {
    pub sessions: Arc<dyn SessionStore>,
    pub clock: Arc<dyn Clock>,
}

impl ListSessions {
    pub async fn execute(&self, asker: Asker) -> Result<Vec<ListedSession>, IdentityError> {
        let live = self
            .sessions
            .live(asker.user, self.clock.now(), SessionLifetimes::STANDARD)
            .await?;
        Ok(live
            .into_iter()
            .map(|session| ListedSession {
                current: session.id == asker.session,
                session,
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::{AppError, SessionId};
    use time::Duration;

    use super::*;
    use crate::domain::device_name::DeviceName;
    use crate::domain::digests::TokenHash;
    use crate::domain::email_address::EmailAddress;
    use crate::domain::session::{LISTED_SESSIONS, NewSession};
    use crate::ports::{AccountStore, Refreshed};
    use crate::testing::Fakes;

    /// Each session of the list, and whether it is current.
    async fn list(fakes: &Fakes, asker: Asker) -> Vec<(SessionId, bool)> {
        let listed = fakes.list_sessions().execute(asker).await.unwrap();
        listed
            .iter()
            .map(|listed| (listed.session.id, listed.current))
            .collect()
    }

    #[tokio::test]
    async fn lists_the_live_sessions_the_last_used_first_and_marks_the_one_that_asks() {
        let fakes = Fakes::default();
        let first = fakes.asker("ana@example.com").await;
        fakes.clock.advance(Duration::MINUTE);
        let second = fakes.asker("ana@example.com").await;
        fakes.asker("eva@example.com").await;

        assert_eq!(
            list(&fakes, first).await,
            [(second.session, false), (first.session, true)]
        );
        assert_eq!(
            list(&fakes, second).await,
            [(second.session, true), (first.session, false)]
        );
    }

    #[tokio::test]
    async fn a_session_is_listed_with_its_device_s_name_and_its_times() {
        let fakes = Fakes::default();
        let asker = fakes.asker("ana@example.com").await;
        let (started, token) = (fakes.clock.now(), TokenHash::from_bytes([7; 32]));
        let device_name = Some(DeviceName::parse("iPhone 17 Pro").unwrap());
        let new = NewSession {
            token,
            device_name: device_name.clone(),
        };
        let address = EmailAddress::parse("ana@example.com").unwrap();
        let named = fakes
            .database
            .sign_up_or_in(&address, &fakes.consent(), new, started)
            .await
            .unwrap();
        fakes.clock.advance(Duration::HOUR);
        let (next, used) = (TokenHash::from_bytes([8; 32]), fakes.clock.now());
        let rotated = fakes
            .database
            .rotate(token, next, used, SessionLifetimes::STANDARD)
            .await;
        assert!(matches!(rotated, Ok(Refreshed::Rotated(_))));

        let listed = fakes.list_sessions().execute(asker).await.unwrap();

        let expected = LiveSession {
            id: named.session,
            device_name,
            created_at: started,
            last_used_at: used,
        };
        assert_eq!(listed[0].session, expected);
        assert_eq!(listed[1].session.device_name, None);
    }

    #[tokio::test]
    async fn an_ended_session_is_not_listed_and_still_reads_the_others() {
        let fakes = Fakes::default();
        let idle = fakes.asker("ana@example.com").await;
        fakes.clock.advance(SessionLifetimes::STANDARD.idle);
        let closed = fakes.asker("ana@example.com").await;
        let live = fakes.asker("ana@example.com").await;
        fakes
            .close_session()
            .execute(live, closed.session)
            .await
            .unwrap();

        for ended in [idle, closed] {
            assert_eq!(list(&fakes, ended).await, [(live.session, false)]);
        }
    }

    #[tokio::test]
    async fn lists_the_sessions_used_last_up_to_the_limit() {
        let fakes = Fakes::default();
        let oldest = fakes.asker("ana@example.com").await;
        fakes.clock.advance(Duration::MINUTE);
        for _ in 0..LISTED_SESSIONS {
            fakes.asker("ana@example.com").await;
        }

        let listed = list(&fakes, oldest).await;

        assert_eq!(listed.len(), LISTED_SESSIONS);
        assert!(!listed.contains(&(oldest.session, true)));
    }

    #[tokio::test]
    async fn a_store_that_is_down_is_unavailable() {
        let fakes = Fakes::default();
        let asker = fakes.asker("ana@example.com").await;
        fakes.database.outage.set(true);

        let error = fakes.list_sessions().execute(asker).await.unwrap_err();

        assert_eq!(error.code(), "IDENTITY_UNAVAILABLE");
    }
}
