//! The bodies of the onboarding and settings routes and of their answers (BAR-19 plan S10,
//! S11). A body reads each field as it travels and checks it by hand through `Refusals`, which
//! collects every rule it breaks, so that one `VALIDATION_FAILED` names every field at once,
//! rules across fields included. A step's body is also its part of `Onboarding`, so that the app
//! sends back what it reads. No garde rule holds them: most rules cross fields.

mod budget_plan;
mod display_currency;
mod fixed_expenses;
mod goals;
mod home_period;
mod income;
mod institutions;
mod language;
mod name;
mod notification;
mod onboarding;
mod options;
mod preferences;
mod progress;
mod push_token;
mod settings;
mod time_zone;
mod tour_seen;

pub(super) use budget_plan::OnboardingBudgetPlan;
pub(super) use display_currency::SettingsDisplayCurrency;
pub(super) use fixed_expenses::OnboardingFixedExpenses;
pub(super) use goals::OnboardingGoals;
pub(super) use home_period::SettingsHomePeriod;
pub(super) use income::OnboardingIncome;
pub(super) use institutions::OnboardingInstitutions;
pub(super) use language::SettingsLanguage;
pub(super) use name::OnboardingName;
pub(super) use notification::SettingsNotification;
pub(super) use onboarding::Onboarding;
pub(super) use options::Options;
pub(super) use preferences::OnboardingPreferences;
pub(super) use progress::OnboardingProgress;
pub(super) use push_token::SettingsPushToken;
pub(super) use settings::Settings;
pub(super) use time_zone::SettingsTimeZone;
pub(super) use tour_seen::SettingsTourSeen;

use barras_kernel::Currency;
use barras_kernel::fixed_code::FixedCode;
use barras_settings::domain::picks::{Picks, PicksError};

use crate::error::ApiError;
use crate::extract::IS_NOT_VALID;
use crate::refusals::Refusals;

// Settings' own reader: `Picks` is settings' type, so the shared `Refusals` never names it.
impl Refusals {
    /// A list of codes from `T`'s catalog, none twice: a repeat is refused at the later one.
    pub(super) fn picks<T: FixedCode + PartialEq>(
        &mut self,
        key: &str,
        codes: &[String],
    ) -> Option<Picks<T>> {
        let items = self.items(key, codes)?;
        match Picks::new(items) {
            Ok(picks) => Some(picks),
            Err(PicksError::Repeated { index }) => {
                self.refuse(format!("{key}[{index}]"), IS_NOT_VALID);
                None
            }
        }
    }
}

/// The one field of a setting's body, which `null` or left out sets back to its default:
/// `Ok(None)` then; otherwise what `read` takes from it, or `VALIDATION_FAILED` at the key it
/// refused. The display currency, the language, Home's period and the time zone read their bodies
/// through it.
fn setting<T>(
    field: Option<String>,
    read: impl FnOnce(&mut Refusals, &String) -> Option<T>,
) -> Result<Option<T>, ApiError> {
    let mut refusals = Refusals::default();
    let value = refusals.optional(field, read);
    refusals.finish(value)
}

/// The codes of a list, in its order.
fn codes<T: FixedCode>(items: &[T]) -> Vec<String> {
    items.iter().map(|item| item.code().to_owned()).collect()
}

/// A currency as it travels.
fn currency_code(currency: Currency) -> String {
    currency.as_str().to_owned()
}

#[cfg(test)]
mod tests {
    use barras_settings::domain::crypto::Crypto;

    use super::*;
    use crate::extract::IS_NOT_ACCEPTED;
    use crate::refusals::keys;

    #[test]
    fn each_item_outside_its_catalog_is_refused_at_its_index() {
        let mut refusals = Refusals::default();

        let picked = refusals.picks::<Crypto>(
            "cryptos",
            &["doge".to_owned(), "btc".to_owned(), "shib".to_owned()],
        );

        assert!(picked.is_none());
        assert_eq!(
            keys(&refusals),
            [
                ("cryptos[0]", [IS_NOT_ACCEPTED.to_owned()].as_slice()),
                ("cryptos[2]", [IS_NOT_ACCEPTED.to_owned()].as_slice()),
            ]
        );
    }
}
