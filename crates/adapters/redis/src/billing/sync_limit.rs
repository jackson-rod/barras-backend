//! The limit on how many times a person has their subscription read, a scope of the rate limiter: a
//! person buys once in a while, and each reading asks RevenueCat, whose limit everybody shares.

use async_trait::async_trait;
use barras_billing::domain::errors::BillingError;
use barras_billing::ports::SyncLimit;
use barras_kernel::UserId;

use crate::{InvalidScope, Limit, RateDecision, RateKey, RateLimiter, Valkey, ValkeyError};

const SCOPE: &str = "sync_user";

/// The readings one person asks for: 20 an hour.
const LIMIT: Limit = Limit::of(20, 60 * 60);

/// The limit on readings in Valkey. Cloning shares the connection.
#[derive(Clone)]
pub struct ValkeySyncLimit {
    readings: RateLimiter,
}

impl ValkeySyncLimit {
    /// The limit on `valkey`'s connection. Nothing connects until it is checked.
    pub fn new(valkey: &Valkey) -> Result<Self, InvalidScope> {
        Ok(Self {
            readings: valkey.rate_limiter(SCOPE, LIMIT)?,
        })
    }
}

#[async_trait]
impl SyncLimit for ValkeySyncLimit {
    async fn sync(&self, user: UserId) -> Result<(), BillingError> {
        let decision = self.readings.check(&RateKey::user(user)).await;
        match decision.map_err(unavailable)? {
            RateDecision::Allowed => Ok(()),
            RateDecision::Limited { retry_after } => Err(BillingError::RateLimited { retry_after }),
        }
    }
}

/// Nothing is read while Valkey does not answer as it should, as no receipt is: a notice, which has
/// no limit, or the hourly job brings the plan.
fn unavailable(error: ValkeyError) -> BillingError {
    BillingError::Unavailable(Box::new(error))
}

#[cfg(test)]
mod tests {
    use crate::ValkeyUrl;

    use super::*;

    #[tokio::test]
    async fn twenty_an_hour_in_a_scope_the_limiter_takes() {
        assert_eq!((LIMIT.requests.get(), LIMIT.seconds.get()), (20, 3_600));
        let valkey = Valkey::new(&ValkeyUrl::parse("redis://127.0.0.1:1").unwrap()).unwrap();
        assert!(ValkeySyncLimit::new(&valkey).is_ok());
    }
}
