//! The `data` of `GET /api/v1/me/consents`: the consents the signed-in person gave.

use barras_identity::domain::consent;
use serde::Serialize;
use utoipa::ToSchema;

use crate::timestamp::Timestamp;

/// A version of the consent that the signed-in person accepted.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AcceptedConsent {
    /// The version's name.
    #[schema(pattern = "^[a-z0-9.-]{1,32}$")]
    version: String,
    /// The text of this version, the one the person read before accepting it.
    text: String,
    /// When the person accepted it.
    #[schema(value_type = String, format = DateTime)]
    accepted_at: Timestamp,
    /// Whether it is the version a person must accept today.
    current: bool,
}

/// The consents the signed-in person gave, the last accepted first.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AcceptedConsents {
    consents: Vec<AcceptedConsent>,
}

impl From<consent::AcceptedConsent> for AcceptedConsent {
    fn from(accepted: consent::AcceptedConsent) -> Self {
        Self {
            version: accepted.version.as_str().to_owned(),
            text: accepted.text,
            accepted_at: accepted.accepted_at.into(),
            current: accepted.current,
        }
    }
}

impl From<Vec<consent::AcceptedConsent>> for AcceptedConsents {
    fn from(consents: Vec<consent::AcceptedConsent>) -> Self {
        Self {
            consents: consents.into_iter().map(AcceptedConsent::from).collect(),
        }
    }
}
