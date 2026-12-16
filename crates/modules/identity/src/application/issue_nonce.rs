//! `IssueNonce`: hands out a nonce for a sign-in with Apple or Google (BAR-16 plan R1, R2).

use std::net::IpAddr;
use std::sync::Arc;

use barras_kernel::Clock;

use crate::domain::errors::IdentityError;
use crate::domain::nonce::{IssuedNonce, Nonce};
use crate::ports::{Digester, NonceStore, SecretSource, SignInLimits};

/// Draws a nonce and keeps its digest for `Nonce::LIFETIME`, so that the token the provider
/// signs over it can be spent once, and only within that time.
pub struct IssueNonce {
    pub limits: Arc<dyn SignInLimits>,
    pub secrets: Arc<dyn SecretSource>,
    pub digester: Arc<dyn Digester>,
    pub nonces: Arc<dyn NonceStore>,
    pub clock: Arc<dyn Clock>,
}

impl IssueNonce {
    pub async fn execute(&self, peer: IpAddr) -> Result<IssuedNonce, IdentityError> {
        self.limits.sign_in(peer).await?;
        let nonce = self.secrets.nonce()?;
        // Read before the store, so that the answer never promises the nonce longer than it is
        // kept.
        let expires_at = self.clock.now() + Nonce::LIFETIME;
        self.nonces
            .store(&self.digester.nonce(&nonce), Nonce::LIFETIME)
            .await?;
        Ok(IssuedNonce { nonce, expires_at })
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration as Wait;

    use barras_kernel::AppError;

    use super::*;
    use crate::testing::{Fakes, Limit, PEER};

    #[tokio::test]
    async fn keeps_the_digest_of_a_new_nonce_until_it_expires() {
        let fakes = Fakes::default();

        let issued = fakes.issue_nonce().execute(PEER).await.unwrap();
        let digest = fakes.digester.nonce(&issued.nonce);

        assert_eq!(
            issued.expires_at,
            fakes.clock.now() + time::Duration::minutes(10)
        );
        assert!(fakes.nonces.holds(&digest));
        fakes.clock.advance(Nonce::LIFETIME);
        assert!(!fakes.nonces.holds(&digest));
    }

    #[tokio::test]
    async fn every_nonce_differs() {
        let fakes = Fakes::default();

        let first = fakes.issue_nonce().execute(PEER).await.unwrap();
        let second = fakes.issue_nonce().execute(PEER).await.unwrap();

        assert_ne!(first.nonce, second.nonce);
        assert_eq!(fakes.nonces.held(), 2);
    }

    #[tokio::test]
    async fn a_limit_on_the_client_refuses_before_a_nonce_is_kept() {
        let fakes = Fakes::default();
        fakes
            .limits
            .refuse(Limit::SignInsFrom(PEER), Wait::from_secs(30));

        let error = fakes.issue_nonce().execute(PEER).await.unwrap_err();

        assert_eq!(error.code(), "RATE_LIMITED");
        assert_eq!(error.retry_after(), Some(Wait::from_secs(30)));
        assert_eq!(fakes.nonces.held(), 0);
    }

    #[tokio::test]
    async fn the_limits_or_the_nonces_down_are_sign_in_unavailable() {
        let limits_down = Fakes::default();
        limits_down.limits.outage.set(true);
        let nonces_down = Fakes::default();
        nonces_down.nonces.outage.set(true);

        for fakes in [limits_down, nonces_down] {
            let error = fakes.issue_nonce().execute(PEER).await.unwrap_err();

            assert_eq!(error.code(), "SIGN_IN_UNAVAILABLE");
            assert_eq!(fakes.nonces.held(), 0);
        }
    }
}
