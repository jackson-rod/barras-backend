//! The limits on how many times a subscription is read because somebody asks, two scopes of the rate
//! limiter: a person buys once in a while, and each reading asks RevenueCat, whose 480 requests a
//! minute the notices and the jobs need too.

use async_trait::async_trait;
use barras_billing::domain::errors::BillingError;
use barras_billing::ports::SyncLimit;
use barras_kernel::UserId;

use crate::{InvalidScope, Limit, RateDecision, RateKey, RateLimiter, Valkey, ValkeyError};

/// The readings one person asks for: 20 an hour.
const PERSON: (&str, Limit) = ("sync_user", Limit::of(20, 60 * 60));

/// The readings everybody asks for together: 240 a minute, half of what RevenueCat allows, so that
/// no crowd of `sync` leaves a notice without its share.
const EVERYBODY: (&str, Limit) = ("sync_all", Limit::of(240, 60));

/// The limits on readings in Valkey. Cloning shares the connection.
#[derive(Clone)]
pub struct ValkeySyncLimit {
    of_a_person: RateLimiter,
    of_everybody: RateLimiter,
}

impl ValkeySyncLimit {
    /// The limits on `valkey`'s connection. Nothing connects until one is checked.
    pub fn new(valkey: &Valkey) -> Result<Self, InvalidScope> {
        Ok(Self {
            of_a_person: valkey.rate_limiter(PERSON.0, PERSON.1)?,
            of_everybody: valkey.rate_limiter(EVERYBODY.0, EVERYBODY.1)?,
        })
    }
}

#[async_trait]
impl SyncLimit for ValkeySyncLimit {
    /// The person's own first, so that one past it takes nothing of everybody's.
    async fn sync(&self, user: UserId) -> Result<(), BillingError> {
        count(&self.of_a_person, &RateKey::user(user)).await?;
        count(&self.of_everybody, &RateKey::everybody()).await
    }
}

async fn count(limiter: &RateLimiter, key: &RateKey) -> Result<(), BillingError> {
    match limiter.check(key).await.map_err(unavailable)? {
        RateDecision::Allowed => Ok(()),
        RateDecision::Limited { retry_after } => Err(BillingError::RateLimited { retry_after }),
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
    async fn twenty_an_hour_each_and_240_a_minute_together_in_scopes_the_limiter_takes() {
        for ((_, limit), numbers) in [(PERSON, (20, 3_600)), (EVERYBODY, (240, 60))] {
            assert_eq!((limit.requests.get(), limit.seconds.get()), numbers);
        }
        let valkey = Valkey::new(&ValkeyUrl::parse("redis://127.0.0.1:1").unwrap()).unwrap();
        assert!(ValkeySyncLimit::new(&valkey).is_ok());
    }
}
