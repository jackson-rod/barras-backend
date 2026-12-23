//! `PruneBars`: the bars and the history of the trends too old to be kept, deleted (BAR-34 plan S4,
//! S7; BAR-32 spec §3.11).

use std::sync::Arc;

use barras_kernel::Clock;

use crate::domain::bar_interval::BarInterval;
use crate::domain::errors::MarketsError;
use crate::domain::trend::oldest_hour_kept;
use crate::ports::{BarStore, TrendStore};

/// Deletes, of every instrument that has a bar, those each interval no longer keeps, then the
/// rankings of the hours past 400 days, and answers how many of each they were. A delisted instrument's grow old too, so it asks the bars, not the catalog.
/// It stops at the first failure: what it deleted stays deleted, and its next run goes on.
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
        let mut bars = 0;
        for instrument in self.bars.instruments().await? {
            for interval in BarInterval::ALL {
                if let Some(oldest) = interval.oldest_kept(now) {
                    bars += self.bars.prune(instrument, interval, oldest).await?;
                }
            }
        }
        let trends = self.trends.prune_history(oldest_hour_kept(now)).await?;
        Ok(PruneBarsOutput { bars, trends })
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::{FixedClock, InstrumentId};
    use time::macros::datetime;
    use time::{Duration, OffsetDateTime};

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

    #[tokio::test]
    async fn it_deletes_the_rankings_of_the_hours_past_400_days() {
        let bitcoin = sample("BTC-USD", "Bitcoin", Crypto);
        let markets = FakeMarkets::of(FakeInstruments::with([bitcoin.clone()]));
        let kept = datetime!(2025-11-16 08:00 UTC);
        for hour in [kept - Duration::HOUR, kept] {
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
        let markets = Arc::new(markets);
        let use_case = PruneBars {
            trends: markets.clone(),
            ..prune(&Arc::default())
        };

        let deleted = use_case.execute().await.unwrap();

        assert_eq!(deleted, PruneBarsOutput { bars: 0, trends: 1 });
        assert_eq!(markets.trends_of_hour(kept - Duration::HOUR), None);
        assert!(markets.trends_of_hour(kept).is_some());
        markets.instruments.outage.set(true);
        assert_code(use_case.execute().await, MarketsError::UNAVAILABLE);
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let bars = Arc::new(FakeBars::default());
        bars.outage.set(true);
        assert_code(prune(&bars).execute().await, MarketsError::UNAVAILABLE);
    }
}
