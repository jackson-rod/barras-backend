//! `AcceptConsent`: a signed-in user accepts the current consent (BAR-14 spec §3.1).

use std::sync::Arc;

use barras_kernel::{Clock, UserId};

use crate::domain::consent::ConsentVersion;
use crate::domain::errors::IdentityError;
use crate::domain::sign_in::Me;
use crate::ports::{AccountStore, ConsentCatalog, Plans};

/// What `AcceptConsent` takes: the user, and the version the app showed them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcceptConsentInput {
    pub user: UserId,
    pub consent: ConsentVersion,
}

/// Records the acceptance of the current version alone: an older one is `ConsentOutdated`,
/// so that the app shows the text it does not have.
pub struct AcceptConsent {
    pub catalog: Arc<dyn ConsentCatalog>,
    pub accounts: Arc<dyn AccountStore>,
    pub plans: Arc<dyn Plans>,
    pub clock: Arc<dyn Clock>,
}

impl AcceptConsent {
    pub async fn execute(&self, input: AcceptConsentInput) -> Result<Me, IdentityError> {
        if self.catalog.current().await?.version != input.consent {
            return Err(IdentityError::ConsentOutdated);
        }
        // Read before the write, so that a plan that cannot be read leaves nothing accepted.
        let entitlements = self.plans.of(input.user).await?;
        let now = self.clock.now();
        let account = self
            .accounts
            .accept(input.user, &input.consent, now)
            .await?;
        Ok(account.me(entitlements, now))
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::{AppError, Clock, Entitlements, Plan};

    use super::*;
    use crate::domain::email_address::EmailAddress;
    use crate::testing::Fakes;

    async fn signed_in_before_a_new_version(fakes: &Fakes) -> UserId {
        let signed_in = fakes
            .sign_in(&EmailAddress::parse("ana@example.com").unwrap())
            .await
            .unwrap();
        fakes.catalog.publish("v2", fakes.clock.now());
        signed_in.user.id
    }

    #[tokio::test]
    async fn the_current_version_makes_the_consent_current() {
        let fakes = Fakes::default();
        let user = signed_in_before_a_new_version(&fakes).await;

        let me = fakes
            .accept_consent()
            .execute(AcceptConsentInput {
                user,
                consent: fakes.consent(),
            })
            .await
            .unwrap();

        assert_eq!(me.consent_version.as_str(), "v2");
        assert!(me.consent_current);
        assert!(fakes.get_me().execute(user).await.unwrap().consent_current);
    }

    #[tokio::test]
    async fn an_older_version_is_outdated() {
        let fakes = Fakes::default();
        let user = signed_in_before_a_new_version(&fakes).await;

        let error = fakes
            .accept_consent()
            .execute(AcceptConsentInput {
                user,
                consent: ConsentVersion::parse("v1").unwrap(),
            })
            .await
            .unwrap_err();

        assert_eq!(error.code(), "CONSENT_OUTDATED");
        assert!(!fakes.get_me().execute(user).await.unwrap().consent_current);
    }

    #[tokio::test]
    async fn a_user_without_an_account_is_unavailable() {
        let fakes = Fakes::default();

        let error = fakes
            .accept_consent()
            .execute(AcceptConsentInput {
                user: UserId::generate(),
                consent: fakes.consent(),
            })
            .await
            .unwrap_err();

        assert_eq!(error.code(), "IDENTITY_UNAVAILABLE");
    }

    #[tokio::test]
    async fn a_store_that_is_down_is_unavailable() {
        let fakes = Fakes::default();
        let user = signed_in_before_a_new_version(&fakes).await;
        let input = AcceptConsentInput {
            user,
            consent: fakes.consent(),
        };

        fakes.database.outage.set(true);
        let accounts_down = fakes.accept_consent().execute(input.clone()).await;
        fakes.database.outage.set(false);
        fakes.catalog.outage.set(true);
        let catalog_down = fakes.accept_consent().execute(input).await;

        assert_eq!(accounts_down.unwrap_err().code(), "IDENTITY_UNAVAILABLE");
        assert_eq!(catalog_down.unwrap_err().code(), "IDENTITY_UNAVAILABLE");
    }

    #[tokio::test]
    async fn the_account_is_on_its_plan() {
        let fakes = Fakes::default();
        let user = signed_in_before_a_new_version(&fakes).await;
        let pro = Entitlements::new(Plan::Pro, None);
        fakes.plans.put(user, pro);

        let me = fakes
            .accept_consent()
            .execute(AcceptConsentInput {
                user,
                consent: fakes.consent(),
            })
            .await
            .unwrap();

        assert_eq!(me.entitlements, pro);
    }

    #[tokio::test]
    async fn a_plan_that_cannot_be_read_is_unavailable_and_accepts_nothing() {
        let fakes = Fakes::default();
        let user = signed_in_before_a_new_version(&fakes).await;
        fakes.plans.outage.set(true);

        let refused = fakes
            .accept_consent()
            .execute(AcceptConsentInput {
                user,
                consent: fakes.consent(),
            })
            .await;

        assert_eq!(refused.unwrap_err().code(), "IDENTITY_UNAVAILABLE");
        fakes.plans.outage.set(false);
        assert!(!fakes.get_me().execute(user).await.unwrap().consent_current);
    }
}
