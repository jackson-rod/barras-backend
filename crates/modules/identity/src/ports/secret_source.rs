//! `SecretSource`, where codes, refresh tokens, nonces and ceremony ids are drawn.

use crate::domain::ceremony::CeremonyId;
use crate::domain::code::Code;
use crate::domain::errors::IdentityError;
use crate::domain::nonce::Nonce;
use crate::domain::refresh_token::RefreshToken;

/// The operating system's random source (BAR-14 spec §3.2, §3.5; BAR-16 plan R1).
pub trait SecretSource: Send + Sync {
    /// A new email code.
    fn code(&self) -> Result<Code, IdentityError>;

    /// A new refresh token.
    fn refresh_token(&self) -> Result<RefreshToken, IdentityError>;

    /// A new nonce, for a sign-in with Apple or Google.
    fn nonce(&self) -> Result<Nonce, IdentityError>;
    /// A new ceremony id, for a passkey's options (BAR-95 plan R1).
    fn ceremony(&self) -> Result<CeremonyId, IdentityError>;
}
