//! `RecordMinuteBars`: the minutes that just closed (BAR-34 plan R4, S4).

use std::sync::Arc;

use barras_kernel::Clock;

use super::bars_report::{self, BarsReport};
use crate::domain::bar_coverage::BarPage;
use crate::domain::bar_interval::BarInterval;
use crate::domain::errors::MarketsError;
use crate::domain::instrument::SourcedInstrument;
use crate::ports::{BarStore, MarketSource};

/// Reads each pair's last 3 closed minutes, then writes them all at once, so that the next run
/// mends a minute this one missed. A pair that cannot be read stops no other; a write that fails
/// fails the run.
pub struct RecordMinuteBars {
    pub source: Arc<dyn MarketSource>,
    pub bars: Arc<dyn BarStore>,
    pub clock: Arc<dyn Clock>,
}

impl RecordMinuteBars {
    pub async fn execute(
        &self,
        instruments: &[SourcedInstrument],
    ) -> Result<BarsReport, MarketsError> {
        let interval = BarInterval::Minute;
        let page = BarPage {
            interval,
            end: interval.newest_start(self.clock.now()),
            limit: interval.rewritten(),
        };
        let mut report = BarsReport::default();
        let mut bars = Vec::new();
        for instrument in instruments {
            if let Some(read) = report.read(&*self.source, instrument, page).await {
                bars.extend(bars_report::of(instrument, read.bars));
            }
        }
        if !bars.is_empty() {
            self.bars.save(&bars).await?;
        }
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::{AppError, FixedClock};
    use time::OffsetDateTime;
    use time::macros::datetime;

    use super::*;
    use crate::application::tests::assert_code;
    use crate::domain::bar::Bar;
    use crate::domain::instrument_class::InstrumentClass::Crypto;
    use crate::testing::{FakeBars, FakePair, FakeSource, sample, sourced};

    const NOW: OffsetDateTime = datetime!(2026-12-21 15:07:10 UTC);
    const LISTED: OffsetDateTime = datetime!(2020-01-01 00:00 UTC);

    fn record(source: FakeSource, bars: &Arc<FakeBars>) -> RecordMinuteBars {
        RecordMinuteBars {
            source: Arc::new(source),
            bars: bars.clone(),
            clock: Arc::new(FixedClock::new(NOW)),
        }
    }

    fn instruments() -> [SourcedInstrument; 4] {
        ["ADA-USD", "BTC-USD", "ETH-USD", "SOL-USD"]
            .map(|symbol| sourced(&sample(symbol, symbol, Crypto)))
    }

    #[tokio::test]
    async fn it_writes_the_last_3_closed_minutes_of_every_pair_it_could_read_at_once() {
        let failing = FakePair {
            fails: vec![BarInterval::Minute],
            ..FakePair::listed_at(LISTED)
        };
        let source = FakeSource::with([
            ("adausd", failing),
            ("ethusd", FakePair::listed_at(LISTED)),
            ("solusd", FakePair::listed_at(LISTED)),
        ]);
        let bars = Arc::new(FakeBars::default());
        let instruments = instruments();
        let [ada, bitcoin, ether, solana] = &instruments;

        let report = record(source, &bars).execute(&instruments).await.unwrap();

        for instrument in [ether, solana] {
            let stored = bars.of(instrument.id, BarInterval::Minute);
            assert_eq!(
                stored.iter().map(Bar::starts_at).collect::<Vec<_>>(),
                [
                    datetime!(2026-12-21 15:04 UTC),
                    datetime!(2026-12-21 15:05 UTC),
                    datetime!(2026-12-21 15:06 UTC),
                ]
            );
        }
        assert_eq!(bars.saves().len(), 1);
        assert_eq!(report.missing, std::slice::from_ref(&bitcoin.symbol));
        assert_eq!(report.failed.len(), 1);
        assert_eq!(report.failed[0].symbol, ada.symbol);
        assert_eq!(report.failed[0].error.code(), MarketsError::SOURCE_FAILED);
    }

    #[tokio::test]
    async fn a_write_that_fails_fails_the_run_and_no_bars_make_no_write() {
        let bars = Arc::new(FakeBars::default());
        bars.outage.set(true);
        let instruments = instruments();
        let nothing = record(FakeSource::default(), &bars);
        assert_eq!(
            nothing.execute(&instruments).await.unwrap().missing.len(),
            4
        );
        let source = FakeSource::with([("btcusd", FakePair::listed_at(LISTED))]);
        let result = record(source, &bars).execute(&instruments).await;
        assert_code(result, MarketsError::UNAVAILABLE);
    }
}
