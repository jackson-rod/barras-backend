//! `PruneBars`: the bars and the history of the trends too old to be kept, deleted (BAR-34 plan S4,
//! S7; BAR-32 spec §3.11).

use std::sync::Arc;

use barras_kernel::Clock;
use time::OffsetDateTime;

use crate::domain::bar_interval::BarInterval;
use crate::domain::errors::MarketsError;
use crate::domain::trend::oldest_hour_kept;
use crate::ports::{BarStore, TrendStore};

/// Deletes, of every instrument that has a bar, those each interval no longer keeps, then the
/// rankings of the hours past 400 days, and answers how many of each they were. A delisted instrument's grow old too, so it asks the bars, not the catalog.
/// A failure of either stops not the other, and is answered once both ran, the bars' first: what was
/// deleted stays deleted, and the next run goes on.
pub struct PruneBars {
    pub bars: Arc<dyn BarStore>,
    pub trends: Arc<dyn TrendStore>,
    pub clock: Arc<dyn Clock>,
}

/// How many rows a run deleted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PruneBarsOutput {
    pub bars: u64,
    /// The places the rankings of the hours had, one per instrument and hour.
    pub trends: u64,
}

impl PruneBars {
    pub async fn execute(&self) -> Result<PruneBarsOutput, MarketsError> {
        let now = self.clock.now();
        let bars = self.prune_bars(now).await;
        let trends = self.trends.prune_history(oldest_hour_kept(now)).await;
        Ok(PruneBarsOutput {
            bars: bars?,
            trends: trends?,
        })
    }

    async fn prune_bars(&self, now: OffsetDateTime) -> Result<u64, MarketsError> {
        let mut bars = 0;
        for instrument in self.bars.instruments().await? {
            for interval in BarInterval::ALL {
                if let Some(oldest) = interval.oldest_kept(now) {
                    bars += self.bars.prune(instrument, interval, oldest).await?;
                }
            }
        }
        Ok(bars)
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::{FixedClock, InstrumentId};
    use time::Duration;
    use time::macros::datetime;

    use super::*;
    use crate::application::tests::assert_code;
    use crate::domain::bar::{Bar, InstrumentBar};
    use crate::domain::instrument_class::InstrumentClass::Crypto;
    use crate::domain::trend::{RankedInstrument, TrendRanking};
    use crate::testing::{FakeBars, FakeInstruments, FakeMarkets, sample, sample_bar};

    const NOW: OffsetDateTime = datetime!(2026-12-21 08:30 UTC);

    fn prune(bars: &Arc<FakeBars>) -> PruneBars {
        PruneBars {
            bars: bars.clone(),
            trends: Arc::new(FakeMarkets::default()),
            clock: Arc::new(FixedClock::new(NOW)),
        }
    }

    #[tokio::test]
    async fn it_deletes_each_instrument_s_bars_before_the_oldest_kept_and_no_day() {
        let bars = Arc::new(FakeBars::default());
        let instruments = [InstrumentId::generate(), InstrumentId::generate()];
        let oldest_kept = [
            (BarInterval::Minute, datetime!(2026-11-21 08:29 UTC)),
            (BarInterval::Hour, datetime!(2024-12-21 08:00 UTC)),
            (BarInterval::Day, datetime!(2016-12-21 05:00 UTC)),
        ];
        let given: Vec<InstrumentBar> = instruments
            .iter()
            .flat_map(|&instrument| {
                oldest_kept.iter().flat_map(move |&(interval, kept)| {
                    [kept - interval.duration(), kept].map(|start| InstrumentBar {
                        instrument,
                        bar: sample_bar(interval, start),
                    })
                })
            })
            .collect();
        bars.save(&given).await.unwrap();

        assert_eq!(prune(&bars).execute().await.unwrap().bars, 4);

        for instrument in instruments {
            let left = oldest_kept.map(|(interval, _)| {
                let left = bars.of(instrument, interval);
                left.iter().map(Bar::starts_at).collect::<Vec<_>>()
            });
            let [minute, hour, day] = oldest_kept.map(|(_, kept)| kept);
            assert_eq!(
                left,
                [vec![minute], vec![hour], vec![day - Duration::DAY, day]]
            );
        }
        assert_eq!(prune(&bars).execute().await.unwrap().bars, 0);
    }

    /// The first hour whose ranking is kept.
    const HOUR_KEPT: OffsetDateTime = datetime!(2025-11-16 08:00 UTC);

    /// A ranking of the hour kept and one of the hour before it.
    async fn two_rankings() -> Arc<FakeMarkets> {
        let bitcoin = sample("BTC-USD", "Bitcoin", Crypto);
        let markets = FakeMarkets::of(FakeInstruments::with([bitcoin.clone()]));
        for hour in [HOUR_KEPT - Duration::HOUR, HOUR_KEPT] {
            let ranking = TrendRanking {
                computed_at: hour + Duration::MINUTE,
                items: vec![RankedInstrument {
                    instrument: bitcoin.id,
                    symbol: bitcoin.symbol.clone(),
                    rank: 1,
                    score: 50,
                    reasons: vec![],
                }],
            };
            markets.replace(&ranking).await.unwrap();
        }
        Arc::new(markets)
    }

    #[tokio::test]
    async fn it_deletes_the_rankings_of_the_hours_past_400_days() {
        let markets = two_rankings().await;
        let use_case = PruneBars {
            trends: markets.clone(),
            ..prune(&Arc::default())
        };

        let deleted = use_case.execute().await.unwrap();

        assert_eq!(deleted, PruneBarsOutput { bars: 0, trends: 1 });
        assert_eq!(markets.trends_of_hour(HOUR_KEPT - Duration::HOUR), None);
        assert!(markets.trends_of_hour(HOUR_KEPT).is_some());
        markets.instruments.outage.set(true);
        assert_code(use_case.execute().await, MarketsError::UNAVAILABLE);
    }

    #[tokio::test]
    async fn bars_that_cannot_be_deleted_stop_not_the_rankings_and_fail_it() {
        let bars = Arc::new(FakeBars::default());
        bars.outage.set(true);
        let markets = two_rankings().await;
        let use_case = PruneBars {
            trends: markets.clone(),
            ..prune(&bars)
        };

        assert_code(use_case.execute().await, MarketsError::UNAVAILABLE);

        assert_eq!(markets.trends_of_hour(HOUR_KEPT - Duration::HOUR), None);
    }
}
