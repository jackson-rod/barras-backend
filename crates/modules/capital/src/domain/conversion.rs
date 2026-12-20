//! The one conversion between currencies, and the exact arithmetic under it and under every percent
//! (ADR-0043; BAR-22 spec §3.8; BAR-26 plan S5).

use barras_kernel::Currency;
use time::Date;

use super::exchange_rate::{ExchangeRate, PesosPerUnit};
use super::figure::{Figure, FigureTooLarge};

/// The rates in force on one Bogotá day, the peso's included: it is worth 1 on every day, and no
/// source says so.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DayRates(Vec<(Currency, PesosPerUnit)>);

impl DayRates {
    /// The rates of `day` among those of several days.
    pub fn of(day: Date, rates: &[ExchangeRate]) -> Self {
        let others = rates
            .iter()
            .filter(|rate| rate.day == day)
            .map(|rate| (rate.currency, rate.pesos));
        Self(
            [(Currency::COP, PesosPerUnit::ONE)]
                .into_iter()
                .chain(others)
                .collect(),
        )
    }

    pub fn has(&self, currency: Currency) -> bool {
        self.pesos_per(currency).is_some()
    }

    fn pesos_per(&self, currency: Currency) -> Option<PesosPerUnit> {
        self.0
            .iter()
            .find(|(rated, _)| *rated == currency)
            .map(|(_, pesos)| *pesos)
    }

    /// What an amount is worth in another currency that day, rounded once, at the end. An amount
    /// shown in its own currency is as it is. `None` when one of the two has no rate.
    pub fn convert(
        &self,
        amount: Figure,
        from: Currency,
        to: Currency,
    ) -> Result<Option<Figure>, FigureTooLarge> {
        if from == to {
            return Ok(Some(amount));
        }
        let (Some(from), Some(to)) = (self.pesos_per(from), self.pesos_per(to)) else {
            return Ok(None);
        };
        mul_div(amount.thousandths(), from.millionths(), to.millionths())
            .ok_or(FigureTooLarge)
            .and_then(Figure::from_thousandths)
            .map(Some)
    }
}

/// `a × b ÷ c`, cut to a whole number towards zero, however large the product: `Decimal`'s own
/// `*` and `/` round in silence past 28 digits. `None` when `c` is 0 or from 2^126 up, or when the
/// answer does not fit.
///
/// Cutting an answer in thousandths never changes how `round_money` rounds it: a tie goes away
/// from zero, so the third decimal decides alone.
pub(super) fn mul_div(a: i128, b: u128, c: u128) -> Option<i128> {
    let whole = i128::try_from(mul_div_unsigned(a.unsigned_abs(), b, c)?).ok()?;
    Some(if a.is_negative() { -whole } else { whole })
}

/// Long multiplication over the bits of `b`, its quotient and remainder by `c` carried along, so
/// that no step holds the product.
fn mul_div_unsigned(a: u128, b: u128, c: u128) -> Option<u128> {
    // Under 2^126, the remainder doubled plus one more part is under 3c, which fits.
    if c == 0 || c >= 1 << 126 {
        return None;
    }
    let (whole, part) = (a / c, a % c);
    let (mut quotient, mut remainder) = (0_u128, 0_u128);
    for bit in (0..u128::BITS - b.leading_zeros()).rev() {
        let set = (b >> bit) & 1;
        remainder = 2 * remainder + set * part;
        quotient = quotient
            .checked_mul(2)?
            .checked_add(set * whole)?
            .checked_add(remainder / c)?;
        remainder %= c;
    }
    Some(quotient)
}

#[cfg(test)]
mod tests {
    use time::macros::date;

    use super::*;
    use crate::domain::exchange_rate::tests::pesos;
    use crate::domain::figure::tests::{LARGEST, figure};

    const TODAY: Date = date!(2026 - 12 - 17);

    fn rates(rates: &[(Currency, &str)]) -> DayRates {
        let rates: Vec<ExchangeRate> = rates
            .iter()
            .map(|(currency, text)| rate_on(TODAY, *currency, text))
            .collect();
        DayRates::of(TODAY, &rates)
    }

    fn rate_on(day: Date, currency: Currency, text: &str) -> ExchangeRate {
        ExchangeRate {
            day,
            currency,
            pesos: pesos(text),
            attributions: Vec::new(),
        }
    }

    #[test]
    fn an_amount_goes_through_the_pesos_of_both_currencies() {
        let rates = rates(&[(Currency::USD, "4000"), (Currency::EUR, "5000")]);
        for (amount, from, to, expected) in [
            ("100.00", Currency::USD, Currency::COP, "400000.00"),
            ("400000.00", Currency::COP, Currency::USD, "100.00"),
            ("100.00", Currency::USD, Currency::EUR, "80.00"),
            ("0.00", Currency::USD, Currency::EUR, "0.00"),
        ] {
            assert_eq!(
                rates.convert(figure(amount), from, to),
                Ok(Some(figure(expected))),
                "{amount} {from:?} in {to:?}"
            );
        }
    }

