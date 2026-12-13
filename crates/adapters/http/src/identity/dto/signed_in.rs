//! The `data` of a sign-in and of a refresh.

use barras_identity::domain::sign_in;
use serde::Serialize;
use utoipa::ToSchema;

use super::Me;
use crate::timestamp::Timestamp;

/// A session's tokens, and the user they belong to.
// No `Debug`: it holds both tokens.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SignedIn {
    /// Sent as `Authorization: Bearer <access token>` until it expires.
    access_token: String,
    #[schema(value_type = String, format = DateTime)]
    access_token_expires_at: Timestamp,
    /// Exchanged once, at `POST /auth/refresh`, for the session's next tokens.
    #[schema(pattern = "^[A-Za-z0-9_-]{43}$")]
    refresh_token: String,
    /// Whether this sign-in created the account.
    new_user: bool,
    user: Me,
}

impl From<sign_in::SignedIn> for SignedIn {
    fn from(signed_in: sign_in::SignedIn) -> Self {
        Self {
            access_token: signed_in.access_token.token,
            access_token_expires_at: signed_in.access_token.expires_at.into(),
            refresh_token: signed_in.refresh_token.as_str().to_owned(),
            new_user: signed_in.new_user,
            user: signed_in.user.into(),
        }
    }
}
