//! Capital's `PersonZone`, bridged to the settings that keep it (BAR-43 spec §3.5): a module depends
//! on no other, so the composition root hands the call of the port to settings' use case.

use async_trait::async_trait;
use barras_capital::domain::errors::CapitalError;
use barras_capital::ports::PersonZone;
use barras_kernel::{TimeZone, UserId};
use barras_settings::application::GetSettings;

/// The time zone of a person's settings.
pub(crate) struct ZoneInSettings(pub(crate) GetSettings);

#[async_trait]
impl PersonZone for ZoneInSettings {
    async fn of(&self, user: UserId) -> Result<TimeZone, CapitalError> {
        let settings = self.0.execute(user).await;
        let settings = settings.map_err(|cause| CapitalError::Unavailable(Box::new(cause)))?;
        Ok(settings.time_zone_in_force())
    }
}

#[cfg(test)]
mod tests {
    use std::error::Error as _;

    use barras_kernel::AppError as _;
    use barras_settings::application::SetTimeZoneInput;
    use barras_settings::testing::Fakes;

    use super::*;

    #[tokio::test]
    async fn the_zone_is_the_one_of_the_person_s_settings_and_bogota_until_then() {
        let fakes = Fakes::default();
        let zones = ZoneInSettings(fakes.get_settings());
        let user = UserId::generate();
        assert_eq!(zones.of(user).await.unwrap(), TimeZone::DEFAULT);

        let time_zone = TimeZone::parse("America/Santiago").unwrap();
        let set = SetTimeZoneInput {
            user,
            time_zone: Some(time_zone.clone()),
        };
        fakes.set_time_zone().execute(set).await.unwrap();

        assert_eq!(zones.of(user).await.unwrap(), time_zone);
        let another = zones.of(UserId::generate()).await.unwrap();
        assert_eq!(another, TimeZone::DEFAULT);
    }

    #[tokio::test]
    async fn settings_that_do_not_answer_are_capital_unavailable_and_keep_why() {
        let fakes = Fakes::default();
        fakes.store.outage.set(true);
        let zones = ZoneInSettings(fakes.get_settings());

        let error = zones.of(UserId::generate()).await.unwrap_err();

        assert_eq!(error.code(), CapitalError::UNAVAILABLE);
        assert!(error.source().is_some());
    }
}
