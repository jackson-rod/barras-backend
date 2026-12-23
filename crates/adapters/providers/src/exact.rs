//! `exact`: a number of a document, read from its text into a decimal, never through a float
//! (ADR-0008).

use rust_decimal::Decimal;

/// The decimal that `text`, a JSON value, writes; none when it is not a number, or when it has
/// more digits than a decimal holds. `from_scientific` rounds a mantissa of too many digits, so
/// the mantissa is read exactly first.
pub(crate) fn exact(text: &str) -> Option<Decimal> {
    match text.split_once(['e', 'E']) {
        None => Decimal::from_str_exact(text).ok(),
        Some((mantissa, _)) => {
            Decimal::from_str_exact(mantissa).ok()?;
            Decimal::from_scientific(text).ok()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decimal(text: &str) -> Decimal {
        Decimal::from_str_exact(text).unwrap()
    }

    #[test]
    fn a_number_is_read_exactly_with_or_without_an_exponent() {
        for (text, read) in [
            ("0.93337", "0.93337"),
            ("1e-5", "0.00001"),
            ("1.5E3", "1500"),
            ("2.5e+2", "250"),
            ("-0.0", "0"),
            ("940.7704", "940.7704"),
        ] {
            assert_eq!(exact(text), Some(decimal(read)), "{text}");
        }
    }

    #[test]
    fn a_value_that_is_not_a_number_or_has_more_digits_than_a_decimal_holds_is_refused() {
        for text in [
            r#""0.93337""#,
            r#""1e5""#,
            "true",
            "null",
            "[1]",
            // 29 decimals, and a mantissa past 2^96: a decimal would round either.
            "0.12345678901234567890123456789",
            "9.9999999999999999999999999999e2",
            "1e-29",
            "1e29",
        ] {
            assert_eq!(exact(text), None, "{text}");
        }
    }
}
