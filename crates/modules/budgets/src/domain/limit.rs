//! `Limit`: the most a person wants to spend in a period (BAR-43 spec §3.6).

use std::fmt;

use barras_kernel::{Figure, Money};
use rust_decimal::Decimal;
use thiserror::Error;

/// Some money over 0, at two places. Its currency is the budget's, kept beside it.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Limit(Decimal);

/// What a person means to spend is personal data: no log shows it.
impl fmt::Debug for Limit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Limit(******)")
    }
}

/// Why a number is not a limit. It names the rule broken, never the number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum LimitError {
    #[error("a limit has at most 18 integer digits and 2 decimal places")]
    NotAnAmount,
    #[error("a limit is over 0")]
    NotPositive,
}

impl Limit {
    /// Keeps the limit at two places. One with more places or more than 18 integer digits, or not
    /// over 0, is refused, never rounded.
    pub fn new(amount: Decimal) -> Result<Self, LimitError> {
        let amount = Money::checked_amount(amount).map_err(|_| LimitError::NotAnAmount)?;
        if amount <= Decimal::ZERO {
            return Err(LimitError::NotPositive);
        }
        Ok(Self(amount))
    }

    pub fn amount(self) -> Decimal {
        self.0
    }
}

impl From<Limit> for Figure {
    fn from(limit: Limit) -> Self {
        Self::of_amount(limit.0)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A limit written as the wire writes it.
    pub(crate) fn limit(text: &str) -> Limit {
        Limit::new(Decimal::from_str_exact(text).unwrap()).unwrap()
    }

    #[test]
    fn a_limit_is_an_amount_over_0_kept_at_two_places() {
        assert_eq!(limit("5").amount().to_string(), "5.00");
        assert_eq!(limit("0.01").amount().to_string(), "0.01");
        let most = limit("999999999999999999.99");
        assert_eq!(Figure::from(most).amount(), most.amount());
        for (text, error) in [
            ("0", LimitError::NotPositive),
            ("-1", LimitError::NotPositive),
            ("0.001", LimitError::NotAnAmount),
            ("1000000000000000000", LimitError::NotAnAmount),
        ] {
            let refused = Limit::new(Decimal::from_str_exact(text).unwrap());
            assert_eq!(refused, Err(error), "{text}");
        }
    }

    #[test]
    fn debug_hides_the_money() {
        assert_eq!(format!("{:?}", limit("12.34")), "Limit(******)");
    }
}
