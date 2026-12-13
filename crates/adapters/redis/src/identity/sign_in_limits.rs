//! The limits on asking for an email code and on guessing one: scopes of the rate limiter, each
//! counted in its own windows on Valkey's clock (BAR-14 spec §3.9).

use std::net::IpAddr;
use std::num::NonZeroU32;

use async_trait::async_trait;
use barras_identity::domain::digests::AddressDigest;
use barras_identity::domain::errors::IdentityError;
use barras_identity::ports::SignInLimits;

use super::code_challenges::unavailable;
use crate::{InvalidScope, Limit, RateDecision, RateKey, RateLimiter, Valkey};

/// The codes one client's address asks for: 60 an hour.
const CODE_PEER: (&str, Limit) = ("code_peer", limit(60, HOUR));

/// The codes asked for one email address: 5 an hour.
const CODE_EMAIL_HOUR: (&str, Limit) = ("code_email_hour", limit(5, HOUR));

/// The codes asked for one email address: 10 a day.
const CODE_EMAIL_DAY: (&str, Limit) = ("code_email_day", limit(10, DAY));

/// The guesses one client's address makes: 120 an hour.
const VERIFY_PEER: (&str, Limit) = ("verify_peer", limit(120, HOUR));

const HOUR: u32 = 60 * 60;
const DAY: u32 = 24 * HOUR;

const fn limit(requests: u32, seconds: u32) -> Limit {
    Limit {
        requests: match NonZeroU32::new(requests) {
            Some(requests) => requests,
            None => NonZeroU32::MIN,
        },
        seconds: match NonZeroU32::new(seconds) {
            Some(seconds) => seconds,
            None => NonZeroU32::MIN,
        },
    }
}

/// The sign-in limits in Valkey. Cloning shares the connection.
#[derive(Clone)]
pub struct ValkeySignInLimits {
    code_peer: RateLimiter,
    code_email_hour: RateLimiter,
    code_email_day: RateLimiter,
    verify_peer: RateLimiter,
}

impl ValkeySignInLimits {
    /// The four limits of the email codes, on `valkey`'s connection. Nothing connects until a
    /// limit is checked.
    pub fn new(valkey: &Valkey) -> Result<Self, InvalidScope> {
        let on = |(scope, limit): (&'static str, Limit)| valkey.rate_limiter(scope, limit);
        Ok(Self {
            code_peer: on(CODE_PEER)?,
            code_email_hour: on(CODE_EMAIL_HOUR)?,
            code_email_day: on(CODE_EMAIL_DAY)?,
            verify_peer: on(VERIFY_PEER)?,
        })
    }
}

#[async_trait]
impl SignInLimits for ValkeySignInLimits {
    /// Checks the client's address, then the email address's hour, then its day, and stops at
    /// the first refusal: the limiter counts every call it gets, so a refused request spends
    /// none of the later scopes, and a client over its own limit never spends the counts of the
    /// email address it names.
    async fn code_request(
        &self,
        peer: IpAddr,
        address: &AddressDigest,
    ) -> Result<(), IdentityError> {
        let digest = RateKey::digest(address.as_bytes());
        allowed(&self.code_peer, &RateKey::peer(peer)).await?;
        allowed(&self.code_email_hour, &digest).await?;
        allowed(&self.code_email_day, &digest).await
    }

    async fn verify(&self, peer: IpAddr) -> Result<(), IdentityError> {
        allowed(&self.verify_peer, &RateKey::peer(peer)).await
    }
}

/// Counts a request against `limiter`'s window of `key`, and answers whether it was allowed.
async fn allowed(limiter: &RateLimiter, key: &RateKey) -> Result<(), IdentityError> {
    match limiter.check(key).await.map_err(unavailable)? {
        RateDecision::Allowed => Ok(()),
        RateDecision::Limited { retry_after } => Err(IdentityError::RateLimited { retry_after }),
    }
}

#[cfg(test)]
mod tests {
    use crate::ValkeyUrl;

    use super::*;

    #[test]
    fn the_limits_are_those_of_the_spec() {
        let table = [CODE_EMAIL_HOUR, CODE_EMAIL_DAY, CODE_PEER, VERIFY_PEER]
            .map(|(scope, limit)| (scope, limit.requests.get(), limit.seconds.get()));

        assert_eq!(
            table,
            [
                ("code_email_hour", 5, 3600),
                ("code_email_day", 10, 86_400),
                ("code_peer", 60, 3600),
                ("verify_peer", 120, 3600),
            ]
        );
    }

    #[tokio::test]
    async fn every_scope_is_one_the_limiter_takes() {
        let valkey = Valkey::new(&ValkeyUrl::parse("redis://127.0.0.1:1").unwrap()).unwrap();

        assert!(ValkeySignInLimits::new(&valkey).is_ok());
    }
}
