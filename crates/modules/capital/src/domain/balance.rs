//! `Balance`: the money an account holds, as the person sets it (BAR-22 spec §3.4).

use std::fmt;

use barras_kernel::Money;
use rust_decimal::Decimal;
use thiserror::Error;

/// An account's balance: an amount of 0 or more, at two places, sized by `Money`'s rule as the
/// column `numeric(20,2)`. Its currency is the account's, kept beside it, since a change of the
/// balance never changes the currency.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Balance(Decimal);

/// A person's money is personal data, as settings' income is: a log or a panic that formats an
/// account, or a use case's input, shows the balance hidden.
impl fmt::Debug for Balance {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Balance(******)")
    }
}

/// Why an amount is not a balance. It names the rule broken, never the amount.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum BalanceError {
    #[error("a balance has at most 18 integer digits and 2 decimal places")]
    NotAnAmount,
    #[error("a balance is 0 or more")]
    Negative,
}

impl Balance {
    /// Keeps the amount at two places. One with more places or more than 18 integer digits, or
    /// below 0, is refused, never rounded.
    pub fn new(amount: Decimal) -> Result<Self, BalanceError> {
        let amount = Money::checked_amount(amount).map_err(|_| BalanceError::NotAnAmount)?;
        // `checked_amount` turns a zero's minus sign away, so only an amount below 0 is left.
        if amount.is_sign_negative() {
            return Err(BalanceError::Negative);
        }
        Ok(Self(amount))
    }

    pub fn amount(self) -> Decimal {
        self.0
    }

    pub fn is_zero(self) -> bool {
        self.0.is_zero()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_and_one_cent_are_kept_at_two_places() {
        let zero = Balance::new(Decimal::ZERO).unwrap();
        assert_eq!(zero.amount().to_string(), "0.00");
        assert!(zero.is_zero());
        let cent = Balance::new(Decimal::new(1, 2)).unwrap();
        assert_eq!(cent.amount().to_string(), "0.01");
        assert!(!cent.is_zero());
    }

    #[test]
    fn a_zero_with_a_minus_sign_is_zero() {
        let zero = Balance::new(-Decimal::new(0, 2)).unwrap().amount();
        assert_eq!(zero.to_string(), "0.00");
        assert!(!zero.is_sign_negative());
    }

    #[test]
    fn an_amount_below_zero_is_refused() {
        assert_eq!(
            Balance::new(Decimal::new(-1, 2)),
            Err(BalanceError::Negative)
        );
    }

    #[test]
    fn a_third_decimal_is_refused() {
        assert_eq!(
            Balance::new(Decimal::new(1, 3)),
            Err(BalanceError::NotAnAmount)
        );
    }

    #[test]
    fn a_nineteenth_integer_digit_is_refused() {
        let ten_to_the_18 = Decimal::new(1_000_000_000_000_000_000, 0);
        let largest = ten_to_the_18 - Decimal::new(1, 2);
        assert_eq!(Balance::new(largest).unwrap().amount(), largest);
        assert_eq!(Balance::new(ten_to_the_18), Err(BalanceError::NotAnAmount));
    }

    #[test]
    fn its_debug_hides_the_amount() {
        let balance = Balance::new(Decimal::new(325_000_000, 2)).unwrap();
        assert_eq!(format!("{balance:?}"), "Balance(******)");
    }
}
