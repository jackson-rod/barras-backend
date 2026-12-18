//! `SettingsLanguage`: the body that sets the language the app speaks.

use barras_kernel::UserId;
use barras_settings::application::SetLanguageInput;
use barras_settings::domain::language::Language;
use garde::Validate;
use serde::Deserialize;
use utoipa::ToSchema;

use crate::error::ApiError;
use crate::refusals::Refusals;

/// The language the app speaks; `null` or left out follows the phone's language.
#[derive(Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct SettingsLanguage {
    /// A code of `languages` in `GET /api/v1/options`.
    #[garde(skip)]
    language: Option<String>,
}

impl SettingsLanguage {
    pub(crate) fn into_input(self, user: UserId) -> Result<SetLanguageInput, ApiError> {
        let mut refusals = Refusals::default();
        let language = refusals.optional(self.language, |refusals, code| {
            refusals.code::<Language>("language", code)
        });
        let language = refusals.finish(language)?;
        Ok(SetLanguageInput { user, language })
    }
}
