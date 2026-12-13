//! The crypto adapter: the access tokens of BAR-14 spec §3.4, the random values and the digests
//! of §3.2 and §3.5, on the keys of `API_ACCESS_TOKEN_KEYS` and `API_HMAC_KEY`.
//!
//! - [`AccessTokens`] signs access tokens for the identity module and verifies them for the
//!   kernel's `AccessTokenVerifier`.
//! - [`RingSecrets`] draws email codes and refresh tokens from the system's random source, and
//!   computes the HMACs of addresses and codes and the SHA-256 of refresh tokens.
//!
//! jsonwebtoken and ring are banned outside this crate, besides ring's use as the crypto provider
//! of rustls and rcgen (`deny.toml`).

mod access_tokens;
mod keys;
mod secrets;

pub use access_tokens::AccessTokens;
pub use keys::{AccessTokenKeys, HmacKey, KeysProblem};
pub use secrets::RingSecrets;

#[cfg(any(test, feature = "testing"))]
pub mod testing;

#[cfg(test)]
mod tests;

// Taken for its features, not code; named so that cargo never reports it as an unused dependency.
use workspace_hack as _;
