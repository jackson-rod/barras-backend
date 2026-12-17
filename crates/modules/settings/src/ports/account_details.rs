//! `AccountDetails`, where the name and the phone number of onboarding's first step are kept
//! (BAR-19 plan S7, S8).

use async_trait::async_trait;
use barras_kernel::{PersonName, PhoneNumber, UserId};

use crate::domain::errors::SettingsError;

/// The person's account, which identity owns: the composition root bridges it to identity's
/// `SetAccountDetails`, and any failure of it is `Unavailable`.
#[async_trait]
pub trait AccountDetails: Send + Sync {
    /// Keeps the person's name and phone number, the latter cleared with `None`.
    async fn set(
        &self,
        user: UserId,
        name: PersonName,
        phone: Option<PhoneNumber>,
    ) -> Result<(), SettingsError>;
}
