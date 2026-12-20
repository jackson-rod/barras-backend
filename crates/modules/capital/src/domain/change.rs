//! How much a figure or a price moved over a period, and the percent that is (BAR-22 spec §3.10).

use std::fmt;

use rust_decimal::Decimal;

use super::conversion::mul_div;
use super::figure::{Figure, FigureTooLarge};
use super::quantity::UnitPrice;

/// The decimals of a unit price, so that two prices compare as whole numbers.
const PRICE_DECIMALS: u32 = 18;

/// A change over what it started from, times 100: at two places, rounded as money is.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Percent(Figure);

/// It tells how a person's money moves, so it is hidden as a `Figure` is.
impl fmt::Debug for Percent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Percent(******)")
    }
}

impl Percent {
    /// The percent from `then` to `now`, two whole numbers of one unit. `None` when there was
    /// nothing to grow from, or when no number holds it: a fortune grown from a cent (R1).
    fn between(then: i128, now: i128) -> Option<Self> {
        // Less than nothing is no base, and at 0 `mul_div` answers `None` itself.
        let base = u128::try_from(then).ok()?;
        // A hundred for the percent, and a thousand for its thousandths.
        let thousandths = mul_div(now.checked_sub(then)?, 100 * 1_000, base)?;
        Figure::from_thousandths(thousandths).ok().map(Self)
    }

    pub fn decimal(self) -> Decimal {
        self.0.amount()
    }
}

/// How much more or less a figure is than it was: its money, and the percent of what it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Change {
    pub amount: Figure,
    /// `None` when the figure was 0 or less, and when no number holds it.
    pub percent: Option<Percent>,
}

impl Change {
    pub fn between(then: Figure, now: Figure) -> Result<Self, FigureTooLarge> {
        Ok(Self {
            amount: now.checked_sub(then)?,
            percent: Percent::between(then.thousandths(), now.thousandths()),
        })
    }
}

/// How much a unit price moved, in its own currency: a buy or a sale never shows as a gain.
/// `None` when the price was 0.
pub fn of_price(then: UnitPrice, now: UnitPrice) -> Option<Percent> {
    Percent::between(whole(then), whole(now))
}

/// A price as a whole number of its smallest part. It has at most 18 digits on each side of its
/// point, so the number has at most 36.
fn whole(price: UnitPrice) -> i128 {
    let price = price.decimal();
    price.mantissa() * 10_i128.pow(PRICE_DECIMALS - price.scale())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::figure::tests::{LARGEST, figure};

    fn price(text: &str) -> UnitPrice {
        UnitPrice::parse(text).unwrap()
    }

    /// The change between two figures, as the wire writes it.
    fn change(then: &str, now: &str) -> (String, Option<String>) {
        let change = Change::between(figure(then), figure(now)).unwrap();
        (
            change.amount.amount().to_string(),
            change.percent.map(|percent| percent.decimal().to_string()),
        )
    }

    fn written(amount: &str, percent: Option<&str>) -> (String, Option<String>) {
        (amount.to_owned(), percent.map(str::to_owned))
    }

    #[test]
    fn a_change_is_the_difference_and_its_percent() {
        assert_eq!(
            change("74625.00", "75000.00"),
            written("375.00", Some("0.50"))
        );
        assert_eq!(
            change("76200.00", "75000.00"),
            written("-1200.00", Some("-1.57"))
        );
        assert_eq!(change("10.00", "10.00"), written("0.00", Some("0.00")));
        assert_eq!(change("10.00", "0.00"), written("-10.00", Some("-100.00")));
    }

    #[test]
    fn a_percent_rounds_a_tie_away_from_zero_both_ways() {
        // 0.005 % of 2000.00 is 0.10.
        assert_eq!(change("2000.00", "2000.10"), written("0.10", Some("0.01")));
        assert_eq!(
            change("2000.00", "1999.90"),
            written("-0.10", Some("-0.01"))
        );
        // Just under the tie, and what is left has no sign.
        assert_eq!(change("2000.01", "2000.11"), written("0.10", Some("0.00")));
        assert_eq!(change("2000.01", "1999.91"), written("-0.10", Some("0.00")));
    }

    #[test]
    fn there_is_no_percent_of_nothing() {
        assert_eq!(change("0.00", "5.00"), written("5.00", None));
        assert_eq!(change("-1.00", "5.00"), written("6.00", None));
    }

    #[test]
    fn a_percent_no_number_holds_is_none_and_its_amount_stays() {
        assert_eq!(
            change("0.01", LARGEST),
            written("79228162514264337593543950.32", None)
        );
    }

    #[test]
    fn a_change_past_the_largest_figure_is_refused() {
        let largest = figure(LARGEST);
        let lowest = Figure::ZERO.checked_sub(largest).unwrap();
        assert_eq!(Change::between(lowest, largest), Err(FigureTooLarge));
    }

    #[test]
    fn a_price_changes_by_its_percent_alone() {
        let percent = |then, now| {
            of_price(price(then), price(now)).map(|percent| percent.decimal().to_string())
        };
        assert_eq!(percent("95000", "99493.5"), Some("4.73".to_owned()));
        assert_eq!(
            percent("0.00000001", "0.00000002"),
            Some("100.00".to_owned())
        );
        assert_eq!(percent("3", "0"), Some("-100.00".to_owned()));
        assert_eq!(percent("0", "3"), None);
        // The least price there is still has something to grow from.
        assert_eq!(
            percent("0.000000000000000001", "0.000000000000000002"),
            Some("100.00".to_owned())
        );
        // The widest two prices, in both orders.
        let (most, least) = ("999999999999999999", "0.000000000000000001");
        assert_eq!(percent(most, least), Some("-100.00".to_owned()));
        assert_eq!(percent(least, most), None);
    }

    #[test]
    fn debug_hides_the_percent() {
        let percent = of_price(price("1"), price("2")).unwrap();
        assert_eq!(format!("{percent:?}"), "Percent(******)");
    }
}
