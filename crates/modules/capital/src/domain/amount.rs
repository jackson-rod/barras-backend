//! `Amount` and `Value`: the money of an investment, each by the rule of the kernel's `Money`
//! (BAR-22 spec §3.7). Its currency is the investment's, kept beside it, since no movement
//! changes the currency.

use std::fmt;

use barras_kernel::Money;
use rust_decimal::Decimal;
use thiserror::Error;

/// The money a movement carries, at two places: a dividend, a deposit, a withdrawal or interest; or
/// that of a transaction.
/// It is over 0, since the kind says which way the money goes.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Amount(Decimal);

/// What an investment is worth, at two places: 0 or more.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Value(Decimal);

/// A person's money is personal data, as an account's `Balance` is: no log shows it.
impl fmt::Debug for Amount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Amount(******)")
    }
}

/// Hidden as `Amount`'s is.
impl fmt::Debug for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Value(******)")
    }
}

/// Why a number is not an amount or a value. It names the rule broken, never the number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum AmountError {
    #[error("an amount has at most 18 integer digits and 2 decimal places")]
    NotAnAmount,
    #[error("an amount is over 0")]
    NotPositive,
    #[error("an investment's value is 0 or more")]
    Negative,
}

impl Amount {
    /// Keeps the amount at two places. One with more places or more than 18 integer digits, or
    /// not over 0, is refused, never rounded.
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

impl Value {
    pub const ZERO: Self = Self(Decimal::from_parts(0, 0, 0, false, 2));

    /// Keeps the value at two places. One with more places or more than 18 integer digits, or
    /// below 0, is refused, never rounded.
    pub fn new(amount: Decimal) -> Result<Self, AmountError> {
        let amount = Money::checked_amount(amount).map_err(|_| AmountError::NotAnAmount)?;
        if amount.is_sign_negative() {
            return Err(AmountError::Negative);
        }
        Ok(Self(amount))
    }

    pub fn amount(self) -> Decimal {
        self.0
    }
}

/// What a movement moves is worth its amount.
impl From<Amount> for Value {
    fn from(amount: Amount) -> Self {
        Self(amount.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decimal(text: &str) -> Decimal {
        Decimal::from_str_exact(text).unwrap()
    }

    #[test]
    fn an_amount_is_over_0_and_a_value_is_0_or_more() {
        assert_eq!(
            Amount::new(decimal("0.01")).unwrap().amount(),
            decimal("0.01")
        );
        assert_eq!(Amount::new(decimal("0")), Err(AmountError::NotPositive));
        assert_eq!(Amount::new(decimal("-0.01")), Err(AmountError::NotPositive));
        assert_eq!(Value::new(decimal("0")).unwrap(), Value::ZERO);
        assert_eq!(Value::new(decimal("-0.01")), Err(AmountError::Negative));
    }

    #[test]
    fn both_are_kept_at_two_places() {
        assert_eq!(
            Amount::new(decimal("5")).unwrap().amount().to_string(),
            "5.00"
        );
        assert_eq!(
            Value::new(decimal("5.1")).unwrap().amount().to_string(),
            "5.10"
        );
        assert_eq!(Value::ZERO.amount().to_string(), "0.00");
    }

    #[test]
    fn a_zero_with_a_minus_sign_is_the_value_0() {
        let mut zero = Decimal::ZERO;
        zero.set_sign_negative(true);
        assert_eq!(Value::new(zero).unwrap().amount().to_string(), "0.00");
    }

    #[test]
    fn both_take_18_integer_digits_and_refuse_a_19th_or_a_third_decimal() {
        let largest = decimal("999999999999999999.99");
        assert_eq!(Amount::new(largest).unwrap().amount(), largest);
        assert_eq!(Value::new(largest).unwrap().amount(), largest);
        for refused in ["1000000000000000000", "0.001"] {
            let refused = decimal(refused);
            assert_eq!(Amount::new(refused), Err(AmountError::NotAnAmount));
            assert_eq!(Value::new(refused), Err(AmountError::NotAnAmount));
        }
    }

    #[test]
    fn debug_hides_the_money() {
        let money = decimal("1234.56");
        assert_eq!(
            format!("{:?}", Amount::new(money).unwrap()),
            "Amount(******)"
        );
        assert_eq!(format!("{:?}", Value::new(money).unwrap()), "Value(******)");
    }
}
