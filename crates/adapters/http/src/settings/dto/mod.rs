//! The bodies of the onboarding and settings routes and of their answers (BAR-19 plan S10,
//! S11). A body reads each field as it travels and checks it by hand through `Refusals`, which
//! collects every rule it breaks, so that one `VALIDATION_FAILED` names every field at once,
//! rules across fields included. A step's body is also its part of `Onboarding`, so that the app
//! sends back what it reads. No garde rule holds them: most rules cross fields.

mod budget_plan;
mod display_currency;
mod fixed_expenses;
mod goals;
mod income;
mod institutions;
mod language;
mod name;
mod onboarding;
mod options;
mod preferences;
mod progress;
mod settings;
mod tour_seen;

pub(super) use budget_plan::OnboardingBudgetPlan;
pub(super) use display_currency::SettingsDisplayCurrency;
pub(super) use fixed_expenses::OnboardingFixedExpenses;
pub(super) use goals::OnboardingGoals;
pub(super) use income::OnboardingIncome;
pub(super) use institutions::OnboardingInstitutions;
pub(super) use language::SettingsLanguage;
pub(super) use name::OnboardingName;
pub(super) use onboarding::Onboarding;
pub(super) use options::Options;
pub(super) use preferences::OnboardingPreferences;
pub(super) use progress::OnboardingProgress;
pub(super) use settings::Settings;
pub(super) use tour_seen::SettingsTourSeen;

use barras_kernel::{Currency, Money};
use barras_settings::domain::currencies;
use barras_settings::domain::fixed_code::{self, FixedCode};
use barras_settings::domain::picks::{Picks, PicksError};
use rust_decimal::Decimal;

use crate::error::{ApiError, FieldErrors};
use crate::extract::{IS_NOT_ACCEPTED, IS_NOT_VALID, IS_REQUIRED};

/// The rules a body broke, each at the key of its field, `net`, or of an item, `cryptos[1]`.
/// Every reader that answers `None` refuses its key, so a value missing at the end comes with a
/// refusal. A message never quotes what was sent.
#[derive(Default)]
pub(super) struct Refusals(FieldErrors);

impl Refusals {
    pub(super) fn refuse(&mut self, key: impl Into<String>, message: &str) {
        self.0
            .entry(key.into())
            .or_default()
            .push(message.to_owned());
    }

    /// What `outcome` holds, or `None` with `key` refused with `message`.
    pub(super) fn read<T, E>(
        &mut self,
        key: &str,
        outcome: Result<T, E>,
        message: &str,
    ) -> Option<T> {
        let value = outcome.ok();
        if value.is_none() {
            self.refuse(key, message);
        }
        value
    }

    /// The field, or `None` with `key` refused as missing.
    pub(super) fn require<T>(&mut self, key: &str, value: Option<T>) -> Option<T> {
        self.read(key, value.ok_or(()), IS_REQUIRED)
    }

    /// A field that may be left out: `Some(None)` when it was, `None` when `read` refused it.
    pub(super) fn optional<V, T>(
        &mut self,
        value: Option<V>,
        read: impl FnOnce(&mut Self, &V) -> Option<T>,
    ) -> Option<Option<T>> {
        match value {
            None => Some(None),
            Some(value) => read(self, &value).map(Some),
        }
    }

    /// A code a person may pick now from `T`'s catalog: one outside it, or retired, is not
    /// accepted.
    pub(super) fn code<T: FixedCode>(&mut self, key: &str, code: &str) -> Option<T> {
        self.read(key, fixed_code::choose(code), IS_NOT_ACCEPTED)
    }

    /// A currency of Barras's list. One the list lacks is not accepted here, never left to the
    /// database, which would refuse it as an outage.
    pub(super) fn currency(&mut self, key: &str, code: &str) -> Option<Currency> {
        self.read(key, currencies::listed(code), IS_NOT_ACCEPTED)
    }

    /// An amount in the wire form of money, above zero.
    pub(super) fn amount(&mut self, key: &str, amount: &str) -> Option<Decimal> {
        let positive = Money::parse_amount(amount)
            .ok()
            .filter(|amount| *amount > Decimal::ZERO);
        self.read(key, positive.ok_or(()), IS_NOT_VALID)
    }

