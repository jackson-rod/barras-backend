//! `SignInLimits`, the limits on the rate of the sign-in routes.

use std::net::IpAddr;

use async_trait::async_trait;

use crate::domain::digests::AddressDigest;
use crate::domain::errors::IdentityError;

/// The limits of BAR-14 spec §3.9. Each counts the request, and refuses it past its limit with
/// `IdentityError::RateLimited`.
#[async_trait]
pub trait SignInLimits: Send + Sync {
    /// A request for an email code, by the client's address and by the email address's digest.
    async fn code_request(
        &self,
        peer: IpAddr,
        address: &AddressDigest,
    ) -> Result<(), IdentityError>;

    /// A verify of an email code, by the client's address.
    async fn verify(&self, peer: IpAddr) -> Result<(), IdentityError>;

    /// A request for a nonce, or a sign-in with Apple or Google, by the client's address.
    async fn sign_in(&self, peer: IpAddr) -> Result<(), IdentityError>;
}
