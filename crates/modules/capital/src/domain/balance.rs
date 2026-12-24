//! `Balance`: the money an account holds, and `EnteredBalance`, what a person writes it to be
//! (BAR-22 spec §3.4; BAR-43 spec §3.3).

use std::fmt;

use barras_kernel::Money;
use rust_decimal::Decimal;
use thiserror::Error;

/// An account's balance: an amount between -10^18 and 10^18, neither included, at two places,
/// sized by `Money`'s rule as the column `numeric(20,2)`. It falls below 0 through the account's
/// transactions alone (ADR-0054). Its currency is the account's, kept beside it, since a change of
/// the balance never changes the currency.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Balance(Decimal);

/// A balance as a person writes it by hand: 0 or more.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct EnteredBalance(Balance);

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
    #[error("a balance written by hand is 0 or more")]
    Negative,
}

impl Balance {
    /// Keeps the amount at two places. One with more places or more than 18 integer digits is
    /// refused, never rounded.
    pub fn new(amount: Decimal) -> Result<Self, BalanceError> {
        let amount = Money::checked_amount(amount).map_err(|_| BalanceError::NotAnAmount)?;
        Ok(Self(amount))
    }

    /// This balance moved by what separates `from` and `to`. Three balances and their sums have at
    /// most 21 digits, which a `Decimal` holds exactly.
    pub fn moved(self, from: Self, to: Self) -> Result<Self, BalanceError> {
        Self::new(self.0 + (to.0 - from.0))
    }

    /// This balance with `net` added, an amount below 0 taking it down.
    pub fn plus(self, net: Decimal) -> Result<Self, BalanceError> {
        Self::new(self.0 + net)
    }

    pub fn amount(self) -> Decimal {
        self.0
    }

    pub fn is_zero(self) -> bool {
        self.0.is_zero()
    }
}

impl EnteredBalance {
    /// Keeps the amount by the rule of `Balance::new`; one below 0 is refused too.
    pub fn new(amount: Decimal) -> Result<Self, BalanceError> {
        let balance = Balance::new(amount)?;
        // `checked_amount` turns a zero's minus sign away, so only an amount below 0 is left.
        if balance.0.is_sign_negative() {
            return Err(BalanceError::Negative);
        }
        Ok(Self(balance))
    }
}

impl From<EnteredBalance> for Balance {
    fn from(entered: EnteredBalance) -> Self {
        entered.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_balance_written_by_hand_is_0_or_more() {
        for cents in [0, 1] {
            let amount = Decimal::new(cents, 2);
            let entered = EnteredBalance::new(amount).unwrap();
            assert_eq!(Balance::from(entered).amount(), amount);
        }
        assert_eq!(
            EnteredBalance::new(Decimal::new(-1, 2)),
            Err(BalanceError::Negative)
        );
        assert_eq!(
            EnteredBalance::new(Decimal::new(1, 3)),
            Err(BalanceError::NotAnAmount)
        );
    }

    #[test]
    fn a_balance_moves_by_a_difference_up_to_its_bounds() {
        let balance = |amount: &str| Balance::new(amount.parse().unwrap()).unwrap();
        let most = balance("999999999999999999.99");
        let least = balance("-999999999999999999.99");
        let zero = balance("0");
        assert_eq!(
            balance("5").moved(balance("-2.5"), balance("1")),
            Ok(balance("8.5"))
        );
        assert_eq!(zero.moved(zero, most), Ok(most));
        assert_eq!(zero.moved(zero, least), Ok(least));
        assert_eq!(most.moved(least, most), Err(BalanceError::NotAnAmount));
        assert_eq!(least.moved(most, least), Err(BalanceError::NotAnAmount));
    }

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
    fn a_balance_below_zero_is_kept_down_to_just_over_minus_10_to_the_18() {
        let cent = Balance::new(Decimal::new(-1, 2)).unwrap();
        assert_eq!(cent.amount().to_string(), "-0.01");
        assert!(!cent.is_zero());
        let minus_ten_to_the_18 = Decimal::new(-1_000_000_000_000_000_000, 0);
        let lowest = minus_ten_to_the_18 + Decimal::new(1, 2);
        assert_eq!(Balance::new(lowest).unwrap().amount(), lowest);
        assert_eq!(
            Balance::new(minus_ten_to_the_18),
            Err(BalanceError::NotAnAmount)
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
