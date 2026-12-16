//! `SetLanguage`: the language the app speaks to the person (BAR-96 spec §3.7).

use std::sync::Arc;

use barras_kernel::UserId;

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
}

impl SetLanguage {
    pub async fn execute(&self, input: SetLanguageInput) -> Result<Settings, SettingsError> {
        self.settings.set_language(input.user, input.language).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::application::tests::assert_unavailable;
    use crate::testing::Fakes;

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