    #[test]
    fn a_tie_goes_up_and_just_under_it_goes_down() {
        // 1.00 at 1.005 pesos is 1.005, and at 1.004999 is 1.004999.
        for (rate, expected) in [("1.005", "1.01"), ("1.004999", "1.00")] {
            assert_eq!(
                rates(&[(Currency::USD, rate)]).convert(
                    figure("1.00"),
                    Currency::USD,
                    Currency::COP
                ),
                Ok(Some(figure(expected)))
            );
        }
    }

    #[test]
    fn an_amount_in_its_own_currency_is_as_it_is_with_a_rate_or_without_one() {
        let amount = figure("500.00");
        for rates in [rates(&[]), rates(&[(Currency::VES, "3.706391")])] {
            assert_eq!(
                rates.convert(amount, Currency::VES, Currency::VES),
                Ok(Some(amount))
            );
        }
    }

    #[test]
    fn a_currency_without_a_rate_converts_neither_way_and_the_peso_always_has_one() {
        let rates = rates(&[(Currency::USD, "4000")]);
        let amount = figure("500.00");
        assert_eq!(
            rates.convert(amount, Currency::VES, Currency::COP),
            Ok(None)
        );
        assert_eq!(
            rates.convert(amount, Currency::USD, Currency::VES),
            Ok(None)
        );
        assert!(rates.has(Currency::COP) && rates.has(Currency::USD));
        assert!(!rates.has(Currency::VES));
    }

    #[test]
    fn only_the_rates_of_the_day_count() {
        let yesterday = date!(2026 - 12 - 16);
        let both = [
            rate_on(yesterday, Currency::USD, "4000"),
            rate_on(TODAY, Currency::USD, "4100"),
        ];
        let one = figure("1.00");
        for (day, expected) in [(yesterday, "4000.00"), (TODAY, "4100.00")] {
            assert_eq!(
                DayRates::of(day, &both).convert(one, Currency::USD, Currency::COP),
                Ok(Some(figure(expected)))
            );
        }
        assert!(!DayRates::of(date!(2026 - 12 - 15), &both).has(Currency::USD));
    }

    #[test]
    fn the_largest_holding_at_the_largest_rate_does_not_fit_and_the_largest_figure_does() {
        let largest_rate = rates(&[(Currency::USD, "99999999999999.999999")]);
        assert_eq!(
            largest_rate.convert(
                figure("999999999999999999.99"),
                Currency::USD,
                Currency::COP
            ),
            Err(FigureTooLarge)
        );

        // At ten pesos, a tenth of the largest figure is the last that fits.
        let ten = rates(&[(Currency::USD, "10")]);
        assert_eq!(
            ten.convert(
                figure("7922816251426433759354395.03"),
                Currency::USD,
                Currency::COP
            ),
            Ok(Some(figure("79228162514264337593543950.30")))
        );
        assert_eq!(
            ten.convert(
                figure("7922816251426433759354395.04"),
                Currency::USD,
                Currency::COP
            ),
            Err(FigureTooLarge)
        );
        assert_eq!(
            rates(&[(Currency::USD, "1")]).convert(figure(LARGEST), Currency::USD, Currency::COP),
            Ok(Some(figure(LARGEST)))
        );
    }

    #[test]
    fn a_product_past_128_bits_divides_exactly() {
        let nines = 10_u128.pow(37) - 1;
        assert_eq!(
            mul_div_unsigned(nines, nines, nines),
            Some(nines),
            "a × c ÷ c is a"
        );
        // (10^37 − 1) × 7 ÷ 10^37 is 6.99…, cut to 6.
        assert_eq!(mul_div_unsigned(nines, 7, nines + 1), Some(6));
        assert_eq!(mul_div_unsigned(nines, 0, 3), Some(0));
        assert_eq!(mul_div_unsigned(0, nines, 3), Some(0));
    }

    #[test]
    fn a_quotient_is_cut_towards_zero() {
        assert_eq!(mul_div(7, 1, 2), Some(3));
        assert_eq!(mul_div(-7, 1, 2), Some(-3));
    }

    #[test]
    fn a_divisor_or_an_answer_out_of_range_has_none() {
        assert_eq!(mul_div(1, 1, 0), None);
        assert_eq!(mul_div(1, 1, 1 << 126), None);
        assert_eq!(mul_div(1 << 100, 1, (1 << 126) - 1), Some(0));
        assert_eq!(mul_div_unsigned(u128::MAX, 1, 1), Some(u128::MAX));
        assert_eq!(mul_div_unsigned(u128::MAX, 2, 1), None);
        assert_eq!(mul_div_unsigned(u128::MAX, 3, 2), None);
        assert_eq!(mul_div(i128::MAX, 1, 1), Some(i128::MAX));
        assert_eq!(mul_div(i128::MAX, 2, 1), None);
    }
}