    /// Each code of a list from `T`'s catalog, each refused at its item; `None` once any is. A
    /// list longer than the catalog, retired codes included, repeats a code or holds one outside
    /// it, so it is refused at `key` before any item is read: one key, never one per item, which
    /// a body of 1 MiB would turn into an answer of megabytes.
    pub(super) fn items<T: FixedCode>(&mut self, key: &str, codes: &[String]) -> Option<Vec<T>> {
        if codes.len() > T::ALL.len() {
            self.refuse(key, IS_NOT_VALID);
            return None;
        }
        let items: Vec<Option<T>> = codes
            .iter()
            .enumerate()
            .map(|(index, code)| self.code(&format!("{key}[{index}]"), code))
            .collect();
        items.into_iter().collect()
    }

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

    /// `value` when no rule was broken; otherwise `VALIDATION_FAILED` with every key refused.
    pub(super) fn finish<T>(self, value: Option<T>) -> Result<T, ApiError> {
        match value {
            Some(value) if self.0.is_empty() => Ok(value),
            _ => Err(self.into_error()),
        }
    }

    pub(super) fn into_error(self) -> ApiError {
        ApiError::validation(self.0)
    }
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

    fn keys(refusals: &Refusals) -> Vec<(&str, &[String])> {
        refusals
            .0
            .iter()
            .map(|(key, messages)| (key.as_str(), messages.as_slice()))
            .collect()
    }

    #[test]
    fn a_value_without_a_refusal_is_never_lost() {
        let refusals = Refusals::default();

        assert!(refusals.finish(None::<()>).is_err());
    }

    #[test]
    fn a_refusal_fails_a_value_that_was_read() {
        let mut refusals = Refusals::default();
        refusals.refuse("net", IS_NOT_VALID);

        assert!(refusals.finish(Some(())).is_err());
    }

    /// A catalog with a retired code, which no catalog of Barras has yet.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Fruit {
        Apple,
        Pear,
    }

    impl FixedCode for Fruit {
        const ALL: &'static [Self] = &[Self::Apple, Self::Pear];

        fn code(self) -> &'static str {
            match self {
                Self::Apple => "apple",
                Self::Pear => "pear",
            }
        }

        fn retired(self) -> bool {
            self == Self::Pear
        }
    }

    #[test]
    fn a_retired_code_is_not_accepted_as_one_outside_the_catalog_is() {
        let mut refusals = Refusals::default();

        assert_eq!(refusals.code::<Fruit>("apple", "apple"), Some(Fruit::Apple));
        assert_eq!(refusals.code::<Fruit>("pear", "pear"), None);
        assert_eq!(refusals.code::<Fruit>("plum", "plum"), None);
        assert_eq!(
            keys(&refusals),
            [
                ("pear", [IS_NOT_ACCEPTED.to_owned()].as_slice()),
                ("plum", [IS_NOT_ACCEPTED.to_owned()].as_slice()),
            ]
        );
    }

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

    #[test]
    fn a_list_longer_than_its_catalog_is_refused_at_its_key_before_its_items() {
        let mut refusals = Refusals::default();

        let read = refusals.items::<Fruit>("fruits", &["", "", ""].map(str::to_owned));

        assert_eq!(read, None);
        assert_eq!(
            keys(&refusals),
            [("fruits", [IS_NOT_VALID.to_owned()].as_slice())]
        );
    }

    // `Fruit` offers one code of two, so a list of two reads its items only when the bound
    // counts the retired code too.
    #[test]
    fn a_list_as_long_as_its_catalog_with_its_retired_codes_reads_each_item() {
        let mut refusals = Refusals::default();

        let read = refusals.items::<Fruit>("fruits", &["apple", "pear"].map(str::to_owned));

        assert_eq!(read, None);
        assert_eq!(
            keys(&refusals),
            [("fruits[1]", [IS_NOT_ACCEPTED.to_owned()].as_slice())]
        );
    }
}
