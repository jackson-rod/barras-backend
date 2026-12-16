//! The currencies a person may show their money in (BAR-96 spec §3.6; BAR-19 plan S3). Their
//! codes are ISO 4217's, not fixed codes of ours, so the list is a list, not a `FixedCode`.

use barras_kernel::Currency;
use thiserror::Error;

/// The currencies a person may pick, in the order the app shows them.
pub const CURRENCIES: [Currency; 4] = [Currency::COP, Currency::USD, Currency::EUR, Currency::VES];

/// The currency the app shows money in until the person picks one.
pub const DEFAULT_DISPLAY_CURRENCY: Currency = Currency::USD;

/// A currency code that is not on the list. It names no code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("the currency is not on the list")]
pub struct NotListed;

/// Reads a currency a person may pick: an ISO 4217 code on the list, in upper case.
pub fn listed(code: &str) -> Result<Currency, NotListed> {
    CURRENCIES
        .into_iter()
        .find(|currency| currency.as_str() == code)
        .ok_or(NotListed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_is_these_codes_in_this_order() {
        let codes: Vec<&str> = CURRENCIES.iter().map(Currency::as_str).collect();
        assert_eq!(codes, ["COP", "USD", "EUR", "VES"]);
    }

    #[test]
    fn each_listed_code_reads_as_its_currency() {
        for currency in CURRENCIES {
            assert_eq!(listed(currency.as_str()), Ok(currency));
        }
    }

    #[test]
    fn a_code_off_the_list_is_refused() {
        for code in ["GBP", "usd", "", "USDT"] {
            assert_eq!(listed(code), Err(NotListed), "{code:?}");
        }
        assert!(!NotListed.to_string().is_empty());
    }

    #[test]
    fn the_currency_shown_until_a_person_picks_one_is_usd() {
        assert_eq!(DEFAULT_DISPLAY_CURRENCY, Currency::USD);
    }
}
