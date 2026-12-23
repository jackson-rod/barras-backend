//! `Percent`: a figure in percent, kept to the 2 decimals DANE publishes (BAR-39 plan R2b).

use std::fmt;

use barras_kernel::round_money;
use rust_decimal::Decimal;
use thiserror::Error;

/// A percent from -100 to 1,000, with 2 decimals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Percent(Decimal);

/// Why a value is not a `Percent`. It never quotes the value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("the percent is out of range")]
pub struct PercentOutOfRange;

impl Percent {
    /// The percent `value` rounds to, by the workspace's one rounding.
    pub fn new(value: Decimal) -> Result<Self, PercentOutOfRange> {
        if value < -Decimal::ONE_HUNDRED || value > Decimal::ONE_THOUSAND {
            return Err(PercentOutOfRange);
        }
        let mut rounded = round_money(value);
        // The same percent is always written the same: 6.3 as 6.30.
        rounded.rescale(2);
        Ok(Self(rounded))
    }

    pub fn value(self) -> Decimal {
        self.0
    }
}

/// With its 2 decimals, as `6.30`.
impl fmt::Display for Percent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::domain::rate::tests::decimal;

    pub(crate) fn percent(text: &str) -> Percent {
        Percent::new(decimal(text)).unwrap()
    }

    #[test]
    fn it_keeps_two_decimals_a_tie_away_from_zero() {
        for (given, kept) in [
            ("6.6171", "6.62"),
            ("6.3", "6.30"),
            ("9", "9.00"),
            ("2.345", "2.35"),
            ("-0.125", "-0.13"),
            ("-0.001", "0.00"),
            ("8.4300", "8.43"),
        ] {
            assert_eq!(percent(given).to_string(), kept, "{given}");
            assert_eq!(percent(given).value(), decimal(kept));
        }
    }

    #[test]
    fn it_goes_from_minus_100_to_1000() {
        for text in ["-100", "1000"] {
            assert_eq!(percent(text).value(), decimal(text));
        }
        for text in ["-100.01", "1000.01", "-100.001", "1000.001"] {
            assert_eq!(
                Percent::new(decimal(text)),
                Err(PercentOutOfRange),
                "{text}"
            );
        }
    }
}
