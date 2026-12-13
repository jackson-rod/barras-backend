//! `SecretSource`, where codes and refresh tokens are drawn.

use crate::domain::code::Code;
use crate::domain::errors::IdentityError;
use crate::domain::refresh_token::RefreshToken;

/// The operating system's random source (BAR-14 spec §3.2, §3.5).
pub trait SecretSource: Send + Sync {
    /// A new email code.
    fn code(&self) -> Result<Code, IdentityError>;

    /// A new refresh token.
    fn refresh_token(&self) -> Result<RefreshToken, IdentityError>;
}
