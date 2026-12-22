//! `MarketNumber` and `MarketPrice`: the numbers of a source of prices, within the bounds that
//! `rust_decimal` and the column `numeric(38,18)` both hold exactly (BAR-34 plan R12).

use rust_decimal::Decimal;
use thiserror::Error;

/// The most digits a number has before its point, and the most after it.
const MAX_SIDE: u32 = 18;

/// Every number is under this: 18 digits before the point at most.
pub(super) const LIMIT: i64 = 10_i64.pow(18);

/// The most digits a number has from its first that is not 0 to its last: `Decimal` holds any
/// 28, and only some numbers of 29.
const MAX_SIGNIFICANT: u32 = 28;

/// A volume, or a figure of 24 hours: 0 or more.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MarketNumber(Decimal);

/// What a unit traded at: over 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MarketPrice(MarketNumber);

/// Why a text or a number is refused. It names the rule broken, never the input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum MarketNumberError {
    #[error("a market number is digits alone, with at most one point between them")]
    NotADecimal,
    #[error("a market number is under 10^18 and has at most 18 decimals")]
    OutOfBounds,
    #[error("a market number has at most 28 significant digits")]
    TooManyDigits,
    #[error("a market number is 0 or more")]
    Negative,
    #[error("a price is over 0")]
    Zero,
}

impl MarketNumber {
    /// Reads digits, then optionally a point and more digits. The zeros a source writes after the
    /// last decimal are dropped, and count for nothing.
    pub fn parse(text: &str) -> Result<Self, MarketNumberError> {
        // `Decimal`'s own parse takes forms no source should send, such as `+5` and `1_000`.
        let (whole, fraction) = text.split_once('.').unwrap_or((text, "0"));
        if !is_digits(whole) || !is_digits(fraction) {
            return Err(MarketNumberError::NotADecimal);
        }
        let (whole, fraction) = (
            whole.trim_start_matches('0'),
            fraction.trim_end_matches('0'),
        );
        if whole.len() > MAX_SIDE as usize || fraction.len() > MAX_SIDE as usize {
            return Err(MarketNumberError::OutOfBounds);
        }
        // 36 digits at most are left, so what `Decimal` cannot hold has more than 28 of them.
        let number = Decimal::from_str_exact(&format!("0{whole}.{fraction}"))
            .map_err(|_| MarketNumberError::TooManyDigits)?;
        Self::new(number)
    }

    /// Keeps the number with no zeros after its last decimal. One past a bound is refused, never
    /// rounded.
    pub fn new(number: Decimal) -> Result<Self, MarketNumberError> {
        let number = number.normalize();
        if number < Decimal::ZERO {
            return Err(MarketNumberError::Negative);
        }
        if number >= Decimal::from(LIMIT) || number.scale() > MAX_SIDE {
            return Err(MarketNumberError::OutOfBounds);
        }
        if number.mantissa() >= 10_i128.pow(MAX_SIGNIFICANT) {
            return Err(MarketNumberError::TooManyDigits);
        }
        Ok(Self(number))
    }

    pub fn decimal(self) -> Decimal {
        self.0
    }
}

impl MarketPrice {
    /// Reads the text as `MarketNumber::parse` does.
    pub fn parse(text: &str) -> Result<Self, MarketNumberError> {
        Self::over_zero(MarketNumber::parse(text)?)
    }

    /// Keeps the number as `MarketNumber::new` does.
    pub fn new(number: Decimal) -> Result<Self, MarketNumberError> {
        Self::over_zero(MarketNumber::new(number)?)
    }

    pub fn decimal(self) -> Decimal {
        self.0.decimal()
    }

    fn over_zero(number: MarketNumber) -> Result<Self, MarketNumberError> {
        if number.0.is_zero() {
            return Err(MarketNumberError::Zero);
        }
        Ok(Self(number))
    }
}

/// A price is a market number too, as the high of 24 hours that a trade widens.
impl From<MarketPrice> for MarketNumber {
    fn from(price: MarketPrice) -> Self {
        price.0
    }
}

fn is_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 18 digits, the most one side of the point takes.
    const NINES: &str = "999999999999999999";

    fn parsed(text: &str) -> Result<String, MarketNumberError> {
        MarketNumber::parse(text).map(|number| number.decimal().to_string())
    }

    #[test]
    fn a_number_reads_as_written_without_the_zeros_that_say_nothing() {
        let smallest = "0.000000000000000001";
        let padded = format!("{smallest}00000");
        for (text, read) in [
            ("0", "0"),
            ("0.000", "0"),
            ("64250.10000000", "64250.1"),
            ("0064250", "64250"),
            ("100", "100"),
            (NINES, NINES),
            (smallest, smallest),
            (padded.as_str(), smallest),
        ] {
            assert_eq!(parsed(text), Ok(read.to_owned()), "{text}");
        }
    }

    #[test]
    fn a_text_of_another_shape_is_not_a_decimal() {
        for text in [
            "", ".", "5.", ".5", "+5", "-5", "1_000", "1e5", " 1", "1.2.3", "NaN", "٣",
        ] {
            assert_eq!(parsed(text), Err(MarketNumberError::NotADecimal), "{text}");
        }
    }

    #[test]
    fn a_number_of_19_digits_on_a_side_is_out_of_bounds() {
        let too_large = "1000000000000000000";
        let too_fine = "0.0000000000000000001";
        for text in [
            too_large,
            too_fine,
            "99999999999999999999999999999999999999999",
        ] {
            assert_eq!(parsed(text), Err(MarketNumberError::OutOfBounds), "{text}");
        }
        for number in [Decimal::from(LIMIT), Decimal::new(1, 19), Decimal::MAX] {
            assert_eq!(
                MarketNumber::new(number),
                Err(MarketNumberError::OutOfBounds)
            );
        }
    }

    #[test]
    fn a_number_has_at_most_28_significant_digits() {
        let longest = format!("{NINES}.{}", "9".repeat(10));
        assert_eq!(parsed(&longest), Ok(longest.clone()));
        // `Decimal` holds the first, of 29 digits, and not the second.
        for text in [
            "100000000000000000.00000000001",
            &format!("{NINES}.{NINES}"),
        ] {
            assert_eq!(
                parsed(text),
                Err(MarketNumberError::TooManyDigits),
                "{text}"
            );
        }
    }

    #[test]
    fn a_number_below_zero_is_refused_and_zero_has_no_sign() {
        assert_eq!(
            MarketNumber::new(Decimal::new(-1, 18)),
            Err(MarketNumberError::Negative)
        );
        let mut zero = Decimal::ZERO;
        zero.set_sign_negative(true);
        let read = MarketNumber::new(zero).map(|number| number.decimal().to_string());
        assert_eq!(read, Ok("0".to_owned()));
    }

    #[test]
    fn a_price_is_over_zero_and_keeps_the_bounds_of_a_number() {
        let price = MarketPrice::parse("0.50").unwrap();
        assert_eq!(price.decimal().to_string(), "0.5");
        assert_eq!(MarketPrice::new(Decimal::new(5, 1)), Ok(price));
        assert_eq!(
            MarketNumber::from(price),
            MarketNumber::parse("0.5").unwrap()
        );
        assert_eq!(MarketPrice::parse("0.0"), Err(MarketNumberError::Zero));
        assert_eq!(
            MarketPrice::new(Decimal::ZERO),
            Err(MarketNumberError::Zero)
        );
        assert_eq!(MarketPrice::parse("x"), Err(MarketNumberError::NotADecimal));
        assert_eq!(
            MarketPrice::new(Decimal::MAX),
            Err(MarketNumberError::OutOfBounds)
        );
    }
}
