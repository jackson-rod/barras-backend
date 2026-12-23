//! Capital's `DayCloses`, bridged to the bars markets keeps (ADR-0049; BAR-36 plan R8): a module
//! depends on no other, so the composition root hands the call of the port to markets' use case, and
//! the answer back in capital's terms.

use async_trait::async_trait;
use barras_capital::domain::errors::CapitalError;
use barras_capital::domain::quantity::UnitPrice;
use barras_capital::domain::valuation::InstrumentClose;
use barras_capital::ports::DayCloses;
use barras_markets::application::GetDayCloses;
use barras_markets::domain::bar;
use time::Date;

/// The closes of the catalog's instruments, as markets answers them.
pub(crate) struct MarketCloses(pub(crate) GetDayCloses);

#[async_trait]
impl DayCloses for MarketCloses {
    async fn closes_of(&self, day: Date) -> Result<Vec<InstrumentClose>, CapitalError> {
        let closes = self.0.execute(day).await;
        let closes = closes.map_err(|cause| CapitalError::Unavailable(Box::new(cause)))?;
        Ok(closes.into_iter().filter_map(in_capital_s_terms).collect())
    }
}

/// The close as capital reads it. Both modules hold a price to the same bounds, so none is refused;
/// one that was would leave its investments at their stored value, and never stop everyone's day.
fn in_capital_s_terms(closed: bar::InstrumentClose) -> Option<InstrumentClose> {
    Some(InstrumentClose {
        instrument: closed.instrument,
        price: UnitPrice::new(closed.close.decimal()).ok()?,
    })
}

#[cfg(test)]
mod tests {
    use std::error::Error as _;
    use std::sync::Arc;

    use barras_kernel::{AppError as _, InstrumentId};
    use barras_markets::domain::bar::InstrumentBar;
    use barras_markets::domain::bar_interval::BarInterval;
    use barras_markets::domain::errors::MarketsError;
    use barras_markets::ports::BarStore as _;
    use barras_markets::testing::{FakeBars, sample_bar};
    use time::macros::{date, datetime};

    use super::*;

    const DAY: Date = date!(2026 - 12 - 21);

    #[tokio::test]
    async fn each_close_of_the_day_answers_in_capital_s_terms() {
        let bars = Arc::new(FakeBars::default());
        let instrument = InstrumentId::generate();
        // A sample's close is its hour in UTC, plus 1.
        let bar = sample_bar(BarInterval::Minute, datetime!(2026-12-22 04:59 UTC));
        bars.save(&[InstrumentBar { instrument, bar }])
            .await
            .unwrap();

        let closes = MarketCloses(GetDayCloses { bars }).closes_of(DAY).await;

        let price = UnitPrice::new(5.into()).unwrap();
        assert_eq!(closes.unwrap(), [InstrumentClose { instrument, price }]);
    }

    #[tokio::test]
    async fn markets_failing_is_capital_unavailable_and_keeps_why() {
        let bars = Arc::new(FakeBars::default());
        bars.outage.set(true);

        let closes = MarketCloses(GetDayCloses { bars }).closes_of(DAY).await;

        let failure = closes.unwrap_err();
        assert_eq!(failure.code(), CapitalError::UNAVAILABLE);
        let cause = failure.source().unwrap();
        assert!(cause.is::<MarketsError>(), "{cause}");
    }
}
