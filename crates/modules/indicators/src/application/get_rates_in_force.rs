//! `GetRatesInForce`: the rate in force of each rated currency on some days (BAR-21 plan R10, R11,
//! S5).

use std::collections::HashSet;
use std::sync::Arc;

use time::Date;

use crate::domain::errors::IndicatorsError;
use crate::domain::in_force::RateInForce;
use crate::domain::rate::RATED;
use crate::ports::RateStore;

/// The days asked for, in any order, a day perhaps more than once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GetRatesInForceInput {
    pub days: Vec<Date>,
}

/// The rate in force of each currency of `RATED` on each day asked for, day by day in the order
/// first asked. A currency with no rate at or before a day is absent for that day, so the caller
/// leaves its money unconverted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GetRatesInForceOutput {
    pub rates: Vec<RateInForce>,
}

/// Answers the rates in force on some days, in one call of the store.
pub struct GetRatesInForce {
    pub rates: Arc<dyn RateStore>,
}

impl GetRatesInForce {
    pub async fn execute(
        &self,
        input: GetRatesInForceInput,
    ) -> Result<GetRatesInForceOutput, IndicatorsError> {
        let mut asked = HashSet::new();
        let mut days = input.days;
        days.retain(|&day| asked.insert(day));
        let rates = self.rates.in_force(&days, RATED).await?;
        Ok(GetRatesInForceOutput { rates })
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::Currency;
    use time::macros::date;

    use super::*;
    use crate::application::tests::{assert_unavailable, usd};
    use crate::domain::rate::tests::rate;
    use crate::domain::rate::{Rate, RateSource};
    use crate::testing::Fakes;

    fn in_force(day: Date, rate: Rate) -> RateInForce {
        RateInForce {
            day,
            currency: rate.currency,
            valid_on: rate.valid_on,
            cop_per_unit: rate.cop_per_unit,
            source: rate.source,
        }
    }

    async fn get(fakes: &Fakes, days: Vec<Date>) -> Result<GetRatesInForceOutput, IndicatorsError> {
        fakes
            .get_rates_in_force()
            .execute(GetRatesInForceInput { days })
            .await
    }

    #[tokio::test]
    async fn a_day_asked_twice_is_answered_once_and_a_currency_without_a_row_is_absent() {
        let fakes = Fakes::default();
        let trm = usd(date!(2026 - 12 - 17), "3461.02");
        let euro = Rate {
            currency: Currency::EUR,
            valid_on: date!(2026 - 12 - 18),
            cop_per_unit: rate("3706.386535"),
            source: RateSource::OpenErApi,
        };
        fakes.store.hold(&[trm, euro]);
        let (wednesday, thursday) = (date!(2026 - 12 - 17), date!(2026 - 12 - 18));

        let output = get(&fakes, vec![thursday, wednesday, thursday])
            .await
            .unwrap();

        let rates = vec![
            in_force(thursday, trm),
            in_force(thursday, euro),
            in_force(wednesday, trm),
        ];
        assert_eq!(output, GetRatesInForceOutput { rates });
    }

    #[tokio::test]
    async fn the_store_failing_is_unavailable() {
        let fakes = Fakes::default();
        fakes.store.outage.set(true);

        assert_unavailable(get(&fakes, vec![date!(2026 - 12 - 18)]).await);
    }
}
