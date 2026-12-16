//! `IdTokenVerifier`, which checks an ID token from Apple or Google.

use time::OffsetDateTime;

use crate::domain::digests::NonceDigest;
use crate::domain::errors::IdentityError;
use crate::domain::id_token::IdToken;
use crate::domain::provider::Provider;
use crate::domain::provider_identity::ProviderIdentity;

/// Verifies a token against its provider's keys, held in memory, so it never waits on the
/// network (ADR-0038). Synchronous, as the access tokens' verifier is.
pub trait IdTokenVerifier: Send + Sync {
    /// The identity a token vouches for, once its signature, issuer, audience, expiry at `now`
    /// and `nonce` claim, the hex of `nonce`, all hold: `IdentityError::IdTokenInvalid` when any
    /// fails, and `IdentityError::SignInUnavailable` while the provider's keys have not loaded.
    fn verify(
        &self,
        provider: Provider,
        token: &IdToken,
        nonce: &NonceDigest,
        now: OffsetDateTime,
    ) -> Result<ProviderIdentity, IdentityError>;
}
