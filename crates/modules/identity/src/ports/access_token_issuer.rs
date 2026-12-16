//! `AccessTokenIssuer`, which signs access tokens.

use barras_kernel::{Entitlements, Role, UserId};
use time::OffsetDateTime;

use crate::domain::errors::IdentityError;
use crate::domain::session::SessionId;
use crate::domain::sign_in::IssuedToken;

/// Signs the access tokens of BAR-14 spec §3.4, each living `ACCESS_TOKEN_LIFETIME` from `now`.
pub trait AccessTokenIssuer: Send + Sync {
    /// A token for the user of `session`, carrying their role, their plan and `signed_in_at`,
    /// when the session started: a refresh passes the session's start, never its own time.
    fn issue(
        &self,
        user: UserId,
        session: SessionId,
        role: Role,
        entitlements: Entitlements,
        signed_in_at: OffsetDateTime,
        now: OffsetDateTime,
    ) -> Result<IssuedToken, IdentityError>;
}
