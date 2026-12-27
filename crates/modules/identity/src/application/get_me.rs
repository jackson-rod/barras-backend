//! `GetMe`: the signed-in user's account (BAR-14 spec §3.11).

use std::sync::Arc;

use barras_kernel::{Clock, UserId};

use crate::domain::errors::IdentityError;
use crate::domain::sign_in::Me;
use crate::ports::{AccountStore, Plans};

/// Reads the account of the user an access token names, in one query (BAR-15 plan, R24), and
/// their plan; a user who is gone is `SessionEnded` (BAR-28 plan R4). A plan that cannot be read is
/// `Unavailable`: nothing is spent here, so the app asks again (BAR-54 plan R2).
pub struct GetMe {
    pub accounts: Arc<dyn AccountStore>,
    pub plans: Arc<dyn Plans>,
    pub clock: Arc<dyn Clock>,
}

impl GetMe {
    pub async fn execute(&self, user: UserId) -> Result<Me, IdentityError> {
        let account = self.accounts.me(user).await?;
        let entitlements = self.plans.of(user).await?;
        Ok(account.me(entitlements, self.clock.now()))
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::{AppError, Clock, Entitlements, Plan};
    use time::Duration;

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

    #[tokio::test]
    async fn the_plan_is_the_one_in_force() {
        let fakes = Fakes::default();
        let ana = fakes.asker("ana@example.com").await.user;
        let end = fakes.clock.now() + Duration::days(1);
        let pro = Entitlements::new(Plan::Pro, Some(end));
        fakes.plans.put(ana, pro);

        let before = fakes.get_me().execute(ana).await.unwrap();
        fakes.clock.set(end);
        let after = fakes.get_me().execute(ana).await.unwrap();

        assert_eq!(before.entitlements, pro);
        assert_eq!(after.entitlements, Entitlements::lite());
    }

    #[tokio::test]
    async fn a_plan_that_cannot_be_read_is_unavailable() {
        let fakes = Fakes::default();
        let ana = fakes.asker("ana@example.com").await.user;
        fakes.plans.outage.set(true);

        let error = fakes.get_me().execute(ana).await.unwrap_err();

        assert_eq!(error.code(), "IDENTITY_UNAVAILABLE");
        assert_eq!(fakes.plans.unread(), 0, "nothing went on with Lite");
    }
}
