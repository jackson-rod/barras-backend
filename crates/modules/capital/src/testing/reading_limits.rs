//! The fake of `ReadingLimits`.

use std::sync::Mutex;
use std::time::Duration;

use async_trait::async_trait;
use barras_kernel::UserId;

use super::{Outage, lock};
use crate::domain::errors::CapitalError;
use crate::ports::ReadingLimits;

/// The limit, which refuses only whom it is told to.
#[derive(Debug, Default)]
pub struct FakeReadingLimits {
    refused: Mutex<Vec<(UserId, Duration)>>,
    pub outage: Outage,
}

impl FakeReadingLimits {
    pub fn refuse(&self, user: UserId, retry_after: Duration) {
        lock(&self.refused).push((user, retry_after));
    }
}

#[async_trait]
impl ReadingLimits for FakeReadingLimits {
    async fn receipt(&self, user: UserId) -> Result<(), CapitalError> {
        self.outage.check()?;
        match lock(&self.refused).iter().find(|(one, _)| *one == user) {
            Some(&(_, retry_after)) => Err(CapitalError::RateLimited { retry_after }),
            None => Ok(()),
        }
    }
}
