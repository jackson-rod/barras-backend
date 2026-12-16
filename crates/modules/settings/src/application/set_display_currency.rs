//! `SetDisplayCurrency`: the currency the app shows money in (BAR-96 spec §3.7).

use std::sync::Arc;

use barras_kernel::{Clock, Currency, UserId};

use crate::domain::errors::SettingsError;
use crate::domain::settings::Settings;
use crate::ports::SettingsStore;

/// The currency, one of `CURRENCIES`, or `None` to go back to the default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SetDisplayCurrencyInput {
    pub user: UserId,
    pub currency: Option<Currency>,
}

/// Sets or clears the display currency, the same one onboarding's step 2 answers, and answers
/// the settings.
pub struct SetDisplayCurrency {
    pub settings: Arc<dyn SettingsStore>,
    pub clock: Arc<dyn Clock>,
}

impl SetDisplayCurrency {
    pub async fn execute(&self, input: SetDisplayCurrencyInput) -> Result<Settings, SettingsError> {
        self.settings
            .set_display_currency(input.user, input.currency, self.clock.now())
            .await
    }
}

#[cfg(test)]
mod tests {
    use time::Duration;

    use super::*;

    use crate::application::tests::assert_unavailable;
    use crate::testing::{Fakes, Times};

    async fn set(fakes: &Fakes, user: UserId, currency: Option<Currency>) -> Settings {
        let input = SetDisplayCurrencyInput { user, currency };
        fakes.set_display_currency().execute(input).await.unwrap()
    }

    #[tokio::test]
    async fn sets_the_currency_and_clears_it() {
        let fakes = Fakes::default();
        let user = UserId::generate();

        let settings = set(&fakes, user, Some(Currency::COP)).await;
        assert_eq!(settings.display_currency, Some(Currency::COP));
        assert_eq!(settings.display_currency_in_force(), Currency::COP);
        assert_eq!(fakes.get_settings().execute(user).await.unwrap(), settings);

        let settings = set(&fakes, user, None).await;
        assert_eq!(settings.display_currency, None);
        assert_eq!(settings.display_currency_in_force(), Currency::USD);
    }

    #[tokio::test]
    async fn writes_at_the_clocks_time() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        fakes.clock.advance(Duration::minutes(1));
        let made = fakes.clock.now();
        set(&fakes, user, Some(Currency::COP)).await;
        fakes.clock.advance(Duration::minutes(2));

        set(&fakes, user, None).await;

        let times = Times {
            created_at: made,
            updated_at: fakes.clock.now(),
        };
        assert_eq!(fakes.store.times(user), Some(times));
    }

    #[tokio::test]
    async fn the_store_failing_is_unavailable() {
        let fakes = Fakes::default();
        fakes.store.outage.set(true);
        let input = SetDisplayCurrencyInput {
            user: UserId::generate(),
            currency: Some(Currency::EUR),
        };

        assert_unavailable(fakes.set_display_currency().execute(input).await);
    }
}
