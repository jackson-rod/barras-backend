//! `ConsentCatalog` on `barras.consent_versions`, read from the read pool: the versions come from
//! migrations, and a read that follows no write of its own needs no primary.

use async_trait::async_trait;
use barras_identity::domain::consent::{Consent, ConsentVersion};
use barras_identity::domain::errors::IdentityError;
use barras_identity::ports::ConsentCatalog;
use sqlx::PgPool;
use time::OffsetDateTime;

use super::{DATA_PROCESSING, StoreError, database};
use crate::Pools;

/// The consents published, the last of which every sign-up and sign-in accepts.
#[derive(Debug, Clone)]
pub struct ConsentRepository {
    pool: PgPool,
}

impl ConsentRepository {
    pub fn new(pools: &Pools) -> Self {
        Self {
            pool: pools.read().clone(),
        }
    }
}

#[async_trait]
impl ConsentCatalog for ConsentRepository {
    async fn current(&self) -> Result<Consent, IdentityError> {
        let row = sqlx::query_as!(
            ConsentRow,
            "SELECT name, text, published_at FROM barras.consent_versions \
             WHERE kind = $1 ORDER BY published_at DESC LIMIT 1",
            DATA_PROCESSING,
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(database)?;
        Consent::try_from(row.ok_or(StoreError::NoConsent)?)
    }
}

/// A row of `barras.consent_versions`, as the catalog reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ConsentRow {
    name: String,
    text: String,
    published_at: OffsetDateTime,
}

impl From<Consent> for ConsentRow {
    fn from(consent: Consent) -> Self {
        Self {
            name: consent.version.as_str().to_owned(),
            text: consent.text,
            published_at: consent.published_at,
        }
    }
}

impl TryFrom<ConsentRow> for Consent {
    type Error = IdentityError;

    fn try_from(row: ConsentRow) -> Result<Self, Self::Error> {
        let version = ConsentVersion::parse(&row.name).map_err(|_| StoreError::Unreadable {
            table: "consent_versions",
        })?;
        Ok(Self {
            version,
            text: row.text,
            published_at: row.published_at,
        })
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;

    use super::*;

    #[test]
    fn a_consent_round_trips_through_its_row() {
        let consent = Consent {
            version: ConsentVersion::parse("draft-1").unwrap(),
            text: "the text".to_owned(),
            published_at: OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap(),
        };
        let row = ConsentRow::from(consent.clone());
        assert_eq!(row.name, "draft-1");
        assert_eq!(Consent::try_from(row).unwrap(), consent);
    }

    #[test]
    fn a_row_whose_name_is_no_version_is_unreadable() {
        let row = ConsentRow {
            name: "Draft 1".to_owned(),
            text: "the text".to_owned(),
            published_at: OffsetDateTime::UNIX_EPOCH,
        };
        let error = Consent::try_from(row).unwrap_err();
        assert_eq!(error.code(), "IDENTITY_UNAVAILABLE");
        let cause = std::error::Error::source(&error).map(ToString::to_string);
        assert_eq!(
            cause.as_deref(),
            Some("a row of barras.consent_versions cannot be read")
        );
    }
}
