//! Goals' `Conversion`, bridged to capital, which has the one conversion between currencies (BAR-50
//! spec §3.8; BAR-51 plan R6; ADR-0043).

use async_trait::async_trait;
use barras_capital::application::ConvertSums;
use barras_goals::domain::errors::GoalsError;
use barras_goals::domain::summary::{Attribution, Converted, CurrencySum};
use barras_goals::ports::Conversion;
use barras_kernel::{Currency, Figure};

/// The conversion of capital, at the rates Home uses.
pub(crate) struct ConversionInCapital(pub(crate) ConvertSums);

#[async_trait]
impl Conversion for ConversionInCapital {
    async fn convert(&self, sums: &[CurrencySum], into: Currency) -> Result<Converted, GoalsError> {
        let sums: Vec<(Currency, Figure)> =
            sums.iter().map(|sum| (sum.currency, sum.amount)).collect();
        let converted = self.0.execute(&sums, into).await;
        let converted = converted.map_err(|cause| GoalsError::Unavailable(Box::new(cause)))?;
        let sources = converted.sources.into_iter().map(|owed| Attribution {
            source: owed.source,
            text: owed.text,
            link: owed.link,
        });
        Ok(Converted {
            amounts: converted.amounts,
            sources: sources.collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::error::Error as _;

    use barras_capital::domain::exchange_rate::{self, ExchangeRate, PesosPerUnit};
    use barras_capital::testing::Fakes;
    use barras_kernel::{AppError as _, Clock as _, Money, bogota_date};

    use super::*;

    const TRM: exchange_rate::Attribution = exchange_rate::Attribution {
        source: "The TRM",
        text: "The official rate",
        link: "https://trm.example",
    };

    fn figure(units: &str) -> Figure {
        Figure::of_sum(Money::parse_amount(units).unwrap()).unwrap()
    }

    fn sum(currency: Currency, units: &str) -> CurrencySum {
        CurrencySum {
            currency,
            amount: figure(units),
        }
    }

    #[tokio::test]
    async fn the_sums_come_in_one_currency_with_whom_their_rates_are_owed_to() {
        let fakes = Fakes::default();
        fakes.rates.put(ExchangeRate {
            day: bogota_date(fakes.clock.now()),
            currency: Currency::USD,
            pesos: PesosPerUnit::new(Money::parse_amount("4000").unwrap()).unwrap(),
            attributions: vec![TRM],
        });
        let conversion = ConversionInCapital(fakes.convert_sums());
        let sums = [
            sum(Currency::USD, "2"),
            sum(Currency::VES, "7"),
            sum(Currency::COP, "1"),
        ];

        let converted = conversion.convert(&sums, Currency::COP).await.unwrap();
        let expected = Converted {
            amounts: Some(vec![Some(figure("8000")), None, Some(figure("1"))]),
            sources: vec![Attribution {
                source: TRM.source,
                text: TRM.text,
                link: TRM.link,
            }],
        };
        assert_eq!(converted, expected);

        let blank = conversion.convert(&sums, Currency::VES).await.unwrap();
        assert_eq!((blank.amounts, blank.sources), (None, vec![]));
    }

    #[tokio::test]
    async fn rates_that_do_not_answer_are_goals_unavailable_and_keep_why() {
        let fakes = Fakes::default();
        fakes.rates.outage.set(true);
        let conversion = ConversionInCapital(fakes.convert_sums());

        let error = conversion.convert(&[], Currency::COP).await.unwrap_err();

        assert_eq!(error.code(), GoalsError::UNAVAILABLE);
        assert!(error.source().is_some());
    }
}
