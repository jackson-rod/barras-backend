//! Goals' `Person`, bridged to the settings that keep a person's time zone and display currency
//! (BAR-50 spec §3.8): a module depends on no other, so the composition root hands the call of the
//! port to settings' use case.

use async_trait::async_trait;
use barras_goals::domain::errors::GoalsError;
use barras_goals::ports::{Person, PersonSettings};
use barras_kernel::UserId;
use barras_settings::application::GetSettings;

/// What a person's settings say, read once for both.
pub(crate) struct PersonInSettings(pub(crate) GetSettings);

#[async_trait]
impl Person for PersonInSettings {
    async fn of(&self, user: UserId) -> Result<PersonSettings, GoalsError> {
        let settings = self.0.execute(user).await;
        let settings = settings.map_err(|cause| GoalsError::Unavailable(Box::new(cause)))?;
        Ok(PersonSettings {
            zone: settings.time_zone_in_force(),
            display_currency: settings.display_currency_in_force(),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::error::Error as _;

    use barras_kernel::{AppError as _, Currency, TimeZone};
    use barras_settings::application::{SetDisplayCurrencyInput, SetTimeZoneInput};
    use barras_settings::testing::Fakes;

    use super::*;

    #[tokio::test]
    async fn they_are_those_of_the_person_s_settings_and_the_defaults_until_then() {
        let fakes = Fakes::default();
        let person = PersonInSettings(fakes.get_settings());
        let user = UserId::generate();
        let defaults = PersonSettings {
            zone: TimeZone::DEFAULT,
            display_currency: Currency::USD,
        };
        assert_eq!(person.of(user).await.unwrap(), defaults);

        let zone = TimeZone::parse("America/Santiago").unwrap();
        let set = SetTimeZoneInput {
            user,
            time_zone: Some(zone.clone()),
        };
        fakes.set_time_zone().execute(set).await.unwrap();
        let set = SetDisplayCurrencyInput {
            user,
            currency: Some(Currency::COP),
        };
        fakes.set_display_currency().execute(set).await.unwrap();

        let expected = PersonSettings {
            zone,
            display_currency: Currency::COP,
        };
        assert_eq!(person.of(user).await.unwrap(), expected);
        let another = person.of(UserId::generate()).await.unwrap();
        assert_eq!(another, defaults);
    }

    #[tokio::test]
    async fn settings_that_do_not_answer_are_goals_unavailable_and_keep_why() {
        let fakes = Fakes::default();
        fakes.store.outage.set(true);
        let person = PersonInSettings(fakes.get_settings());

        let error = person.of(UserId::generate()).await.unwrap_err();

        assert_eq!(error.code(), GoalsError::UNAVAILABLE);
        assert!(error.source().is_some());
    }
}
