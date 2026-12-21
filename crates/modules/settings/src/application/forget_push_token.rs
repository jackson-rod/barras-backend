//! `ForgetPushToken`: removes the push token of the session that asks, so that its phone is sent
//! nothing more (BAR-97 spec §3.15; BAR-31 plan S3).

use std::sync::Arc;

use barras_kernel::{SessionId, UserId};

use crate::domain::errors::SettingsError;
use crate::ports::DeviceTokenStore;

/// The session that asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ForgetPushTokenInput {
    pub user: UserId,
    pub session: SessionId,
}

/// Removes the session's token; a session without one is no failure.
pub struct ForgetPushToken {
    pub tokens: Arc<dyn DeviceTokenStore>,
}

impl ForgetPushToken {
    pub async fn execute(&self, input: ForgetPushTokenInput) -> Result<(), SettingsError> {
        self.tokens.forget(input.user, input.session).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::application::KeepPushTokenInput;
    use crate::application::tests::assert_unavailable;
    use crate::domain::push_token::PushToken;
    use crate::testing::Fakes;

    async fn kept(fakes: &Fakes, user: UserId, session: SessionId) {
        let input = KeepPushTokenInput {
            user,
            session,
            token: PushToken::new("ExponentPushToken[kept]").unwrap(),
        };
        fakes.keep_push_token().execute(input).await.unwrap();
    }

    async fn forget(fakes: &Fakes, user: UserId, session: SessionId) -> Result<(), SettingsError> {
        let input = ForgetPushTokenInput { user, session };
        fakes.forget_push_token().execute(input).await
    }

    #[tokio::test]
    async fn removes_the_sessions_token() {
        let fakes = Fakes::default();
        let (user, session) = (UserId::generate(), SessionId::generate());
        kept(&fakes, user, session).await;

        forget(&fakes, user, session).await.unwrap();

        assert_eq!(fakes.device_tokens.kept(session), None);
    }

    #[tokio::test]
    async fn a_session_without_a_token_is_no_failure() {
        let fakes = Fakes::default();
        let (user, session) = (UserId::generate(), SessionId::generate());

        forget(&fakes, user, session).await.unwrap();

        assert_eq!(fakes.device_tokens.kept(session), None);
    }

    #[tokio::test]
    async fn a_session_of_another_person_keeps_its_token() {
        let fakes = Fakes::default();
        let session = SessionId::generate();
        kept(&fakes, UserId::generate(), session).await;

        forget(&fakes, UserId::generate(), session).await.unwrap();

        assert!(fakes.device_tokens.kept(session).is_some());
    }

    #[tokio::test]
    async fn the_store_failing_is_unavailable() {
        let fakes = Fakes::default();
        fakes.device_tokens.outage.set(true);

        let answer = forget(&fakes, UserId::generate(), SessionId::generate()).await;

        assert_unavailable(answer);
    }
}
