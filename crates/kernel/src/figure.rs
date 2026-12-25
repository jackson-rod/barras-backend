//! `Figure`: a sum of money as Home, a month and a budget show it, wider than any one amount (BAR-26
//! plan R1).

use std::fmt;

use rust_decimal::Decimal;
use thiserror::Error;

use crate::money::{at_two_places, round_money};

/// The decimals of a figure.
const PLACES: u32 = 2;

/// The thousandths in a hundredth.
const THOUSANDTHS: i128 = 10;

/// A sum of money at two places, below 0 when it is a change. One holding is under 10^18 and a
/// person may have a hundred of them, so a total in pesos passes what `Money` takes. A figure
/// holds up to about 7.9 × 10^25: the most a `Decimal` holds with the third decimal, the one
/// that says how to round.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Figure(Decimal);

/// A person's money is personal data: no log shows it.
impl fmt::Debug for Figure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Figure(******)")
    }
}

/// A sum that no `Figure` holds. It never says which.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("a figure passes what is computed exactly")]
pub struct FigureTooLarge;

impl Figure {
    pub const ZERO: Self = Self(Decimal::from_parts(0, 0, 0, false, 2));

    /// Rounds a number of thousandths to two places, by the one rounding of money.
    pub fn from_thousandths(thousandths: i128) -> Result<Self, FigureTooLarge> {
        let exact =
            Decimal::try_from_i128_with_scale(thousandths, 3).map_err(|_| FigureTooLarge)?;
        let rounded = round_money(exact);
        // `Decimal` keeps the sign of a zero, and "-0.00" must never reach the wire.
        Ok(if rounded.is_zero() {
            Self::ZERO
        } else {
            Self(rounded)
        })
    }

    /// One amount of money, which `Money`'s rule keeps under 10^18. That rule keeps two places too;
    /// of any other scale it counts alike, since `thousandths` reads the digits, and one of more
    /// places has the one rounding.
    pub fn of_amount(amount: Decimal) -> Self {
        Self(at_two_places(round_money(amount)))
    }

    /// A sum of stored amounts, which may pass what one amount holds. One of more than two places,
    /// which no such sum has, is refused, never rounded.
    pub fn of_sum(sum: Decimal) -> Result<Self, FigureTooLarge> {
        let missing = PLACES.checked_sub(sum.scale()).ok_or(FigureTooLarge)?;
        let hundredths = sum.mantissa().checked_mul(10_i128.pow(missing));
        hundredths
            .and_then(|hundredths| hundredths.checked_mul(THOUSANDTHS))
            .ok_or(FigureTooLarge)
            .and_then(Self::from_thousandths)
    }

    /// The figure as `from_thousandths` takes it.
    pub fn thousandths(self) -> i128 {
        // Always at two places, so its digits are its hundredths.
        self.0.mantissa() * THOUSANDTHS
    }

    pub fn checked_add(self, other: Self) -> Result<Self, FigureTooLarge> {
        Self::from_thousandths(self.thousandths() + other.thousandths())
    }

    pub fn checked_sub(self, other: Self) -> Result<Self, FigureTooLarge> {
        Self::from_thousandths(self.thousandths() - other.thousandths())
    }

    pub fn amount(self) -> Decimal {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The largest figure: one hundredth more has no thousandths in 96 bits.
    const LARGEST: &str = "79228162514264337593543950.33";

    /// A figure written as the wire writes it.
    fn figure(text: &str) -> Figure {
        let hundredths = Decimal::from_str_exact(text).unwrap();
        assert_eq!(hundredths.scale(), 2, "{text}");
        Figure::from_thousandths(hundredths.mantissa() * THOUSANDTHS).unwrap()
    }

    fn rounded(thousandths: i128) -> String {
        Figure::from_thousandths(thousandths)
            .unwrap()
            .amount()
            .to_string()
    }

    #[test]
    fn an_amount_counts_alike_whatever_its_scale() {
        for (amount, hundredths) in [("5", 500), ("5.0", 500), ("5.00", 500), ("-0.5", -50)] {
            let figure = Figure::of_amount(Decimal::from_str_exact(amount).unwrap());
            assert_eq!(figure.thousandths(), hundredths * THOUSANDTHS, "{amount}");
            assert_eq!(figure.amount().scale(), PLACES, "{amount}");
        }
        // Past two places, which no amount of money has, by the one rounding.
        let tie = Figure::of_amount(Decimal::new(5_005, 3));
        assert_eq!(tie, figure("5.01"));
    }

    #[test]
    fn a_tie_rounds_away_from_zero_and_less_than_one_does_not() {
        assert_eq!(rounded(1_005), "1.01");
        assert_eq!(rounded(1_004), "1.00");
        assert_eq!(rounded(-1_005), "-1.01");
        assert_eq!(rounded(-1_004), "-1.00");
    }

    #[test]
    fn what_rounds_to_0_has_no_sign() {
        assert_eq!(rounded(-1), "0.00");
        assert_eq!(rounded(0), "0.00");
        assert_eq!(Figure::ZERO.amount().to_string(), "0.00");
    }

    #[test]
    fn the_largest_figure_is_held_and_one_hundredth_more_is_not() {
        let largest = figure(LARGEST);
        assert_eq!(largest.amount().to_string(), LARGEST);
        assert_eq!(
            largest.checked_sub(figure("0.01")).unwrap().amount(),
            Decimal::from_str_exact("79228162514264337593543950.32").unwrap()
        );
        assert_eq!(largest.checked_add(figure("0.01")), Err(FigureTooLarge));

        let lowest = Figure::ZERO.checked_sub(largest).unwrap();
        assert_eq!(lowest.checked_sub(figure("0.01")), Err(FigureTooLarge));
    }

    #[test]
    fn a_sum_and_a_difference_are_exact_to_the_cent() {
        let (one, other) = (figure("1234567890123456789012.34"), figure("0.66"));
        assert_eq!(
            one.checked_add(other),
            Ok(figure("1234567890123456789013.00"))
        );
        assert_eq!(
            other.checked_sub(one),
            Ok(figure("-1234567890123456789011.68"))
        );
    }

    #[test]
    fn a_sum_of_amounts_is_a_figure_past_what_one_amount_holds() {
        let sum = |text: &str| Figure::of_sum(Decimal::from_str_exact(text).unwrap());
        for (text, expected) in [
            ("3", "3.00"),
            ("2.5", "2.50"),
            ("1999999999999999999.98", "1999999999999999999.98"),
            (LARGEST, LARGEST),
        ] {
            let sum = sum(text).unwrap();
            assert_eq!(sum.amount().to_string(), expected);
        }
        for text in ["0.001", "79228162514264337593543950.34"] {
            assert_eq!(sum(text), Err(FigureTooLarge), "{text}");
        }
    }

    #[test]
    fn debug_hides_the_money() {
        assert_eq!(format!("{:?}", figure("1234.56")), "Figure(******)");
    }
}
