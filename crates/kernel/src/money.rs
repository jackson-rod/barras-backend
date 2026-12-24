//! An amount of money with its currency.

use rust_decimal::{Decimal, RoundingStrategy};

use crate::currency::Currency;
use crate::error::KernelError;

// The size of the Postgres column `numeric(20,2)`.
const DECIMAL_PLACES: u32 = 2;
const MAX_INTEGER_DIGITS: u32 = 18;
/// Every amount is below this in absolute value: the largest is one cent under it.
const LIMIT: i64 = 10_i64.pow(MAX_INTEGER_DIGITS);

/// An amount with its currency, sized as the Postgres column `numeric(20,2)`: at most 18
/// integer digits, always at two decimal places. It may be negative: a loss, a change.
///
/// The amount prints as a plain decimal with two places (`"1234.50"`), which is its wire
/// form. There is no multiplication, division or conversion here, so nothing here rounds:
/// whoever computes an amount rounds it with `round_money`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Money {
    amount: Decimal,
    currency: Currency,
}

impl Money {
    /// Keeps the amount at two decimal places. An amount with more than two, or with more
    /// than 18 integer digits, is refused, never rounded.
    pub fn new(amount: Decimal, currency: Currency) -> Result<Self, KernelError> {
        Ok(Self {
            amount: Self::checked_amount(amount)?,
            currency,
        })
    }

    /// The amount alone, by the rule of `new`: for an amount kept apart from its currency, as an
    /// account's balance is, whose currency never changes while the balance does.
    pub fn checked_amount(amount: Decimal) -> Result<Decimal, KernelError> {
        if amount.scale() > DECIMAL_PLACES || !fits(amount) {
            return Err(KernelError::InvalidAmount);
        }
        Ok(at_two_places(amount))
    }

    /// Reads the wire form of `parse_amount`, then the currency.
    pub fn parse(amount: &str, currency: &str) -> Result<Self, KernelError> {
        Self::new(Self::parse_amount(amount)?, Currency::new(currency)?)
    }

    /// Reads the wire form of an amount alone: an optional `-`, 1 to 18 digits, then optionally
    /// `.` and 1 or 2 digits. It keeps the amount at two places, as `parse` does. A request that
    /// sends the amount and its currency as two fields reads each on its own, so that it can name
    /// both when both are wrong.
    pub fn parse_amount(amount: &str) -> Result<Decimal, KernelError> {
        if !is_wire_form(amount) {
            return Err(KernelError::InvalidAmount);
        }
        let amount = Decimal::from_str_exact(amount).map_err(|_| KernelError::InvalidAmount)?;
        // The wire form has at most 18 integer digits, so the amount fits.
        Ok(at_two_places(amount))
    }

    pub fn zero(currency: Currency) -> Self {
        Self::normalised(Decimal::ZERO, currency)
    }

    pub fn amount(&self) -> Decimal {
        self.amount
    }

    pub fn currency(&self) -> Currency {
        self.currency
    }

    pub fn is_negative(&self) -> bool {
        self.amount.is_sign_negative()
    }

    /// Fails with `CurrencyMismatch` on two currencies, and with `AmountOverflow` when
    /// the sum leaves the range.
    pub fn checked_add(self, other: Self) -> Result<Self, KernelError> {
        self.combine(other, Decimal::checked_add)
    }

    /// Fails with `CurrencyMismatch` on two currencies, and with `AmountOverflow` when
    /// the difference leaves the range.
    pub fn checked_sub(self, other: Self) -> Result<Self, KernelError> {
        self.combine(other, Decimal::checked_sub)
    }

    fn combine(
        self,
        other: Self,
        operation: fn(Decimal, Decimal) -> Option<Decimal>,
    ) -> Result<Self, KernelError> {
        if self.currency != other.currency {
            return Err(KernelError::CurrencyMismatch {
                left: self.currency,
                right: other.currency,
            });
        }
        let amount = operation(self.amount, other.amount)
            .filter(|amount| fits(*amount))
            .ok_or(KernelError::AmountOverflow)?;
        Ok(Self::normalised(amount, self.currency))
    }

    /// For an amount already known to fit.
    fn normalised(amount: Decimal, currency: Currency) -> Self {
        Self {
            amount: at_two_places(amount),
            currency,
        }
    }
}

fn fits(amount: Decimal) -> bool {
    amount.abs() < Decimal::from(LIMIT)
}

/// For an amount already known to fit.
pub(crate) fn at_two_places(mut amount: Decimal) -> Decimal {
    amount.rescale(DECIMAL_PLACES);
    // `Decimal` keeps the sign of a zero, and "-0.00" must never reach the wire.
    if amount.is_zero() {
        amount.set_sign_positive(true);
    }
    amount
}

/// Rounds an amount to two decimals, half away from zero: the one rounding of money (BAR-22
/// spec §3.8), the same as Postgres's `round(numeric, 2)`, so that a figure is the same cent
/// whether Rust or SQL rounds it. An amount with fewer decimals comes back as it is.
pub fn round_money(value: Decimal) -> Decimal {
    value.round_dp_with_strategy(DECIMAL_PLACES, RoundingStrategy::MidpointAwayFromZero)
}

