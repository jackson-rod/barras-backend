//! The cross: the rate of each currency of `CROSSED`, through a day's TRM and the units of it a
//! dollar buys (BAR-21 plan R4, R5).

use barras_kernel::Currency;
use rust_decimal::{Decimal, RoundingStrategy};
use time::Date;

use super::left_out::LeftOut;
use super::rate::{CROSSED, CopPerUnit, Rate, RateSource};

/// Rounds a rate to `CopPerUnit::DECIMALS`, half away from zero, the strategy of BAR-22 spec
/// §3.8. It rounds a rate, not money, which `round_money` rounds to 2 decimals.
pub fn round_rate(value: Decimal) -> Decimal {
    value.round_dp_with_strategy(CopPerUnit::DECIMALS, RoundingStrategy::MidpointAwayFromZero)
}

/// The units of a currency one dollar buys, as the pairs' document gives them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnitsPerDollar {
    pub currency: Currency,
    pub units: Decimal,
}

/// A currency left out of the cross, and why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LeftOutCurrency {
    pub currency: Currency,
    pub reason: LeftOut,
}

/// What a cross gives: the rate of each currency crossed, and the currencies left out, each in
/// the order of `CROSSED`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Crossed {
    pub rates: Vec<Rate>,
    pub left_out: Vec<LeftOutCurrency>,
}

/// Crosses each currency of `CROSSED` with the TRM of `day`: `TRM ÷ units per dollar`, divided
/// exactly and rounded once by `round_rate`. A currency the pairs lack, or whose cross is not a
/// `CopPerUnit`, is left out; the pairs of other currencies are ignored.
pub fn rates(day: Date, trm: CopPerUnit, pairs: &[UnitsPerDollar]) -> Crossed {
    let mut crossed = Crossed::default();
    for &currency in CROSSED {
        match cross(trm, currency, pairs) {
            Ok(cop_per_unit) => crossed.rates.push(Rate {
                currency,
                valid_on: day,
                cop_per_unit,
                source: RateSource::OpenErApi,
            }),
            Err(reason) => crossed.left_out.push(LeftOutCurrency { currency, reason }),
        }
    }
    crossed
}

/// One currency's cross. Units of 0 have no quotient, and units below 0 a quotient below 0:
/// neither is a rate, and neither is a reason of its own.
fn cross(
    trm: CopPerUnit,
    currency: Currency,
    pairs: &[UnitsPerDollar],
) -> Result<CopPerUnit, LeftOut> {
    let pair = pairs
        .iter()
        .find(|pair| pair.currency == currency)
        .ok_or(LeftOut::PairMissing)?;
    let quotient = trm
        .value()
        .checked_div(pair.units)
        .ok_or(LeftOut::RateNotValid)?;
    CopPerUnit::new(round_rate(quotient)).map_err(|_| LeftOut::RateNotValid)
}

#[cfg(test)]
mod tests {
    use time::macros::date;

    use super::*;
    use crate::domain::rate::tests::{decimal, rate};

    const DAY: Date = date!(2026 - 12 - 18);

    fn pair(currency: Currency, units: &str) -> UnitsPerDollar {
        UnitsPerDollar {
            currency,
            units: decimal(units),
        }
    }

    fn crossed(currency: Currency, value: &str) -> Rate {
        Rate {
            currency,
            valid_on: DAY,
            cop_per_unit: rate(value),
            source: RateSource::OpenErApi,
        }
    }

    /// The reasons the euro was left out of a cross whose bolívar is valid.
    fn euro_left_out(trm: &str, units: &str) -> Vec<LeftOutCurrency> {
        let pairs = [pair(Currency::EUR, units), pair(Currency::VES, "940.7704")];
        rates(DAY, rate(trm), &pairs).left_out
    }

    #[test]
    fn the_spike_crosses_the_euro_and_the_bolivar() {
        let pairs = [
            pair(Currency::EUR, "0.93337"),
            pair(Currency::VES, "940.7704"),
        ];
        let given = rates(DAY, rate("3459.43"), &pairs);
        assert_eq!(
            given.rates,
            [
                crossed(Currency::EUR, "3706.386535"),
                crossed(Currency::VES, "3.677231"),
            ]
        );
        assert_eq!(given.left_out, []);
    }

    #[test]
    fn a_tie_at_the_seventh_decimal_rounds_away_from_zero() {
        assert_eq!(round_rate(decimal("1.0000005")), decimal("1.000001"));
        assert_eq!(round_rate(decimal("-1.0000005")), decimal("-1.000001"));
        assert_eq!(round_rate(decimal("1.00000049")), decimal("1.000000"));
        let pairs = [pair(Currency::EUR, "2"), pair(Currency::VES, "940.7704")];
        let given = rates(DAY, rate("2.000001"), &pairs);
        assert_eq!(given.rates[0], crossed(Currency::EUR, "1.000001"));
    }

    #[test]
    fn units_per_dollar_of_zero_or_less_are_not_a_rate() {
        for units in ["0", "-0.93337"] {
            assert_eq!(
                euro_left_out("3459.43", units),
                [LeftOutCurrency {
                    currency: Currency::EUR,
                    reason: LeftOut::RateNotValid,
                }],
                "{units}"
            );
        }
    }

    #[test]
    fn a_cross_that_rounds_to_zero_or_reaches_ten_to_the_fourteenth_is_not_a_rate() {
        for (trm, units) in [
            ("3459.43", "10000000000"),
            ("10000000000000", "0.1"),
            ("3459.43", "0.0000000000000000000000000001"),
        ] {
            let reasons: Vec<LeftOut> = euro_left_out(trm, units)
                .iter()
                .map(|left_out| left_out.reason)
                .collect();
            assert_eq!(reasons, [LeftOut::RateNotValid], "{trm} / {units}");
        }
    }

    #[test]
    fn a_currency_the_pairs_lack_is_missing_and_the_others_are_crossed() {
        let pairs = [pair(Currency::USD, "1"), pair(Currency::VES, "940.7704")];
        let given = rates(DAY, rate("3459.43"), &pairs);
        assert_eq!(given.rates, [crossed(Currency::VES, "3.677231")]);
        assert_eq!(
            given.left_out,
            [LeftOutCurrency {
                currency: Currency::EUR,
                reason: LeftOut::PairMissing,
            }]
        );
    }

    #[test]
    fn with_no_pairs_every_currency_is_missing() {
        let reasons: Vec<(Currency, LeftOut)> = rates(DAY, rate("3459.43"), &[])
            .left_out
            .iter()
            .map(|left_out| (left_out.currency, left_out.reason))
            .collect();
        assert_eq!(
            reasons,
            [
                (Currency::EUR, LeftOut::PairMissing),
                (Currency::VES, LeftOut::PairMissing),
            ]
        );
    }
}
