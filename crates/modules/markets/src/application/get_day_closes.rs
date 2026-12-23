//! `GetDayCloses`: what every instrument closed a day at, for the module that records what people
//! held that day (BAR-32 spec §3.9; ADR-0049).

use std::sync::Arc;

use time::Date;

use crate::domain::bar::InstrumentClose;
use crate::domain::bar_interval::BarInterval;
use crate::domain::errors::MarketsError;
use crate::ports::BarStore;

/// Answers the close of each instrument's last minute of a day of Bogotá, one that did not trade
/// that day left out. Minutes, not hours: a day is recorded just after it ends, before the bars'
/// job writes its last hour. They are kept long enough for a run days late.
pub struct GetDayCloses {
    pub bars: Arc<dyn BarStore>,
}

impl GetDayCloses {
    pub async fn execute(&self, day: Date) -> Result<Vec<InstrumentClose>, MarketsError> {
        self.bars.closes(BarInterval::Minute, day).await
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::InstrumentId;
    use time::macros::{date, datetime};

    use super::*;
    use crate::application::tests::assert_code;
    use crate::domain::bar::InstrumentBar;
    use crate::domain::market_number::MarketPrice;
    use crate::testing::{FakeBars, sample_bar};

    const DAY: Date = date!(2026 - 12 - 21);

    // A sample's close is its hour in UTC, plus 1.
    #[tokio::test]
    async fn an_instrument_closes_at_its_last_minute_of_the_day_and_one_without_any_has_no_close() {
        let bars = Arc::new(FakeBars::default());
        let [traded, idle] = [(); 2].map(|()| InstrumentId::generate());
        let kept = [
            (traded, BarInterval::Minute, datetime!(2026-12-21 05:00 UTC)),
            (traded, BarInterval::Minute, datetime!(2026-12-22 03:10 UTC)),
            (traded, BarInterval::Hour, datetime!(2026-12-22 04:00 UTC)),
            (traded, BarInterval::Minute, datetime!(2026-12-22 05:00 UTC)),
            (idle, BarInterval::Minute, datetime!(2026-12-21 04:59 UTC)),
        ]
        .map(|(instrument, interval, start)| InstrumentBar {
            instrument,
            bar: sample_bar(interval, start),
        });
        bars.save(&kept).await.unwrap();

        let closes = GetDayCloses { bars }.execute(DAY).await.unwrap();

        let close = InstrumentClose {
            instrument: traded,
            close: MarketPrice::new(4.into()).unwrap(),
        };
        assert_eq!(closes, [close]);
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let bars = Arc::new(FakeBars::default());
        bars.outage.set(true);
        let closes = GetDayCloses { bars }.execute(DAY).await;
        assert_code(closes, MarketsError::UNAVAILABLE);
    }
}
