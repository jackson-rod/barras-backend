//! `KeepPushToken`: keeps the push token of the session that asks, moving it from any other
//! session that held it (BAR-97 spec §3.15; BAR-31 plan R4, R5, S3).

use std::sync::Arc;

use barras_kernel::{Clock, SessionId, UserId};

use crate::domain::errors::SettingsError;
use crate::domain::push_token::PushToken;
use crate::ports::DeviceTokenStore;

/// The session that asks, and the token its phone was given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeepPushTokenInput {
    pub user: UserId,
    pub session: SessionId,
    pub token: PushToken,
}

/// Keeps the session's token at the clock's time. A session that is gone writes nothing and is no
/// failure.
pub struct KeepPushToken {
    pub tokens: Arc<dyn DeviceTokenStore>,
    pub clock: Arc<dyn Clock>,
}

impl KeepPushToken {
    pub async fn execute(&self, input: KeepPushTokenInput) -> Result<(), SettingsError> {
        self.tokens
            .keep(input.user, input.session, &input.token, self.clock.now())
            .await
    }
}

#[cfg(test)]
mod tests {
    use time::Duration;

    use super::*;

    use crate::application::tests::assert_unavailable;
    use crate::testing::{Fakes, Kept};

    fn token(n: u8) -> PushToken {
        PushToken::new(&format!("ExponentPushToken[token-{n}]")).unwrap()
    }

    async fn keep(fakes: &Fakes, user: UserId, session: SessionId, token: PushToken) {
        let input = KeepPushTokenInput {
            user,
            session,
            token,
        };
        fakes.keep_push_token().execute(input).await.unwrap();
    }

    #[tokio::test]
    async fn keeps_the_token_at_the_clocks_time_and_replaces_it() {
        let fakes = Fakes::default();
        let (user, session) = (UserId::generate(), SessionId::generate());
        keep(&fakes, user, session, token(1)).await;
        fakes.clock.advance(Duration::minutes(1));

        keep(&fakes, user, session, token(2)).await;

        let kept = Kept {
            user,
            token: token(2),
            updated_at: fakes.clock.now(),
        };
        assert_eq!(fakes.device_tokens.kept(session), Some(kept));
    }

    #[tokio::test]
    async fn moves_the_token_from_the_session_that_held_it() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let (before, after) = (SessionId::generate(), SessionId::generate());
        keep(&fakes, user, before, token(1)).await;

        keep(&fakes, user, after, token(1)).await;

        assert_eq!(fakes.device_tokens.kept(before), None);
        let kept = fakes.device_tokens.kept(after).unwrap();
        assert_eq!(kept.token, token(1));
    }

    #[tokio::test]
    async fn a_session_of_another_person_writes_nothing() {
        let fakes = Fakes::default();
        let (owner, stranger) = (UserId::generate(), UserId::generate());
        let session = SessionId::generate();
        keep(&fakes, owner, session, token(1)).await;

        keep(&fakes, stranger, session, token(2)).await;

        let kept = fakes.device_tokens.kept(session).unwrap();
        assert_eq!((kept.user, kept.token), (owner, token(1)));
    }

    #[tokio::test]
    async fn the_store_failing_is_unavailable() {
        let fakes = Fakes::default();
        fakes.device_tokens.outage.set(true);
        let input = KeepPushTokenInput {
            user: UserId::generate(),
            session: SessionId::generate(),
            token: token(1),
        };

        assert_unavailable(fakes.keep_push_token().execute(input).await);
    }
}
