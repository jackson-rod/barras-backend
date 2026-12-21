//! `SetNotification`: one switch of the push notifications (BAR-97 spec §3.14; BAR-31 plan S2,
//! S3).

use std::sync::Arc;

use barras_kernel::UserId;

use crate::domain::errors::SettingsError;
use crate::domain::notification_kind::NotificationKind;
use crate::domain::settings::Settings;
use crate::ports::SettingsStore;

/// The kind of notification and whether the person wants it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SetNotificationInput {
    pub user: UserId,
    pub kind: NotificationKind,
    pub enabled: bool,
}

/// Turns one kind on or off, and answers the settings.
pub struct SetNotification {
    pub settings: Arc<dyn SettingsStore>,
}

impl SetNotification {
    pub async fn execute(&self, input: SetNotificationInput) -> Result<Settings, SettingsError> {
        self.settings
            .set_notification(input.user, input.kind, input.enabled)
            .await
    }
}

#[cfg(test)]
mod tests {
    use NotificationKind::{Goals, News, PriceAlerts, Trends};

    use super::*;

    use crate::application::tests::assert_unavailable;
    use crate::testing::Fakes;

    async fn set(fakes: &Fakes, user: UserId, kind: NotificationKind, enabled: bool) -> Settings {
        let input = SetNotificationInput {
            user,
            kind,
            enabled,
        };
        fakes.set_notification().execute(input).await.unwrap()
    }

    fn switches(settings: &Settings) -> Vec<(NotificationKind, bool)> {
        settings.notifications.iter().collect()
    }

    #[tokio::test]
    async fn stores_the_switch_and_answers_every_kind_with_it() {
        let fakes = Fakes::default();
        let user = UserId::generate();

        let settings = set(&fakes, user, News, true).await;

        let expected = [
            (PriceAlerts, true),
            (Trends, true),
            (News, true),
            (Goals, true),
        ];
        assert_eq!(switches(&settings), expected);
        assert_eq!(fakes.get_settings().execute(user).await.unwrap(), settings);
    }

    #[tokio::test]
    async fn a_switch_moved_again_keeps_the_last_choice_and_the_others() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        set(&fakes, user, Trends, false).await;
        set(&fakes, user, Goals, false).await;

        let settings = set(&fakes, user, Trends, true).await;

        let expected = [
            (PriceAlerts, true),
            (Trends, true),
            (News, false),
            (Goals, false),
        ];
        assert_eq!(switches(&settings), expected);
    }

    #[tokio::test]
    async fn a_switch_changes_no_other_setting_and_no_other_person() {
        let fakes = Fakes::default();
        let (user, other) = (UserId::generate(), UserId::generate());

        let settings = set(&fakes, user, PriceAlerts, false).await;

        assert!(!settings.notifications.enabled(PriceAlerts));
        assert_eq!(
            settings,
            Settings {
                notifications: settings.notifications.clone(),
                ..Settings::new_person()
            }
        );
        assert_eq!(
            fakes.get_settings().execute(other).await.unwrap(),
            Settings::new_person()
        );
    }

    #[tokio::test]
    async fn the_store_failing_is_unavailable() {
        let fakes = Fakes::default();
        fakes.store.outage.set(true);
        let input = SetNotificationInput {
            user: UserId::generate(),
            kind: Goals,
            enabled: false,
        };

        assert_unavailable(fakes.set_notification().execute(input).await);
    }
}
