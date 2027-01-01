//! The module's use cases: one struct each, with one `execute`. Each holds its ports as public
//! fields, so that the composition root builds it with a struct literal.

mod complete_onboarding;
mod forget_push_token;
mod get_onboarding;
mod get_settings;
mod keep_push_token;
mod list_options;
mod mark_tour_seen;
mod prune_device_tokens;
mod read_push_receipts;
mod save_name;
mod save_step;
mod send_notification;
mod set_display_currency;
mod set_home_period;
mod set_language;
mod set_notification;
mod set_time_zone;

pub use complete_onboarding::CompleteOnboarding;
pub use forget_push_token::{ForgetPushToken, ForgetPushTokenInput};
pub use get_onboarding::GetOnboarding;
pub use get_settings::GetSettings;
pub use keep_push_token::{KeepPushToken, KeepPushTokenInput};
pub use list_options::{ListOptions, Options};
pub use mark_tour_seen::{MarkTourSeen, MarkTourSeenInput};
pub use prune_device_tokens::{PruneDeviceTokens, PruneDeviceTokensOutput};
pub use read_push_receipts::{ReadPushReceipts, ReadPushReceiptsOutput};
pub use save_name::{SaveName, SaveNameInput};
pub use save_step::{SaveStep, SaveStepInput};
pub use send_notification::{SendNotification, SendNotificationInput};
pub use set_display_currency::{SetDisplayCurrency, SetDisplayCurrencyInput};
pub use set_home_period::{SetHomePeriod, SetHomePeriodInput};
pub use set_language::{SetLanguage, SetLanguageInput};
pub use set_notification::{SetNotification, SetNotificationInput};
pub use set_time_zone::{SetTimeZone, SetTimeZoneInput};

#[cfg(test)]
pub(crate) mod tests {
    use std::fmt::Debug;

    use barras_kernel::{AppError, Clock, UserId};

    use crate::domain::errors::SettingsError;
    use crate::ports::OnboardingStore;
    use crate::testing::Fakes;

    /// A person whose name is saved, so that every step is open to them.
    pub(crate) async fn named(fakes: &Fakes) -> UserId {
        let user = UserId::generate();
        fakes
            .store
            .mark_named(user, fakes.clock.now())
            .await
            .unwrap();
        user
    }

    /// Asserts that a use case failed as it does while a store or the account is down.
    pub(crate) fn assert_unavailable<T: Debug>(result: Result<T, SettingsError>) {
        assert_eq!(result.unwrap_err().code(), SettingsError::UNAVAILABLE);
    }
}
