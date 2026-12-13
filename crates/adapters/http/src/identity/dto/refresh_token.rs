//! The body of `POST /auth/refresh` and `POST /auth/sign-out`.

use barras_identity::domain::refresh_token::RefreshToken;
use garde::Validate;
use serde::Deserialize;
use utoipa::ToSchema;

use super::{field, parses};
use crate::error::ApiError;

/// A session's refresh token.
// No `Debug`: it holds a refresh token.
#[derive(Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RefreshTokenBody {
    #[garde(custom(parses(RefreshToken::parse)))]
    #[schema(pattern = "^[A-Za-z0-9_-]{43}$")]
    refresh_token: String,
}

impl RefreshTokenBody {
    pub(crate) fn into_token(self) -> Result<RefreshToken, ApiError> {
        field("refreshToken", &self.refresh_token, RefreshToken::parse)
    }
}
