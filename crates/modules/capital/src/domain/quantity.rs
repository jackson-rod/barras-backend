//! `Quantity`, `UnitPrice` and `HeldQuantity`: the decimals of an investment, within the bounds
//! that `rust_decimal` and the column `numeric(38,18)` both hold exactly (BAR-22 spec §3.7,
//! BAR-24 plan S3).

use std::fmt;

use rust_decimal::Decimal;
use thiserror::Error;

/// The most digits a figure has before its point, and the most after it.
const MAX_SIDE: u32 = 18;

/// The most digits a figure has from its first that is not 0 to its last: `Decimal` holds any 28,
/// and only some numbers of 29.
const MAX_SIGNIFICANT: u32 = 28;

/// How much of a thing a movement buys or sells: over 0.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Quantity(Decimal);

/// What one unit costs, in the investment's currency: 0 or more, since a thing can lose all its
/// worth.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct UnitPrice(Decimal);

/// How much of a thing an investment holds: 0 or more, where a movement's `Quantity` is over 0.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct HeldQuantity(Decimal);

/// What a person holds is personal data, as an account's `Balance` is: no log shows it.
impl fmt::Debug for Quantity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Quantity(******)")
    }
}

/// Hidden as `Quantity`'s is: beside the thing's public price, it tells when the person traded.
impl fmt::Debug for UnitPrice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("UnitPrice(******)")
    }
}

/// Hidden as `Quantity`'s is.
impl fmt::Debug for HeldQuantity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("HeldQuantity(******)")
    }
}

/// Why a text or a number is not a quantity or a unit price. It names the rule broken, never the
/// input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum FigureError {
    #[error("a figure is digits alone, with at most one point between them")]
    NotADecimal,
    #[error("a figure has at most 18 digits before its point and 18 after it")]
    OutOfBounds,
    #[error("a figure has at most 28 significant digits")]
    TooManyDigits,
    #[error("a figure is 0 or more")]
    Negative,
    #[error("a movement's quantity is over 0")]
    Zero,
}

impl Quantity {
    /// Reads the wire form: 1 to 18 digits, then optionally a point and 1 to 18 more.
    pub fn parse(text: &str) -> Result<Self, FigureError> {
        Self::new(read(text)?)
    }

    /// Keeps the number with no zeros after its last decimal. One past a bound is refused, never
    /// rounded.
    pub fn new(number: Decimal) -> Result<Self, FigureError> {
        let number = within_bounds(number)?;
        if number.is_zero() {
            return Err(FigureError::Zero);
        }
        Ok(Self(number))
    }

    pub fn decimal(self) -> Decimal {
        self.0
    }
}

impl UnitPrice {
    /// The price of a unit of money in its own currency.
    pub const ONE: Self = Self(Decimal::ONE);

    /// Reads the wire form, as `Quantity::parse` does.
    pub fn parse(text: &str) -> Result<Self, FigureError> {
        Self::new(read(text)?)
    }

    /// Keeps the number as `Quantity::new` does, 0 included.
    pub fn new(number: Decimal) -> Result<Self, FigureError> {
        Ok(Self(within_bounds(number)?))
    }

    pub fn decimal(self) -> Decimal {
        self.0
    }
}

impl HeldQuantity {
    pub const ZERO: Self = Self(Decimal::ZERO);

    /// Keeps the number as `Quantity::new` does, 0 included.
    pub fn new(number: Decimal) -> Result<Self, FigureError> {
        Ok(Self(within_bounds(number)?))
    }

    pub fn decimal(self) -> Decimal {
        self.0
    }

    pub fn is_zero(self) -> bool {
        self.0.is_zero()
    }
}

