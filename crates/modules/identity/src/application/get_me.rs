//! `GetMe`: the signed-in user's account (BAR-14 spec §3.11).

use std::sync::Arc;

use barras_kernel::UserId;

use crate::domain::errors::IdentityError;
use crate::domain::sign_in::Me;
use crate::ports::AccountStore;

/// Reads the account of the user an access token names, in one query (BAR-15 plan, R24); a user
/// who is gone is `SessionEnded` (BAR-28 plan R4).
pub struct GetMe {
    pub accounts: Arc<dyn AccountStore>,
}

impl GetMe {
    pub async fn execute(&self, user: UserId) -> Result<Me, IdentityError> {
        Ok(self.accounts.me(user).await?.me())
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::{AppError, Clock, Entitlements};

    use super::*;

    use crate::domain::email_address::EmailAddress;
    use crate::testing::Fakes;

    #[tokio::test]
    async fn answers_the_account_and_whether_its_consent_is_current() {
        let fakes = Fakes::default();
        let address = EmailAddress::parse("ana@example.com").unwrap();
        let signed_in = fakes.sign_in(&address).await.unwrap();

        let me = fakes.get_me().execute(signed_in.user.id).await.unwrap();
        assert_eq!(me, signed_in.user);
        assert_eq!(me.email, address);
        assert_eq!(me.entitlements, Entitlements::lite());
        assert!(me.consent_current);

        fakes.catalog.publish("v2", fakes.clock.now());
        let me = fakes.get_me().execute(signed_in.user.id).await.unwrap();
        assert!(!me.consent_current);
        assert_eq!(me.consent_version, signed_in.user.consent_version);
    }

    #[tokio::test]
    async fn a_user_who_is_gone_has_ended_their_session() {
        let fakes = Fakes::default();

        let error = fakes
            .get_me()
            .execute(UserId::generate())
            .await
            .unwrap_err();

        assert_eq!(error.code(), "SESSION_ENDED");
    }

    #[tokio::test]
    async fn a_store_that_is_down_is_unavailable() {
        let fakes = Fakes::default();
        let signed_in = fakes
            .sign_in(&EmailAddress::parse("ana@example.com").unwrap())
            .await
            .unwrap();
        fakes.database.outage.set(true);

        let error = fakes.get_me().execute(signed_in.user.id).await.unwrap_err();

        assert_eq!(error.code(), "IDENTITY_UNAVAILABLE");
    }
}