// `Decimal`'s own parser also reads a leading `+`, underscores and any number of digits,
// so the form is checked here and only the digits are left to it.
fn is_wire_form(text: &str) -> bool {
    let unsigned = text.strip_prefix('-').unwrap_or(text);
    let (integer, fraction) = match unsigned.split_once('.') {
        Some((integer, fraction)) => (integer, Some(fraction)),
        None => (unsigned, None),
    };
    is_digits(integer, MAX_INTEGER_DIGITS)
        && fraction.is_none_or(|fraction| is_digits(fraction, DECIMAL_PLACES))
}

/// From 1 to `max` ASCII digits, and nothing else.
fn is_digits(text: &str, max: u32) -> bool {
    (1..=max as usize).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AppError;

    const LARGEST: &str = "999999999999999999.99";

    /// Each text in the wire form, and the amount it is kept as.
    const WIRE_FORMS: [(&str, &str); 12] = [
        ("0", "0.00"),
        ("-0", "0.00"),
        ("-0.00", "0.00"),
        ("7", "7.00"),
        ("007", "7.00"),
        ("1234.5", "1234.50"),
        ("1234.56", "1234.56"),
        ("-1234.56", "-1234.56"),
        ("0.01", "0.01"),
        ("-0.5", "-0.50"),
        (LARGEST, LARGEST),
        ("-999999999999999999.99", "-999999999999999999.99"),
    ];

    const NOT_WIRE_FORMS: [&str; 26] = [
        "",
        "-",
        "+1",
        " 1",
        "1 ",
        "1e3",
        "1E3",
        "1.5e2",
        "1.",
        ".5",
        "-.5",
        "1.234",
        "1.2.3",
        "1.-5",
        "1,5",
        "--1",
        "1-",
        "1_000",
        "١٢٣",
        "NaN",
        "abc",
        "0x10",
        "1234567890123456789",
        "1234567890123456789.00",
        // 19 digits whose value is in range: the count is the rule, not the size.
        "0123456789012345678",
        "0000000000000000000",
    ];

    fn cop(amount: &str) -> Money {
        Money::parse(amount, "COP").unwrap()
    }

    #[test]
    fn parse_reads_the_wire_form_and_keeps_two_places() {
        for (text, printed) in WIRE_FORMS {
            let money = Money::parse(text, "USD").unwrap();
            assert_eq!(money.amount().to_string(), printed, "{text:?}");
            assert_eq!(money.amount().scale(), 2, "{text:?}");
            assert_eq!(money.currency(), Currency::USD);
        }
    }

    #[test]
    fn parse_refuses_what_is_not_the_wire_form() {
        for text in NOT_WIRE_FORMS {
            let error = Money::parse(text, "COP").unwrap_err();
            assert_eq!(error.code(), "INVALID_AMOUNT", "{text:?}");
        }
    }

    #[test]
    fn parse_refuses_a_currency_that_is_not_one() {
        let error = Money::parse("1.00", "cop").unwrap_err();
        assert_eq!(error.code(), "INVALID_CURRENCY");
    }

    #[test]
    fn parse_names_the_amount_before_the_currency() {
        let error = Money::parse("1.234", "cop").unwrap_err();
        assert_eq!(error.code(), "INVALID_AMOUNT");
    }

    #[test]
    fn parse_amount_reads_the_wire_form_at_two_places_as_parse_does() {
        for (text, printed) in WIRE_FORMS {
            let amount = Money::parse_amount(text).unwrap();
            assert_eq!(amount.to_string(), printed, "{text:?}");
            assert_eq!(amount, Money::parse(text, "VES").unwrap().amount());
        }
    }

    #[test]
    fn parse_amount_refuses_what_parse_refuses() {
        for text in NOT_WIRE_FORMS {
            let error = Money::parse_amount(text).unwrap_err();
            assert_eq!(error.code(), "INVALID_AMOUNT", "{text:?}");
        }
    }

    #[test]
    fn the_refusal_does_not_repeat_the_input() {
        let message = Money::parse("987654.321", "COP").unwrap_err().to_string();
        assert!(!message.contains("987654"), "{message}");
    }

    #[test]
    fn new_normalises_the_amount_to_two_places() {
        for (amount, printed) in [
            (Decimal::new(5, 0), "5.00"),
            (Decimal::new(15, 1), "1.50"),
            (Decimal::new(-1234, 2), "-12.34"),
        ] {
            let money = Money::new(amount, Currency::COP).unwrap();
            assert_eq!(money.amount().to_string(), printed);
            assert_eq!(money.currency(), Currency::COP);
        }
    }

    #[test]
    fn new_refuses_a_scale_above_two() {
        for amount in [Decimal::new(1, 3), Decimal::new(1500, 3)] {
            let error = Money::new(amount, Currency::COP).unwrap_err();
            assert_eq!(error.code(), "INVALID_AMOUNT", "{amount}");
        }
    }

    #[test]
    fn new_refuses_more_than_eighteen_integer_digits() {
        let ten_to_the_18 = Decimal::new(1_000_000_000_000_000_000, 0);
        for amount in [ten_to_the_18, -ten_to_the_18, Decimal::MAX, Decimal::MIN] {
            let error = Money::new(amount, Currency::COP).unwrap_err();
            assert_eq!(error.code(), "INVALID_AMOUNT", "{amount}");
        }
        let largest = ten_to_the_18 - Decimal::new(1, 2);
        assert_eq!(Money::new(largest, Currency::COP).unwrap(), cop(LARGEST));
    }

    #[test]
    fn checked_amount_keeps_the_amount_at_two_places_as_new_does() {
        for (amount, printed) in [
            (Decimal::new(15, 1), "1.50"),
            (Decimal::new(-1234, 2), "-12.34"),
            (-Decimal::new(0, 2), "0.00"),
        ] {
            let kept = Money::checked_amount(amount).unwrap();
            assert_eq!(kept.to_string(), printed, "{amount}");
        }
        for amount in [Decimal::new(1, 3), Decimal::MAX] {
            let error = Money::checked_amount(amount).unwrap_err();
            assert_eq!(error.code(), "INVALID_AMOUNT", "{amount}");
        }
    }

    #[test]
    fn round_money_rounds_to_two_decimals_and_a_tie_away_from_zero() {
        for (value, rounded) in [
            // The digit before each tie is even, so that rounding half to even would fail.
            ("2.345", "2.35"),
            ("-2.345", "-2.35"),
            ("0.005", "0.01"),
            ("-0.005", "-0.01"),
            ("-0.001", "0.00"),
            ("2.3449999999", "2.34"),
            ("-2.3449999999", "-2.34"),
            ("2.34", "2.34"),
            ("-2.30", "-2.30"),
            ("1.2450000000000000000000000000", "1.25"),
            ("1.2449999999999999999999999999", "1.24"),
            ("-1.2450000000000000000000000001", "-1.25"),
        ] {
            let value = Decimal::from_str_exact(value).unwrap();
            assert_eq!(round_money(value).to_string(), rounded, "{value}");
        }
    }

    #[test]
    fn zero_is_zero_at_two_places_in_its_currency() {
        let zero = Money::zero(Currency::USD);
        assert_eq!(zero.amount().to_string(), "0.00");
        assert_eq!(zero.currency(), Currency::USD);
        assert!(!zero.is_negative());
    }

    #[test]
    fn only_an_amount_below_zero_is_negative() {
        assert!(cop("-0.01").is_negative());
        assert!(!cop("0.01").is_negative());
        assert!(!cop("0").is_negative());
    }

    #[test]
    fn a_zero_never_carries_a_minus_sign() {
        let negative_zero = -Decimal::ZERO;
        assert_eq!(negative_zero.to_string(), "-0");
        let zeros = [
            cop("-0"),
            cop("-0.00"),
            Money::new(negative_zero, Currency::COP).unwrap(),
            cop("-1.00").checked_add(cop("1.00")).unwrap(),
            cop("-1.00").checked_sub(cop("-1.00")).unwrap(),
        ];
        for zero in zeros {
            assert_eq!(zero.amount().to_string(), "0.00");
            assert!(!zero.is_negative());
            assert_eq!(zero, Money::zero(Currency::COP));
        }
    }

    #[test]
    fn amounts_are_equal_when_value_and_currency_are() {
        assert_eq!(cop("1.5"), cop("1.50"));
        assert_ne!(cop("1.50"), cop("1.51"));
        assert_ne!(cop("1.50"), Money::parse("1.50", "USD").unwrap());
    }

    #[test]
    fn adding_and_subtracting_keep_the_currency_and_the_two_places() {
        let sum = cop("1.50").checked_add(cop("2.25")).unwrap();
        assert_eq!(sum, cop("3.75"));
        let difference = cop("1.50").checked_sub(cop("2.25")).unwrap();
        assert_eq!(difference, cop("-0.75"));
        assert!(difference.is_negative());
        assert_eq!(difference.amount().scale(), 2);
    }

    #[test]
    fn arithmetic_on_two_currencies_is_a_mismatch() {
        let pesos = cop("1.00");
        let dollars = Money::parse("1.00", "USD").unwrap();
        for result in [pesos.checked_add(dollars), pesos.checked_sub(dollars)] {
            let error = result.unwrap_err();
            assert_eq!(error.code(), "CURRENCY_MISMATCH");
            assert_eq!(
                error,
                KernelError::CurrencyMismatch {
                    left: Currency::COP,
                    right: Currency::USD,
                }
            );
        }
    }

    #[test]
    fn a_result_outside_the_range_is_an_overflow() {
        let largest = cop(LARGEST);
        let smallest = cop("-999999999999999999.99");
        let cent = cop("0.01");
        for result in [
            largest.checked_add(cent),
            smallest.checked_sub(cent),
            largest.checked_add(largest),
            smallest.checked_sub(largest),
        ] {
            assert_eq!(result.unwrap_err().code(), "AMOUNT_OVERFLOW");
        }
        assert_eq!(
            largest.checked_sub(cent).unwrap(),
            cop("999999999999999999.98")
        );
        assert_eq!(largest.checked_add(smallest).unwrap(), cop("0"));
    }
}