/// The number a text writes. The text's shape is judged here, since `Decimal`'s own parse takes
/// forms the wire does not, such as `+5` and `1_000`.
fn read(text: &str) -> Result<Decimal, FigureError> {
    let (whole, fraction) = text.split_once('.').unwrap_or((text, "0"));
    for side in [whole, fraction] {
        if side.is_empty() || !side.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(FigureError::NotADecimal);
        }
        if side.len() > MAX_SIDE as usize {
            return Err(FigureError::OutOfBounds);
        }
    }
    // Zeros that say nothing would take the place of digits that do in `Decimal`'s 96 bits.
    let fraction = fraction.trim_end_matches('0');
    // 36 digits at most are left, so what 96 bits cannot hold has more than 28 of them.
    Decimal::from_str_exact(&format!("{whole}.{fraction}")).map_err(|_| FigureError::TooManyDigits)
}

/// The number with no zeros after its last decimal, when it is within the bounds of a figure.
fn within_bounds(number: Decimal) -> Result<Decimal, FigureError> {
    let number = number.normalize();
    if number.is_sign_negative() {
        return Err(FigureError::Negative);
    }
    let (digits, scale) = (number.mantissa(), number.scale());
    if scale > MAX_SIDE || digits / 10_i128.pow(scale) >= 10_i128.pow(MAX_SIDE) {
        return Err(FigureError::OutOfBounds);
    }
    if digits >= 10_i128.pow(MAX_SIGNIFICANT) {
        return Err(FigureError::TooManyDigits);
    }
    Ok(number)
}

