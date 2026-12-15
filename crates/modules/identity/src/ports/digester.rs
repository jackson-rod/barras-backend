//! `Digester`, which turns what must not be stored in clear into digests.

use crate::domain::code::Code;
use crate::domain::digests::{AddressDigest, CodeDigest, NonceDigest, TokenHash};
use crate::domain::email_address::EmailAddress;
use crate::domain::nonce::Nonce;
use crate::domain::refresh_token::RefreshToken;

/// The digests of BAR-14 spec §3.2 and §3.5. None can fail, so each answers a plain value, as
/// the kernel's `Clock` does (BAR-15 plan, R25).
pub trait Digester: Send + Sync {
    /// The HMAC of the canonical address under the server's key.
    fn address(&self, address: &EmailAddress) -> AddressDigest;

    /// The HMAC of a code, bound to the address it was sent to.
    fn code(&self, address: &AddressDigest, code: &Code) -> CodeDigest;

    /// The SHA-256 of a refresh token.
    fn token(&self, token: &RefreshToken) -> TokenHash;

    /// The SHA-256 of a nonce's text (BAR-16 plan R1).
    fn nonce(&self, nonce: &Nonce) -> NonceDigest;
}
