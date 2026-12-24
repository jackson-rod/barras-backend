//! The amounts of capital as a `Figure`, the kernel's sum of money, wider than any one of them
//! (BAR-26 plan R1).

pub use barras_kernel::{Figure, FigureTooLarge};

use super::amount::Value;
use super::balance::Balance;

impl From<Value> for Figure {
    fn from(value: Value) -> Self {
        Self::of_amount(value.amount())
    }
}

impl From<Balance> for Figure {
    fn from(balance: Balance) -> Self {
        Self::of_amount(balance.amount())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use rust_decimal::Decimal;

    use super::*;

    /// The largest figure: one hundredth more has no thousandths in 96 bits.
    pub(crate) const LARGEST: &str = "79228162514264337593543950.33";

    /// A figure written as the wire writes it.
    pub(crate) fn figure(text: &str) -> Figure {
        let hundredths = Decimal::from_str_exact(text).unwrap();
        assert_eq!(hundredths.scale(), 2, "{text}");
        Figure::of_sum(hundredths).unwrap()
    }

    #[test]
    fn a_value_and_a_balance_are_figures_as_they_are() {
        let money = Decimal::from_str_exact("999999999999999999.99").unwrap();
        let expected = figure("999999999999999999.99");
        assert_eq!(Figure::from(Value::new(money).unwrap()), expected);
        assert_eq!(Figure::from(Balance::new(money).unwrap()), expected);
    }
}
