//! The limit on how many receipts a person has read, a scope of the rate limiter (BAR-49 plan R5).

use async_trait::async_trait;
use barras_capital::domain::errors::CapitalError;
use barras_capital::ports::ReadingLimits;
use barras_kernel::UserId;

use crate::{InvalidScope, Limit, RateDecision, RateKey, RateLimiter, Valkey, ValkeyError};

const SCOPE: &str = "receipt_user";

/// The receipts one person sends to be read: 60 an hour.
const LIMIT: Limit = Limit::of(60, 60 * 60);

/// The limit on reading in Valkey. Cloning shares the connection.
#[derive(Clone)]
pub struct ValkeyReadingLimits {
    receipts: RateLimiter,
}

impl ValkeyReadingLimits {
    /// The limit on `valkey`'s connection. Nothing connects until it is checked.
    pub fn new(valkey: &Valkey) -> Result<Self, InvalidScope> {
        Ok(Self {
            receipts: valkey.rate_limiter(SCOPE, LIMIT)?,
        })
    }
}

#[async_trait]
impl ReadingLimits for ValkeyReadingLimits {
    async fn receipt(&self, user: UserId) -> Result<(), CapitalError> {
        let decision = self.receipts.check(&RateKey::user(user)).await;
        match decision.map_err(unavailable)? {
            RateDecision::Allowed => Ok(()),
            RateDecision::Limited { retry_after } => Err(CapitalError::RateLimited { retry_after }),
        }
    }
}

/// No receipt is read while Valkey does not answer as it should, as no one signs in then.
fn unavailable(error: ValkeyError) -> CapitalError {
    CapitalError::Unavailable(Box::new(error))
}

#[cfg(test)]
mod tests {
    use crate::ValkeyUrl;

    use super::*;

    #[tokio::test]
    async fn sixty_an_hour_in_a_scope_the_limiter_takes() {
        assert_eq!((LIMIT.requests.get(), LIMIT.seconds.get()), (60, 3_600));
        let valkey = Valkey::new(&ValkeyUrl::parse("redis://127.0.0.1:1").unwrap()).unwrap();
        assert!(ValkeyReadingLimits::new(&valkey).is_ok());
    }
}
