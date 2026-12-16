//! The `data` of `POST /auth/passkeys/registration`.

use barras_identity::domain::passkey::RegisteredPasskey;
use serde::Serialize;
use utoipa::ToSchema;

use crate::timestamp::Timestamp;

/// The passkey registered: its id, and when.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PasskeyRegistered {
    #[schema(format = "uuid")]
    id: String,
    #[schema(value_type = String, format = DateTime)]
    created_at: Timestamp,
}

impl From<RegisteredPasskey> for PasskeyRegistered {
    fn from(registered: RegisteredPasskey) -> Self {
        Self {
            id: registered.id.to_string(),
            created_at: registered.created_at.into(),
        }
    }
}
