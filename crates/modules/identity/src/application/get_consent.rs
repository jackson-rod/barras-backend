//! `GetConsent`: the consent a person must accept (BAR-14 spec §3.1).

use std::sync::Arc;

use crate::domain::consent::Consent;
use crate::domain::errors::IdentityError;
use crate::ports::ConsentCatalog;

/// Reads the version published last.
pub struct GetConsent {
    pub catalog: Arc<dyn ConsentCatalog>,
}

impl GetConsent {
    pub async fn execute(&self) -> Result<Consent, IdentityError> {
        self.catalog.current().await
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::{AppError, Clock};

    use crate::testing::{FIRST_CONSENT, Fakes};

    #[tokio::test]
    async fn answers_the_version_published_last() {
        let fakes = Fakes::default();
        assert_eq!(
            fakes
                .get_consent()
                .execute()
                .await
                .unwrap()
                .version
                .as_str(),
            FIRST_CONSENT
        );

        fakes.catalog.publish("v2", fakes.clock.now());
        let consent = fakes.get_consent().execute().await.unwrap();

        assert_eq!(consent.version.as_str(), "v2");
        assert_eq!(consent.published_at, fakes.clock.now());
        assert!(!consent.text.is_empty());
    }

    #[tokio::test]
    async fn a_store_that_is_down_is_unavailable() {
        let fakes = Fakes::default();
        fakes.catalog.outage.set(true);

        let error = fakes.get_consent().execute().await.unwrap_err();

        assert_eq!(error.code(), "IDENTITY_UNAVAILABLE");
    }
}
