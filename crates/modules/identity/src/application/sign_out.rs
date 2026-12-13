//! `SignOut`: ends the session of a refresh token (BAR-14 spec §3.5).

use std::sync::Arc;

use barras_kernel::Clock;

use crate::domain::errors::IdentityError;
use crate::domain::refresh_token::RefreshToken;
use crate::ports::{Digester, SessionStore};

/// Revokes the session of the token given. An unknown token is no error, so that the answer
/// says nothing of the token.
pub struct SignOut {
    pub digester: Arc<dyn Digester>,
    pub sessions: Arc<dyn SessionStore>,
    pub clock: Arc<dyn Clock>,
}

impl SignOut {
    pub async fn execute(&self, token: RefreshToken) -> Result<(), IdentityError> {
        self.sessions
            .end(self.digester.token(&token), self.clock.now())
            .await
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;

    use crate::domain::email_address::EmailAddress;
    use crate::domain::refresh_token::RefreshToken;
    use crate::testing::Fakes;

    #[tokio::test]
    async fn ends_the_session_of_the_token() {
        let fakes = Fakes::default();
        let signed_in = fakes
            .sign_in(&EmailAddress::parse("ana@example.com").unwrap())
            .await
            .unwrap();

        fakes
            .sign_out()
            .execute(signed_in.refresh_token.clone())
            .await
            .unwrap();
        let refresh = fakes
            .refresh_session()
            .execute(signed_in.refresh_token)
            .await;

        assert_eq!(refresh.unwrap_err().code(), "SESSION_ENDED");
    }

    #[tokio::test]
    async fn an_unknown_token_changes_nothing() {
        let fakes = Fakes::default();
        let signed_in = fakes
            .sign_in(&EmailAddress::parse("ana@example.com").unwrap())
            .await
            .unwrap();
        let unknown = RefreshToken::parse(&"A".repeat(43)).unwrap();

        fakes.sign_out().execute(unknown).await.unwrap();

        assert!(
            fakes
                .refresh_session()
                .execute(signed_in.refresh_token)
                .await
                .is_ok()
        );
    }

    #[tokio::test]
    async fn a_store_that_is_down_is_unavailable() {
        let fakes = Fakes::default();
        fakes.sessions.outage.set(true);

        let error = fakes
            .sign_out()
            .execute(RefreshToken::parse(&"A".repeat(43)).unwrap())
            .await
            .unwrap_err();

        assert_eq!(error.code(), "IDENTITY_UNAVAILABLE");
    }
}
