//! `MarketChange`: how much a price moved over 24 hours, in percent (BAR-34 plan R2, S2).

use rust_decimal::{Decimal, RoundingStrategy};

use super::market_number::{LIMIT, MarketNumberError, MarketPrice};

/// A signed percent, always at 2 places, its magnitude under 10^18.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MarketChange(Decimal);

impl MarketChange {
    const PLACES: u32 = 2;

    /// The change from `open` to `price`: `(price − open) ÷ open × 100`, rounded once. One that
    /// no change holds is refused.
    pub fn between(open: MarketPrice, price: MarketPrice) -> Result<Self, MarketNumberError> {
        // The division comes last, so that only it can lose digits before the rounding.
        let percent = price
            .decimal()
            .checked_sub(open.decimal())
            .and_then(|moved| moved.checked_mul(Decimal::ONE_HUNDRED))
            .and_then(|moved| moved.checked_div(open.decimal()))
            .ok_or(MarketNumberError::OutOfBounds)?;
        Self::new(percent)
    }

    /// Rounds the percent to 2 places, a tie away from zero. A percent is not money, so
    /// `round_money` is not its rounding.
    pub fn new(percent: Decimal) -> Result<Self, MarketNumberError> {
        // `normalize` takes the sign off a zero, which a small loss rounds to.
        let mut percent = percent
            .round_dp_with_strategy(Self::PLACES, RoundingStrategy::MidpointAwayFromZero)
            .normalize();
        if percent.abs() >= Decimal::from(LIMIT) {
            return Err(MarketNumberError::OutOfBounds);
        }
        percent.rescale(Self::PLACES);
        Ok(Self(percent))
    }

    pub fn decimal(self) -> Decimal {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn between(open: &str, price: &str) -> Result<String, MarketNumberError> {
        let price = MarketPrice::parse(price)?;
        MarketChange::between(MarketPrice::parse(open)?, price)
            .map(|change| change.decimal().to_string())
    }

    #[test]
    fn a_change_is_the_percent_moved_since_the_open_at_two_places() {
        for (open, price, percent) in [
            ("100", "101.5", "1.50"),
            ("200", "150", "-25.00"),
            ("3", "4", "33.33"),
            ("7", "7", "0.00"),
            // Ties, whose digit before is even, so that rounding half to even would fail.
            ("1000", "1000.45", "0.05"),
            ("1000", "999.55", "-0.05"),
            // A loss too small to show has no sign.
            ("100000", "99999", "0.00"),
        ] {
            assert_eq!(
                between(open, price),
                Ok(percent.to_owned()),
                "{open} {price}"
            );
        }
    }

    #[test]
    fn a_change_past_what_a_decimal_holds_is_refused() {
        assert_eq!(
            between("0.000000000000000001", "999999999999999999"),
            Err(MarketNumberError::OutOfBounds)
        );
    }

    #[test]
    fn a_change_is_under_10_to_the_18_on_both_sides() {
        for sign in [1, -1] {
            // 10^18 less one hundredth, then less half of one, which rounds to 10^18.
            let largest = Decimal::from_i128_with_scale(sign * 99_999_999_999_999_999_999, 2);
            assert_eq!(
                MarketChange::new(largest).map(MarketChange::decimal),
                Ok(largest)
            );
            let past = Decimal::from_i128_with_scale(sign * 999_999_999_999_999_999_995, 3);
            assert_eq!(MarketChange::new(past), Err(MarketNumberError::OutOfBounds));
        }
    }
}
