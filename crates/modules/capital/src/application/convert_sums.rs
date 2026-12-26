//! `ConvertSums`: sums of several currencies shown in one, at the rates Home uses, for another
//! module (BAR-50 spec §3.8; BAR-51 plan R6; ADR-0043).

use std::sync::Arc;

use barras_kernel::{Clock, Currency, bogota_date};

use crate::domain::converted::Converted;
use crate::domain::errors::CapitalError;
use crate::domain::figure::Figure;
use crate::ports::ExchangeRates;

/// Converts at the rates in force on the current day of Bogotá.
pub struct ConvertSums {
    pub rates: Arc<dyn ExchangeRates>,
    pub clock: Arc<dyn Clock>,
}

impl ConvertSums {
    pub async fn execute(
        &self,
        sums: &[(Currency, Figure)],
        into: Currency,
    ) -> Result<Converted, CapitalError> {
        let today = bogota_date(self.clock.now());
        let rates = self.rates.in_force(&[today]).await?;
        Converted::of(today, &rates, sums, into).map_err(CapitalError::too_large)
    }
}

#[cfg(test)]
mod tests {
    use time::Duration;

    use super::*;
    use crate::application::tests::assert_unavailable;
    use crate::domain::exchange_rate::ExchangeRate;
    use crate::domain::exchange_rate::tests::pesos;
    use crate::domain::figure::tests::{LARGEST, figure};
    use crate::testing::{FAKE_MARKET_SOURCE, Fakes};

    #[tokio::test]
    async fn it_converts_at_the_rate_of_today_in_bogota() {
        let fakes = Fakes::default();
        let today = bogota_date(fakes.clock.now());
        for (day, text) in [(today, "4000"), (today + Duration::DAY, "5000")] {
            fakes.rates.put(ExchangeRate {
                day,
                currency: Currency::USD,
                pesos: pesos(text),
                attributions: vec![FAKE_MARKET_SOURCE],
            });
        }
        let convert = fakes.convert_sums();
        let two = [(Currency::USD, figure("2.00"))];
        let converted = convert.execute(&two, Currency::COP).await.unwrap();
        assert_eq!(converted.amounts, Some(vec![Some(figure("8000.00"))]));
        assert_eq!(converted.sources, [FAKE_MARKET_SOURCE]);

        fakes.clock.advance(Duration::DAY);
        let converted = convert.execute(&two, Currency::COP).await.unwrap();
        assert_eq!(converted.amounts, Some(vec![Some(figure("10000.00"))]));

        let most = [(Currency::USD, figure(LARGEST))];
        assert_unavailable(convert.execute(&most, Currency::COP).await);
        fakes.rates.outage.set(true);
        assert_unavailable(convert.execute(&two, Currency::COP).await);
    }
}
