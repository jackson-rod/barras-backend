//! The crypto adapter: the access tokens of BAR-14 spec §3.4, the random values and the digests
//! of §3.2 and §3.5, on the keys of `API_ACCESS_TOKEN_KEYS` and `API_HMAC_KEY`; and Apple's and
//! Google's ID tokens, on the keys each publishes (BAR-16 plan S2); and passkeys, on webauthn-rs
//! (ADR-0041).
//!
//! - [`AccessTokens`] signs access tokens for the identity module and verifies them for the
//!   kernel's `AccessTokenVerifier`.
//! - [`IdTokens`] verifies the providers' ID tokens for the identity module's `IdTokenVerifier`,
//!   with the key sets loaded into it, and tells [`KeyMissing`] of a key it lacks.
//! - [`RingSecrets`] draws email codes and refresh tokens from the system's random source, and
//!   computes the HMACs of addresses and codes and the SHA-256 of refresh tokens.
//! - [`RetentionDigests`] digests an address under the key of `API_RETENTION_KEY` for the identity
//!   module's `RetentionDigester`: what a deleted account's proof of consent is kept under.
//! - [`DraftFingerprints`] tells a receipt read before from a new one under the key of
//!   `API_DRAFT_KEY`, for the capital module's `Fingerprints`.
//! - [`Passkeys`] writes a passkey ceremony's options and state and verifies the platform's answer
//!   for the identity module's `PasskeyVerifier`, for the [`RelyingParty`] it is built with.
//!
//! jsonwebtoken, ring and webauthn-rs are banned outside this crate, besides ring's use as the
//! crypto provider of rustls and rcgen (`deny.toml`).

mod access_tokens;
mod customer_ids;
mod drafts;
mod id_tokens;
mod keys;
mod notice_signatures;
mod passkeys;
mod retention;
mod secrets;

pub use access_tokens::AccessTokens;
pub use customer_ids::RandomCustomerIds;
pub use drafts::DraftFingerprints;
pub use id_tokens::{IdTokens, KeyMissing, NoUsableKey, PublishedKey};
pub use keys::{AccessTokenKeys, HmacKey, KeysProblem};
pub use notice_signatures::{NoSecret, WebhookSignatures};
pub use passkeys::{Passkeys, RelyingParty, RelyingPartyError};
pub use retention::RetentionDigests;
pub use secrets::RingSecrets;

#[cfg(any(test, feature = "testing"))]
pub mod testing;

#[cfg(test)]
mod tests;

// Taken for its features, not code; named so that cargo never reports it as an unused dependency.
use workspace_hack as _;
