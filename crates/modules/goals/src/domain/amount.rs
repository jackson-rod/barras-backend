//! `Amount`: the money of a goal, its target or what a contribution sets aside, by the rule of the
//! kernel's `Money` (BAR-50 spec §3.2, §3.3). Its currency is the goal's or the place's, kept beside
//! it.

use std::fmt;

use barras_kernel::{Figure, Money};
use rust_decimal::Decimal;
use thiserror::Error;

/// An amount over 0 and under 10^18, at two places.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Amount(Decimal);

/// A person's money is personal data: no log shows it.
impl fmt::Debug for Amount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Amount(******)")
    }
}

/// Why a number is not an amount. It names the rule broken, never the number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum AmountError {
    #[error("an amount has at most 18 integer digits and 2 decimal places")]
    NotAnAmount,
    #[error("an amount is over 0")]
    NotPositive,
}

impl Amount {
    /// Keeps the amount at two places. One with more places or more than 18 integer digits, or not
    /// over 0, is refused, never rounded.
    pub fn new(amount: Decimal) -> Result<Self, AmountError> {
        let amount = Money::checked_amount(amount).map_err(|_| AmountError::NotAnAmount)?;
        if amount <= Decimal::ZERO {
            return Err(AmountError::NotPositive);
        }
        Ok(Self(amount))
    }

    pub fn amount(self) -> Decimal {
        self.0
    }
}

impl From<Amount> for Figure {
    fn from(amount: Amount) -> Self {
        Self::of_amount(amount.0)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// An amount as the wire writes it.
    pub(crate) fn amount(text: &str) -> Amount {
        Amount::new(Decimal::from_str_exact(text).unwrap()).unwrap()
    }

    /// A figure as the wire writes it.
    pub(crate) fn figure(text: &str) -> Figure {
        Figure::of_sum(Decimal::from_str_exact(text).unwrap()).unwrap()
    }

    fn refused(text: &str) -> AmountError {
        Amount::new(Decimal::from_str_exact(text).unwrap()).unwrap_err()
    }

    #[test]
    fn an_amount_is_over_0_and_under_10_to_the_18_at_two_places() {
        for (text, kept) in [
            ("0.01", "0.01"),
            ("5", "5.00"),
            ("999999999999999999.99", "999999999999999999.99"),
        ] {
            assert_eq!(amount(text).amount().to_string(), kept);
            assert_eq!(Figure::from(amount(text)), figure(kept));
        }
        assert_eq!(refused("0"), AmountError::NotPositive);
        assert_eq!(refused("-0.01"), AmountError::NotPositive);
        assert_eq!(refused("0.001"), AmountError::NotAnAmount);
        assert_eq!(refused("1000000000000000000"), AmountError::NotAnAmount);
    }

    #[test]
    fn debug_hides_the_amount() {
        assert_eq!(format!("{:?}", amount("5")), "Amount(******)");
    }
}
