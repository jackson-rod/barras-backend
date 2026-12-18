//! `OnboardingPreferences`: onboarding's second step, the display currency and the interests.

use barras_kernel::fixed_code::FixedCode;
use barras_settings::domain::crypto::Crypto;
use barras_settings::domain::step::{Preferences, StepAnswer};
use barras_settings::domain::stock_interest::StockInterest;
use garde::Validate;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::{codes, currency_code};
use crate::error::ApiError;
use crate::refusals::Refusals;

/// The currency the app shows amounts in, the cryptocurrencies the person follows and their
/// interest in stocks; each `null` or left out when the person skipped it.
#[derive(Deserialize, Serialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct OnboardingPreferences {
    /// A code of `currencies` in `GET /api/v1/options`.
    #[garde(skip)]
    #[schema(pattern = "^[A-Z]{3}$")]
    display_currency: Option<String>,
    /// Codes of `cryptos` in `GET /api/v1/options`, none twice.
    #[garde(skip)]
    #[schema(max_items = 6)]
    cryptos: Option<Vec<String>>,
    /// A code of `stockInterests` in `GET /api/v1/options`.
    #[garde(skip)]
    stock_interest: Option<String>,
}

impl OnboardingPreferences {
    pub(crate) fn into_answer(self) -> Result<StepAnswer, ApiError> {
        let mut refusals = Refusals::default();
        let display_currency = refusals.optional(self.display_currency, |refusals, code| {
            refusals.currency("displayCurrency", code)
        });
        let cryptos = refusals.optional(self.cryptos, |refusals, sent| {
            refusals.picks::<Crypto>("cryptos", sent)
        });
        let stock_interest = refusals.optional(self.stock_interest, |refusals, code| {
            refusals.code::<StockInterest>("stockInterest", code)
        });
        let ((display_currency, cryptos), stock_interest) =
            refusals.finish(display_currency.zip(cryptos).zip(stock_interest))?;
        Ok(StepAnswer::Preferences(Preferences {
            display_currency,
            cryptos,
            stock_interest,
        }))
    }
}

impl From<Preferences> for OnboardingPreferences {
    fn from(preferences: Preferences) -> Self {
        Self {
            display_currency: preferences.display_currency.map(currency_code),
            cryptos: preferences.cryptos.map(|cryptos| codes(cryptos.as_slice())),
            stock_interest: preferences
                .stock_interest
                .map(|interest| interest.code().to_owned()),
        }
    }
}
