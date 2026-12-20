//! The `data` of `GET /api/v1/me/passkeys`: the passkeys the signed-in person holds.

use barras_identity::domain::passkey::HeldPasskey;
use serde::Serialize;
use utoipa::ToSchema;

use crate::timestamp::Timestamp;

/// One of the signed-in person's passkeys.
// No `Debug`: it holds the name a device gave itself, which can be its owner's.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Passkey {
    /// The id by which the passkey is removed.
    #[schema(format = "uuid")]
    id: String,
    /// The name of the device that registered it; `null` when it gave none.
    #[schema(min_length = 1, max_length = 64)]
    device_name: Option<String>,
    /// When it was registered.
    #[schema(value_type = String, format = DateTime)]
    created_at: Timestamp,
    /// When it last signed the person in; `null` until its first use.
    #[schema(value_type = Option<String>, format = DateTime)]
    last_used_at: Option<Timestamp>,
}

/// The passkeys the signed-in person holds, the oldest first, at most 5.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Passkeys {
    passkeys: Vec<Passkey>,
}

impl From<HeldPasskey> for Passkey {
    fn from(passkey: HeldPasskey) -> Self {
        Self {
            id: passkey.id.to_string(),
            device_name: passkey.device_name.map(|name| name.as_str().to_owned()),
            created_at: passkey.created_at.into(),
            last_used_at: passkey.last_used_at.map(Timestamp::from),
        }
    }
}

impl From<Vec<HeldPasskey>> for Passkeys {
    fn from(passkeys: Vec<HeldPasskey>) -> Self {
        Self {
            passkeys: passkeys.into_iter().map(Passkey::from).collect(),
        }
    }
}
