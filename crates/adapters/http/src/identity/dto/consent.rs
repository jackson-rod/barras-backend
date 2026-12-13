//! The `data` of `GET /consent`.

use barras_identity::domain::consent;
use serde::Serialize;
use utoipa::ToSchema;

use crate::timestamp::Timestamp;

/// A version of the consent to the processing of personal data.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Consent {
    /// The version's name, which a body sends back as `consentVersion`.
    #[schema(pattern = "^[a-z0-9.-]{1,32}$")]
    version: String,
    /// The text the person reads before accepting it.
    text: String,
    #[schema(value_type = String, format = DateTime)]
    published_at: Timestamp,
}

impl From<consent::Consent> for Consent {
    fn from(consent: consent::Consent) -> Self {
        Self {
            version: consent.version.as_str().to_owned(),
            text: consent.text,
            published_at: consent.published_at.into(),
        }
    }
}
