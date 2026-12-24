//! `SetTimeZone`: the time zone the person's months are counted in (BAR-43 spec §3.5).

use std::sync::Arc;

use barras_kernel::{Clock, TimeZone, UserId};

use crate::domain::errors::SettingsError;
use crate::domain::settings::Settings;
use crate::ports::SettingsStore;

/// The time zone, or `None` to go back to `TimeZone::DEFAULT`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetTimeZoneInput {
    pub user: UserId,
    pub time_zone: Option<TimeZone>,
}

/// Sets or clears the time zone, and answers the settings. A name the store does not know is
/// `TimeZoneUnknown`, and nothing is written.
pub struct SetTimeZone {
    pub settings: Arc<dyn SettingsStore>,
    pub clock: Arc<dyn Clock>,
}

impl SetTimeZone {
    pub async fn execute(&self, input: SetTimeZoneInput) -> Result<Settings, SettingsError> {
        self.settings
            .set_time_zone(input.user, input.time_zone, self.clock.now())
            .await
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;
    use time::Duration;

    use super::*;

    use crate::application::tests::assert_unavailable;
    use crate::testing::{Fakes, Times, UNKNOWN_TIME_ZONE};

    fn zone(name: &str) -> Option<TimeZone> {
        Some(TimeZone::parse(name).unwrap())
    }

    async fn set(
        fakes: &Fakes,
        user: UserId,
        time_zone: Option<TimeZone>,
    ) -> Result<Settings, SettingsError> {
        let input = SetTimeZoneInput { user, time_zone };
        fakes.set_time_zone().execute(input).await
    }

    #[tokio::test]
    async fn sets_the_zone_and_clears_it_back_to_bogota() {
        let fakes = Fakes::default();
        let user = UserId::generate();

        let settings = set(&fakes, user, zone("Europe/Madrid")).await.unwrap();
        assert_eq!(settings.time_zone, zone("Europe/Madrid"));
        assert_eq!(fakes.get_settings().execute(user).await.unwrap(), settings);

        let settings = set(&fakes, user, None).await.unwrap();
        assert_eq!(settings.time_zone, None);
        assert_eq!(settings.time_zone_in_force(), TimeZone::DEFAULT);
    }

    #[tokio::test]
    async fn writes_at_the_clocks_time() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        fakes.clock.advance(Duration::minutes(1));
        let made = fakes.clock.now();
        set(&fakes, user, zone("Europe/Madrid")).await.unwrap();
        fakes.clock.advance(Duration::minutes(2));

        set(&fakes, user, None).await.unwrap();

        let times = Times {
            created_at: made,
            updated_at: fakes.clock.now(),
        };
        assert_eq!(fakes.store.times(user), Some(times));
    }

    #[tokio::test]
    async fn a_name_the_store_does_not_know_is_refused_and_writes_nothing() {
        let fakes = Fakes::default();
        let user = UserId::generate();

        let refused = set(&fakes, user, zone(UNKNOWN_TIME_ZONE)).await;

        assert_eq!(
            refused.unwrap_err().code(),
            SettingsError::TIME_ZONE_UNKNOWN
        );
        assert!(!fakes.store.holds(user));
    }

    #[tokio::test]
    async fn the_store_failing_is_unavailable() {
        let fakes = Fakes::default();
        fakes.store.outage.set(true);

        assert_unavailable(set(&fakes, UserId::generate(), zone("Europe/Madrid")).await);
    }
}
