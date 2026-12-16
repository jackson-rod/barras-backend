//! `SetLanguage`: the language the app speaks to the person (BAR-96 spec §3.7).

use std::sync::Arc;

use barras_kernel::{Clock, UserId};

use crate::domain::errors::SettingsError;
use crate::domain::language::Language;
use crate::domain::settings::Settings;
use crate::ports::SettingsStore;

/// The language, or `None` to follow the phone's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SetLanguageInput {
    pub user: UserId,
    pub language: Option<Language>,
}

/// Sets or clears the language, and answers the settings.
pub struct SetLanguage {
    pub settings: Arc<dyn SettingsStore>,
    pub clock: Arc<dyn Clock>,
}

impl SetLanguage {
    pub async fn execute(&self, input: SetLanguageInput) -> Result<Settings, SettingsError> {
        self.settings
            .set_language(input.user, input.language, self.clock.now())
            .await
    }
}

#[cfg(test)]
mod tests {
    use time::Duration;

    use super::*;

    use crate::application::tests::assert_unavailable;
    use crate::testing::{Fakes, Times};

    async fn set(fakes: &Fakes, user: UserId, language: Option<Language>) -> Settings {
        let input = SetLanguageInput { user, language };
        fakes.set_language().execute(input).await.unwrap()
    }

    #[tokio::test]
    async fn sets_the_language_and_clears_it() {
        let fakes = Fakes::default();
        let user = UserId::generate();

        let settings = set(&fakes, user, Some(Language::Es)).await;
        assert_eq!(settings.language, Some(Language::Es));
        assert_eq!(fakes.get_settings().execute(user).await.unwrap(), settings);

        let settings = set(&fakes, user, None).await;
        assert_eq!(settings.language, None);
    }

    #[tokio::test]
    async fn writes_at_the_clocks_time() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        fakes.clock.advance(Duration::minutes(1));
        let made = fakes.clock.now();
        set(&fakes, user, Some(Language::En)).await;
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
        let input = SetLanguageInput {
            user: UserId::generate(),
            language: Some(Language::En),
        };

        assert_unavailable(fakes.set_language().execute(input).await);
    }
}
