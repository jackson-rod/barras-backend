//! `SettingsDisplayCurrency`: the body that sets the currency the app shows amounts in.

use barras_kernel::UserId;
use barras_settings::application::SetDisplayCurrencyInput;
use garde::Validate;
use serde::Deserialize;
use utoipa::ToSchema;

use crate::error::ApiError;
use crate::refusals::Refusals;

/// The currency the app shows amounts in; `null` or left out goes back to USD.
#[derive(Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct SettingsDisplayCurrency {
    /// A code of `currencies` in `GET /api/v1/options`.
    #[garde(skip)]
    #[schema(pattern = "^[A-Z]{3}$")]
    display_currency: Option<String>,
}

impl SettingsDisplayCurrency {
    pub(crate) fn into_input(self, user: UserId) -> Result<SetDisplayCurrencyInput, ApiError> {
        let mut refusals = Refusals::default();
        let currency = refusals.optional(self.display_currency, |refusals, code| {
            refusals.currency("displayCurrency", code)
        });
        let currency = refusals.finish(currency)?;
        Ok(SetDisplayCurrencyInput { user, currency })
    }
}
