//! The currency the app shows money in until a person picks one (BAR-96 spec §3.6; BAR-19 plan
//! S3). The list a person picks from is the kernel's `CURRENCIES`.

use barras_kernel::Currency;

/// The currency the app shows money in until the person picks one.
pub const DEFAULT_DISPLAY_CURRENCY: Currency = Currency::USD;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_currency_shown_until_a_person_picks_one_is_usd() {
        assert_eq!(DEFAULT_DISPLAY_CURRENCY, Currency::USD);
    }
}
