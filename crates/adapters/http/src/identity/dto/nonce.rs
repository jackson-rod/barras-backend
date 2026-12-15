//! The `data` of `POST /auth/nonce`.

use barras_identity::domain::nonce;
use serde::Serialize;
use utoipa::ToSchema;

use crate::timestamp::Timestamp;

/// A nonce for one sign-in with Apple or Google, and when it stops being accepted. The app hands
/// the provider the lower-case hex SHA-256 of `nonce`, and sends `nonce` itself with the token.
// No `Debug`: it holds a live nonce.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct IssuedNonce {
    #[schema(pattern = "^[A-Za-z0-9_-]{43}$")]
    nonce: String,
    #[schema(value_type = String, format = DateTime)]
    expires_at: Timestamp,
}

impl From<nonce::IssuedNonce> for IssuedNonce {
    fn from(issued: nonce::IssuedNonce) -> Self {
        Self {
            nonce: issued.nonce.as_str().to_owned(),
            expires_at: issued.expires_at.into(),
        }
    }
}
