//! `Converted`: sums of several currencies shown in one, for another module (BAR-50 spec §3.8;
//! BAR-51 plan R6).

use barras_kernel::Currency;
use time::Date;

use crate::domain::conversion::DayRates;
use crate::domain::exchange_rate::{Attribution, ExchangeRate};
use crate::domain::figure::{Figure, FigureTooLarge};

/// The sums in the currency asked for, and whom the rates that turned them are owed to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Converted {
    /// One for each sum, in their order: `None` for one whose currency has no rate. `None` whole
    /// when the currency asked for has none, even for a sum that is in it already: nothing is shown
    /// in a currency without a rate, as on Home.
    pub amounts: Option<Vec<Option<Figure>>>,
    /// Each source once, of the rates used alone. A sum in the currency asked for uses none.
    pub sources: Vec<Attribution>,
}

impl Converted {
    /// The sums at the rates of `day`, each rounded once.
    pub fn of(
        day: Date,
        rates: &[ExchangeRate],
        sums: &[(Currency, Figure)],
        into: Currency,
    ) -> Result<Self, FigureTooLarge> {
        let of_day = DayRates::of(day, rates);
        if !of_day.has(into) {
            return Ok(Self {
                amounts: None,
                sources: Vec::new(),
            });
        }
        let amounts = sums
            .iter()
            .map(|(currency, amount)| of_day.convert(*amount, *currency, into))
            .collect::<Result<Vec<_>, _>>()?;
        let turned = sums
            .iter()
            .map(|(currency, _)| *currency)
            .filter(|currency| *currency != into && of_day.has(*currency));
        let used: Vec<Currency> = turned.flat_map(|currency| [currency, into]).collect();
        let owed = rates
            .iter()
            .filter(|rate| rate.day == day && used.contains(&rate.currency))
            .flat_map(|rate| &rate.attributions);
        Ok(Self {
            amounts: Some(amounts),
            sources: Attribution::each_once(owed),
        })
    }
}

#[cfg(test)]
mod tests {
    use time::macros::date;

    use super::*;
    use crate::domain::exchange_rate::tests::pesos;
    use crate::domain::figure::tests::{LARGEST, figure};

    const TODAY: Date = date!(2026 - 12 - 25);
    const COP: Currency = Currency::COP;
    const USD: Currency = Currency::USD;
    const EUR: Currency = Currency::EUR;

    const fn owed(source: &'static str) -> Attribution {
        Attribution {
            source,
            text: "Rates",
            link: "https://rates.example",
        }
    }

    const DOLLARS: Attribution = owed("dollars");
    const EUROS: Attribution = owed("euros");

    fn rate(day: Date, currency: Currency, text: &str, source: Attribution) -> ExchangeRate {
        ExchangeRate {
            day,
            currency,
            pesos: pesos(text),
            attributions: vec![source],
        }
    }

    /// The dollar at 4,000 pesos and the euro at 5,000, with a rate of the day before that no sum
    /// may meet.
    fn converted(sums: &[(Currency, &str)], into: Currency) -> Converted {
        let rates = [
            rate(date!(2026 - 12 - 24), USD, "1", owed("yesterday")),
            rate(TODAY, USD, "4000", DOLLARS),
            rate(TODAY, EUR, "5000", EUROS),
        ];
        let sums: Vec<_> = sums
            .iter()
            .map(|(currency, amount)| (*currency, figure(amount)))
            .collect();
        Converted::of(TODAY, &rates, &sums, into).unwrap()
    }

    #[test]
    fn each_sum_is_converted_at_the_rate_of_the_day_or_is_none() {
        let sums = [(COP, "10.00"), (USD, "2.00"), (Currency::VES, "3.00")];
        let in_pesos = converted(&sums, COP);
        let expected = vec![Some(figure("10.00")), Some(figure("8000.00")), None];
        assert_eq!(in_pesos.amounts, Some(expected));
        assert_eq!(in_pesos.sources, [DOLLARS]);
    }

    #[test]
    fn only_the_rates_used_are_credited_that_of_the_currency_asked_for_among_them() {
        assert_eq!(converted(&[(COP, "1.00")], COP).sources, []);
        assert_eq!(converted(&[(USD, "1.00")], USD).sources, []);
        assert_eq!(converted(&[(Currency::VES, "1.00")], USD).sources, []);
        assert_eq!(converted(&[(COP, "1.00")], USD).sources, [DOLLARS]);
        assert_eq!(converted(&[(EUR, "1.00")], USD).sources, [DOLLARS, EUROS]);
    }

    #[test]
    fn a_currency_without_a_rate_shows_nothing_not_even_what_is_in_it() {
        let expected = Converted {
            amounts: None,
            sources: vec![],
        };
        let sums = [(Currency::VES, "3.00"), (COP, "1.00")];
        assert_eq!(converted(&sums, Currency::VES), expected);
    }

    #[test]
    fn a_sum_past_what_a_figure_holds_is_refused() {
        let rates = [rate(TODAY, USD, "4000", DOLLARS)];
        let sums = [(USD, figure(LARGEST))];
        assert!(Converted::of(TODAY, &rates, &sums, COP).is_err());
    }
}