/// Whatever a movement moves, a holding may hold.
impl From<Quantity> for HeldQuantity {
    fn from(quantity: Quantity) -> Self {
        Self(quantity.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 18 digits, the most one side of the point takes.
    const NINES: &str = "999999999999999999";

    fn quantity(text: &str) -> Result<String, FigureError> {
        Quantity::parse(text).map(|quantity| quantity.decimal().to_string())
    }

    fn unit_price(text: &str) -> Result<String, FigureError> {
        UnitPrice::parse(text).map(|price| price.decimal().to_string())
    }

    /// Both types read a text by the same bounds, so each text is asked of both.
    fn assert_reads(text: &str, expected: Result<&str, FigureError>) {
        let expected = expected.map(str::to_owned);
        assert_eq!(quantity(text), expected, "{text} as a quantity");
        assert_eq!(unit_price(text), expected, "{text} as a unit price");
    }

    #[test]
    fn eighteen_digits_before_the_point_are_kept_and_a_19th_refused() {
        assert_reads(NINES, Ok(NINES));
        assert_reads("1000000000000000000", Err(FigureError::OutOfBounds));
        assert_reads("0000000000000000001", Err(FigureError::OutOfBounds));
    }

    #[test]
    fn eighteen_decimals_are_kept_and_a_19th_refused() {
        let least = "0.000000000000000001";
        assert_reads(least, Ok(least));
        assert_reads("0.0000000000000000001", Err(FigureError::OutOfBounds));
        // `numeric(38,18)` would keep it whole, but the wire form has no 19th place.
        assert_reads("1.0000000000000000000", Err(FigureError::OutOfBounds));
    }

    #[test]
    fn twenty_eight_significant_digits_are_kept_and_a_29th_refused() {
        for kept in [
            "123456789012345678.1234567891",
            "999999999999999999.9999999999",
            "1234567890.123456789012345678",
        ] {
            assert_reads(kept, Ok(kept));
        }
        for refused in [
            "123456789012345678.12345678912",
            "100000000000000000.00000000001",
            // 29 digits that 96 bits hold all the same, so only the count refuses them.
            "12345678901.234567890123456789",
            "999999999999999999.999999999999999999",
        ] {
            assert_reads(refused, Err(FigureError::TooManyDigits));
        }
    }

    #[test]
    fn the_zeros_after_the_last_decimal_are_dropped_before_the_digits_are_counted() {
        assert_reads("1.50", Ok("1.5"));
        assert_reads("5.000", Ok("5"));
        assert_reads("100", Ok("100"));
        assert_reads(
            "123456789012345678.100000000000000000",
            Ok("123456789012345678.1"),
        );
    }

    #[test]
    fn the_zeros_before_the_first_digit_are_not_significant() {
        assert_reads("000000000000000012.5", Ok("12.5"));
        assert_reads("0.000000001234567891", Ok("0.000000001234567891"));
        // 36 digits written, of which 19 are significant.
        assert_reads(
            "000000000000000001.123456789012345678",
            Ok("1.123456789012345678"),
        );
    }

    #[test]
    fn a_text_that_is_not_digits_with_at_most_one_point_between_is_refused() {
        for text in [
            "", ".", ".5", "5.", "+5", "-5", "1_000", "1,5", "1.2.3", " 5", "5 ", "1e3", "٣",
        ] {
            assert_reads(text, Err(FigureError::NotADecimal));
        }
    }

    #[test]
    fn zero_is_a_unit_price_and_a_held_quantity_but_not_a_movement_s_quantity() {
        for zero in ["0", "0.000000000000000000"] {
            assert_eq!(quantity(zero), Err(FigureError::Zero));
            assert_eq!(unit_price(zero).unwrap(), "0");
        }
        assert_eq!(HeldQuantity::new(Decimal::ZERO), Ok(HeldQuantity::ZERO));
    }

    #[test]
    fn a_unit_of_money_costs_1() {
        assert_eq!(UnitPrice::parse("1"), Ok(UnitPrice::ONE));
    }

    /// What the mapper reads back is held to the same bounds, with no text to count.
    #[test]
    fn a_decimal_past_a_bound_is_refused_by_each_type() {
        for (digits, scale, error) in [
            (10_i128.pow(18), 0, FigureError::OutOfBounds),
            (1, 19, FigureError::OutOfBounds),
            (10_i128.pow(28) + 1, 18, FigureError::TooManyDigits),
            (-1, 0, FigureError::Negative),
        ] {
            let number = Decimal::try_from_i128_with_scale(digits, scale).unwrap();
            assert_eq!(Quantity::new(number), Err(error), "{number}");
            assert_eq!(UnitPrice::new(number), Err(error), "{number}");
            assert_eq!(HeldQuantity::new(number), Err(error), "{number}");
        }
    }

    #[test]
    fn a_decimal_at_a_bound_is_kept_by_each_type() {
        for (digits, scale) in [
            (10_i128.pow(18) - 1, 0),
            (1, 18),
            (10_i128.pow(28) - 1, 10),
            (10_i128.pow(28) - 1, 18),
        ] {
            let number = Decimal::try_from_i128_with_scale(digits, scale).unwrap();
            assert_eq!(Quantity::new(number).unwrap().decimal(), number);
            assert_eq!(UnitPrice::new(number).unwrap().decimal(), number);
            assert_eq!(HeldQuantity::new(number).unwrap().decimal(), number);
        }
    }

    /// As Postgres answers a `numeric(38,18)`: with its 18 places written out.
    #[test]
    fn a_decimal_s_padding_is_dropped() {
        let padded = Decimal::try_from_i128_with_scale(15 * 10_i128.pow(17), 18).unwrap();
        let held = HeldQuantity::new(padded).unwrap();
        assert_eq!(held.decimal().to_string(), "1.5");
    }

    #[test]
    fn a_zero_with_a_minus_sign_is_kept_without_it() {
        let mut zero = Decimal::ZERO;
        zero.set_sign_negative(true);
        assert_eq!(UnitPrice::new(zero).unwrap().decimal().to_string(), "0");
    }

    #[test]
    fn only_a_held_quantity_of_0_is_zero() {
        assert!(HeldQuantity::ZERO.is_zero());
        let least = Decimal::try_from_i128_with_scale(1, 18).unwrap();
        assert!(!HeldQuantity::new(least).unwrap().is_zero());
    }

    #[test]
    fn debug_hides_the_figure() {
        let figure = Decimal::new(125, 1);
        let quantity = Quantity::new(figure).unwrap();
        let price = UnitPrice::new(figure).unwrap();
        let held = HeldQuantity::new(figure).unwrap();
        assert_eq!(
            format!("{quantity:?} {price:?} {held:?}"),
            "Quantity(******) UnitPrice(******) HeldQuantity(******)"
        );
    }
}
