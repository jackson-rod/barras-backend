//! `GetSettings`: a person's settings and their onboarding progress (BAR-96 spec §3.7, §3.14).

use std::sync::Arc;

use barras_kernel::UserId;

use crate::domain::errors::SettingsError;
use crate::domain::settings::Settings;
use crate::ports::SettingsStore;

/// Reads the settings of the signed-in person, in one query, so that after a sign-in one read
/// tells the app whether to show onboarding or Home.
pub struct GetSettings {
    pub settings: Arc<dyn SettingsStore>,
}

impl GetSettings {
    pub async fn execute(&self, user: UserId) -> Result<Settings, SettingsError> {
        self.settings.read(user).await
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::Currency;

    use super::*;

    use crate::application::tests::{assert_unavailable, named};
    use crate::application::{
        MarkTourSeenInput, SetHomePeriodInput, SetLanguageInput, SetNotificationInput,
    };
    use crate::domain::home_period::HomePeriod;
    use crate::domain::language::Language;
    use crate::domain::notification_kind::NotificationKind;
    use crate::domain::notifications::Notifications;
    use crate::domain::progress::Progress;
    use crate::domain::tour::Tour;
    use crate::testing::Fakes;

    #[tokio::test]
    async fn a_person_with_no_row_has_the_defaults() {
        let fakes = Fakes::default();

        let settings = fakes
            .get_settings()
            .execute(UserId::generate())
            .await
            .unwrap();

        assert_eq!(settings, Settings::new_person());
        assert_eq!(settings.display_currency_in_force(), Currency::USD);
        assert_eq!(settings.home_period_in_force(), HomePeriod::OneDay);
    }

    #[tokio::test]
    async fn answers_what_was_set_and_the_progress() {
        let fakes = Fakes::default();
        let user = named(&fakes).await;
        let language = SetLanguageInput {
            user,
            language: Some(Language::En),
        };
        fakes.set_language().execute(language).await.unwrap();
        let period = SetHomePeriodInput {
            user,
            period: Some(HomePeriod::SevenDays),
        };
        fakes.set_home_period().execute(period).await.unwrap();
        let tour = MarkTourSeenInput {
            user,
            tour: Tour::Markets,
        };
        fakes.mark_tour_seen().execute(tour).await.unwrap();
        let switch = SetNotificationInput {
            user,
            kind: NotificationKind::News,
            enabled: true,
        };
        fakes.set_notification().execute(switch).await.unwrap();

        let settings = fakes.get_settings().execute(user).await.unwrap();

        assert_eq!(
            settings,
            Settings {
                display_currency: None,
                language: Some(Language::En),
                home_period: Some(HomePeriod::SevenDays),
                tours_seen: vec![Tour::Markets],
                progress: Progress::new(1, None).unwrap(),
                notifications: Notifications::from_choices([(NotificationKind::News, true)]),
            }
        );
    }

    #[tokio::test]
    async fn the_store_failing_is_unavailable() {
        let fakes = Fakes::default();
        fakes.store.outage.set(true);

        assert_unavailable(fakes.get_settings().execute(UserId::generate()).await);
    }
}
