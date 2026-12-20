//! `ListConsents`: the consents a person gave (BAR-97 spec §3.8).

use std::sync::Arc;

use barras_kernel::UserId;

use crate::domain::consent::AcceptedConsent;
use crate::domain::errors::IdentityError;
use crate::ports::AccountStore;

/// Lists the versions of the consent the person accepted, the newest acceptance first, each with
/// the text they read then. No use case withdraws one: that is deleting the account.
pub struct ListConsents {
    pub accounts: Arc<dyn AccountStore>,
}

impl ListConsents {
    pub async fn execute(&self, user: UserId) -> Result<Vec<AcceptedConsent>, IdentityError> {
        self.accounts.consents(user).await
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::{AppError, Clock};
    use time::{Duration, OffsetDateTime};

    use super::*;
    use crate::application::AcceptConsentInput;
    use crate::domain::consent::ConsentVersion;
    use crate::testing::Fakes;

    async fn list(fakes: &Fakes, user: UserId) -> Vec<AcceptedConsent> {
        fakes.list_consents().execute(user).await.unwrap()
    }

    async fn accept_the_last_published(fakes: &Fakes, user: UserId) {
        let consent = fakes.consent();
        let input = AcceptConsentInput { user, consent };
        fakes.accept_consent().execute(input).await.unwrap();
    }

    /// `version` with the text the fake catalog publishes it with.
    fn accepted(version: &str, accepted_at: OffsetDateTime, current: bool) -> AcceptedConsent {
        AcceptedConsent {
            version: ConsentVersion::parse(version).unwrap(),
            text: format!("El consentimiento {version}."),
            accepted_at,
            current,
        }
    }

    /// The version listed as current, which `Me` must agree with.
    async fn current_as_me_says(fakes: &Fakes, user: UserId) -> Option<ConsentVersion> {
        let me = fakes.get_me().execute(user).await.unwrap();
        me.consent_current.then_some(me.consent_version)
    }

    fn current(listed: &[AcceptedConsent]) -> Option<ConsentVersion> {
        let current = listed.iter().find(|consent| consent.current);
        current.map(|consent| consent.version.clone())
    }

    #[tokio::test]
    async fn lists_each_version_accepted_with_its_own_text_the_newest_first() {
        let fakes = Fakes::default();
        let first = fakes.clock.now();
        let ana = fakes.asker("ana@example.com").await.user;
        fakes.clock.advance(Duration::DAY);
        let second = fakes.clock.now();
        fakes.catalog.publish("v2", second);
        accept_the_last_published(&fakes, ana).await;

        let listed = list(&fakes, ana).await;

        assert_eq!(
            listed,
            [accepted("v2", second, true), accepted("v1", first, false)]
        );
        assert_eq!(current(&listed), current_as_me_says(&fakes, ana).await);
    }

    #[tokio::test]
    async fn none_is_current_once_a_newer_version_is_published() {
        let fakes = Fakes::default();
        let first = fakes.clock.now();
        let ana = fakes.asker("ana@example.com").await.user;
        fakes.catalog.publish("v2", first);

        let listed = list(&fakes, ana).await;

        assert_eq!(listed, [accepted("v1", first, false)]);
        assert_eq!(current(&listed), current_as_me_says(&fakes, ana).await);
    }

    #[tokio::test]
    async fn two_accepted_at_once_go_by_version() {
        let fakes = Fakes::default();
        let now = fakes.clock.now();
        let ana = fakes.asker("ana@example.com").await.user;
        for version in ["v3", "v2"] {
            fakes.catalog.publish(version, now);
            accept_the_last_published(&fakes, ana).await;
        }

        let listed = list(&fakes, ana).await;

        let in_order = [("v1", false), ("v2", true), ("v3", false)];
        assert_eq!(
            listed,
            in_order.map(|(version, current)| accepted(version, now, current))
        );
    }

    #[tokio::test]
    async fn a_version_accepted_again_keeps_the_time_of_its_first_acceptance() {
        let fakes = Fakes::default();
        let first = fakes.clock.now();
        let ana = fakes.asker("ana@example.com").await.user;
        fakes.clock.advance(Duration::DAY);

        fakes.asker("ana@example.com").await;
        accept_the_last_published(&fakes, ana).await;

        assert_eq!(list(&fakes, ana).await, [accepted("v1", first, true)]);
    }

    #[tokio::test]
    async fn another_person_s_consents_are_never_shown() {
        let fakes = Fakes::default();
        let now = fakes.clock.now();
        let ana = fakes.asker("ana@example.com").await.user;
        fakes.catalog.publish("v2", now);
        let eva = fakes.asker("eva@example.com").await.user;

        assert_eq!(list(&fakes, ana).await, [accepted("v1", now, false)]);
        assert_eq!(list(&fakes, eva).await, [accepted("v2", now, true)]);
    }

    #[tokio::test]
    async fn a_person_who_is_gone_has_an_empty_list() {
        let fakes = Fakes::default();
        fakes.asker("ana@example.com").await;

        assert_eq!(list(&fakes, UserId::generate()).await, []);
    }

    #[tokio::test]
    async fn a_store_that_is_down_is_unavailable() {
        let fakes = Fakes::default();
        let ana = fakes.asker("ana@example.com").await.user;
        fakes.database.outage.set(true);

        let refused = fakes.list_consents().execute(ana).await;

        assert_eq!(refused.unwrap_err().code(), "IDENTITY_UNAVAILABLE");
    }
}
