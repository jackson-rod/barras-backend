//! `SetHomePeriod`: the period over which Home shows the change of the person's capital (BAR-97
//! spec §3.13; BAR-28 plan S13).

use std::sync::Arc;

use barras_kernel::{Clock, UserId};

use crate::domain::errors::SettingsError;
use crate::domain::home_period::HomePeriod;
use crate::domain::settings::Settings;
use crate::ports::SettingsStore;

/// The period, or `None` to go back to one day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SetHomePeriodInput {
    pub user: UserId,
    pub period: Option<HomePeriod>,
}

/// Sets or clears Home's period, and answers the settings.
pub struct SetHomePeriod {
    pub settings: Arc<dyn SettingsStore>,
    pub clock: Arc<dyn Clock>,
}

impl SetHomePeriod {
    pub async fn execute(&self, input: SetHomePeriodInput) -> Result<Settings, SettingsError> {
        self.settings
            .set_home_period(input.user, input.period, self.clock.now())
            .await
    }
}

#[cfg(test)]
mod tests {
    use time::Duration;

    use super::*;

    use crate::application::tests::assert_unavailable;
    use crate::testing::{Fakes, Times};

    async fn set(fakes: &Fakes, user: UserId, period: Option<HomePeriod>) -> Settings {
        let input = SetHomePeriodInput { user, period };
        fakes.set_home_period().execute(input).await.unwrap()
    }

    #[tokio::test]
    async fn sets_the_period_and_clears_it_back_to_one_day() {
        let fakes = Fakes::default();
        let user = UserId::generate();

        let settings = set(&fakes, user, Some(HomePeriod::SevenDays)).await;
        assert_eq!(settings.home_period, Some(HomePeriod::SevenDays));
        assert_eq!(fakes.get_settings().execute(user).await.unwrap(), settings);

        let settings = set(&fakes, user, None).await;
        assert_eq!(settings.home_period, None);
        assert_eq!(settings.home_period_in_force(), HomePeriod::OneDay);
    }

    #[tokio::test]
    async fn writes_at_the_clocks_time() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        fakes.clock.advance(Duration::minutes(1));
        let made = fakes.clock.now();
        set(&fakes, user, Some(HomePeriod::ThirtyDays)).await;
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
        let input = SetHomePeriodInput {
            user: UserId::generate(),
            period: Some(HomePeriod::SevenDays),
        };

        assert_unavailable(fakes.set_home_period().execute(input).await);
    }
}
