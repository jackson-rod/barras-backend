//! `Person`, where a person's time zone and display currency come from (BAR-50 spec §3.8; BAR-51 plan
//! R7). Settings keeps both, so the composition root bridges the two.

use async_trait::async_trait;
use barras_kernel::{Currency, TimeZone, UserId};

use crate::domain::errors::GoalsError;

/// What goals needs of a person's settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonSettings {
    /// The zone whose calendar says what day it is for the person, `TimeZone::DEFAULT` until they
    /// have one.
    pub zone: TimeZone,
    /// The currency the summary is in, the default one until they choose.
    pub display_currency: Currency,
}

/// The settings of a person. Every failure is `Unavailable`.
#[async_trait]
pub trait Person: Send + Sync {
    /// Both, in one read.
    async fn of(&self, user: UserId) -> Result<PersonSettings, GoalsError>;
}
