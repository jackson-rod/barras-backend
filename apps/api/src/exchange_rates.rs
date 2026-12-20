//! Capital's `ExchangeRates`, bridged to the rates indicators keeps (BAR-22 spec §3.6; BAR-26 plan
//! S6): a module depends on no other, so the composition root hands the call of the port to
//! indicators' use case, and the answer back in capital's terms, each rate with whom it is owed to.

use std::error::Error;

use async_trait::async_trait;
use barras_adapter_providers::{TRM_ATTRIBUTION, USD_PAIRS_ATTRIBUTION};
use barras_capital::domain::errors::CapitalError;
use barras_capital::domain::exchange_rate::{Attribution, ExchangeRate, PesosPerUnit};
use barras_capital::ports::ExchangeRates;
use barras_indicators::application::{GetRatesInForce, GetRatesInForceInput};
use barras_indicators::domain::in_force::RateInForce;
use barras_indicators::domain::rate::RateSource;
use time::Date;

/// The rates in force, as indicators answers them.
pub(crate) struct RatesInForce(pub(crate) GetRatesInForce);

#[async_trait]
impl ExchangeRates for RatesInForce {
    async fn in_force(&self, days: &[Date]) -> Result<Vec<ExchangeRate>, CapitalError> {
        let input = GetRatesInForceInput {
            days: days.to_vec(),
        };
        let answer = self.0.execute(input).await.map_err(unavailable)?;
        answer.rates.into_iter().map(in_capital_s_terms).collect()
    }
}

/// The rate as capital reads it. Both modules keep one to 6 decimals and under 10^14 pesos, so
/// none is refused.
fn in_capital_s_terms(rate: RateInForce) -> Result<ExchangeRate, CapitalError> {
    Ok(ExchangeRate {
        day: rate.day,
        currency: rate.currency,
        pesos: PesosPerUnit::new(rate.cop_per_unit.value()).map_err(unavailable)?,
        attributions: match rate.source {
            RateSource::DatosGovCo => vec![owed_to(TRM_ATTRIBUTION)],
            // Crossed through the TRM, so owed to both, the TRM first.
            RateSource::OpenErApi => {
                vec![owed_to(TRM_ATTRIBUTION), owed_to(USD_PAIRS_ATTRIBUTION)]
            }
        },
    })
}

fn owed_to(provider: barras_adapter_providers::Attribution) -> Attribution {
    Attribution {
        source: provider.source,
        text: provider.text,
        link: provider.link,
    }
}

fn unavailable(cause: impl Error + Send + Sync + 'static) -> CapitalError {
    CapitalError::Unavailable(Box::new(cause))
}

#[cfg(test)]
mod tests {
    use barras_indicators::domain::errors::IndicatorsError;
    use barras_indicators::domain::rate::{CopPerUnit, Rate};
    use barras_indicators::testing::Fakes;
    use barras_kernel::{AppError as _, Currency};
    use time::Month;

    use super::*;

    fn december(day: u8) -> Date {
        Date::from_calendar_date(2026, Month::December, day).unwrap()
    }

    fn rate(currency: Currency, day: u8, pesos: &str, source: RateSource) -> Rate {
        Rate {
            currency,
            valid_on: december(day),
            cop_per_unit: CopPerUnit::new(pesos.parse().unwrap()).unwrap(),
            source,
        }
    }

    fn trm() -> Attribution {
        Attribution {
            source: "Superintendencia Financiera de Colombia",
            text: "TRM by the Superintendencia Financiera de Colombia, on datos.gov.co, CC BY-SA 4.0.",
            link: "https://www.datos.gov.co/d/32sa-8pi3",
        }
    }

    fn crossed_through_the_trm() -> Vec<Attribution> {
        let pairs = Attribution {
            source: "ExchangeRate-API",
            text: "Rates By Exchange Rate API",
            link: "https://www.exchangerate-api.com",
        };
        vec![trm(), pairs]
    }

    // A crossed rate goes through the TRM, so it is owed to both. The 18th has no row of its own for
    // the euro, so the 17th's is in force, and it answers for the day asked.
    #[tokio::test]
    async fn each_rate_in_force_names_whom_it_is_owed_to() {
        let fakes = Fakes::default();
        fakes.store.hold(&[
            rate(Currency::USD, 17, "3450.1", RateSource::DatosGovCo),
            rate(Currency::EUR, 17, "3700.123456", RateSource::OpenErApi),
            rate(Currency::USD, 18, "3459.43", RateSource::DatosGovCo),
        ]);
        let bridge = RatesInForce(fakes.get_rates_in_force());

        let rates = bridge.in_force(&[december(18), december(17)]).await;

        let expected = |day, currency, pesos: &str, attributions| ExchangeRate {
            day: december(day),
            currency,
            pesos: PesosPerUnit::new(pesos.parse().unwrap()).unwrap(),
            attributions,
        };
        assert_eq!(
            rates.unwrap(),
            [
                expected(18, Currency::USD, "3459.43", vec![trm()]),
                expected(18, Currency::EUR, "3700.123456", crossed_through_the_trm()),
                expected(17, Currency::USD, "3450.1", vec![trm()]),
                expected(17, Currency::EUR, "3700.123456", crossed_through_the_trm()),
            ]
        );
    }

    #[tokio::test]
    async fn indicators_failing_is_capital_unavailable_and_keeps_why() {
        let fakes = Fakes::default();
        fakes.store.outage.set(true);
        let bridge = RatesInForce(fakes.get_rates_in_force());

        let failure = bridge.in_force(&[december(18)]).await.unwrap_err();

        assert_eq!(failure.code(), CapitalError::UNAVAILABLE);
        let cause = failure.source().unwrap();
        assert!(cause.is::<IndicatorsError>(), "{cause}");
    }
}
