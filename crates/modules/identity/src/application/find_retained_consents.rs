//! `FindRetainedConsents`: the proof of consent kept of the accounts deleted under an address
//! (BAR-97 spec §3.12).

use std::sync::Arc;

use crate::domain::email_address::EmailAddress;
use crate::domain::errors::IdentityError;
use crate::ports::{DeletionStore, RetainedProof, RetentionDigester};

/// Finds, for each account deleted under the address, when it went and the consents it accepted,
/// the oldest first and each apart, so that two accounts of one address are never mixed (BAR-112
/// plan R8). The address is found by its digest under the retention key alone.
pub struct FindRetainedConsents {
    pub retention: Arc<dyn RetentionDigester>,
    pub deletions: Arc<dyn DeletionStore>,
}

impl FindRetainedConsents {
    pub async fn execute(
        &self,
        address: &EmailAddress,
    ) -> Result<Vec<RetainedProof>, IdentityError> {
        let digest = self.retention.address(address);
        self.deletions.retained(&digest).await
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;
    use time::{Duration, OffsetDateTime};

    use super::*;
    use crate::domain::consent::ConsentVersion;
    use crate::ports::RetainedConsent;
    use crate::testing::{FakeRetentionDigester, Fakes};

    fn address(text: &str) -> EmailAddress {
        EmailAddress::parse(text).unwrap()
    }

    /// An account deleted `days` after the epoch, which had accepted `versions` a day before.
    fn proof(days: i64, versions: &[&str]) -> RetainedProof {
        let deleted_at = OffsetDateTime::UNIX_EPOCH + Duration::days(days);
        let consents = versions.iter().map(|version| RetainedConsent {
            version: ConsentVersion::parse(version).unwrap(),
            accepted_at: deleted_at - Duration::days(1),
        });
        RetainedProof {
            deleted_at,
            consents: consents.collect(),
        }
    }

    async fn find(fakes: &Fakes, text: &str) -> Result<Vec<RetainedProof>, &'static str> {
        let found = fakes.find_retained_consents().execute(&address(text)).await;
        found.map_err(|error| error.code())
    }

    #[tokio::test]
    async fn finds_each_account_deleted_under_the_address_apart_the_oldest_first() {
        let fakes = Fakes::default();
        let ana = fakes.retention.address(&address("ana@example.com"));
        let eva = fakes.retention.address(&address("eva@example.com"));
        let older = proof(10, &["v1"]);
        let newer = proof(40, &["v1", "v2"]);
        fakes.database.retain(ana, newer.clone());
        fakes.database.retain(eva, proof(20, &["v1"]));
        fakes.database.retain(ana, older.clone());

        assert_eq!(
            find(&fakes, "ana@example.com").await,
            Ok(vec![older, newer])
        );
        assert_eq!(find(&fakes, "leo@example.com").await, Ok(vec![]));
    }

    #[tokio::test]
    async fn a_proof_kept_under_another_key_is_not_found() {
        let fakes = Fakes::default();
        let ana = address("ana@example.com");
        let other_key = FakeRetentionDigester::new(1);
        fakes
            .database
            .retain(other_key.address(&ana), proof(10, &["v1"]));

        assert_eq!(find(&fakes, "ana@example.com").await, Ok(vec![]));
    }

    #[tokio::test]
    async fn a_store_that_is_down_is_unavailable() {
        let fakes = Fakes::default();
        fakes.database.deletion_outage.set(true);

        let refused = find(&fakes, "ana@example.com").await;

        assert_eq!(refused, Err("IDENTITY_UNAVAILABLE"));
    }
}
