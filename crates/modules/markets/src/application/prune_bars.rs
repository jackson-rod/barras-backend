//! `PruneBars`: the bars too old to be kept, deleted (BAR-34 plan S4, S7).

use std::sync::Arc;

use barras_kernel::Clock;

use crate::domain::bar_interval::BarInterval;
use crate::domain::errors::MarketsError;
use crate::ports::BarStore;

/// Deletes, of every instrument that has a bar, those each interval no longer keeps, and answers
/// how many they were. A delisted instrument's grow old too, so it asks the bars, not the catalog.
/// It stops at the first failure: what it deleted stays deleted, and its next run goes on.
pub struct PruneBars {
    pub bars: Arc<dyn BarStore>,
    pub clock: Arc<dyn Clock>,
}

impl PruneBars {
    pub async fn execute(&self) -> Result<u64, MarketsError> {
        let now = self.clock.now();
        let mut deleted = 0;
        for instrument in self.bars.instruments().await? {
            for interval in BarInterval::ALL {
                if let Some(oldest) = interval.oldest_kept(now) {
                    deleted += self.bars.prune(instrument, interval, oldest).await?;
                }
            }
        }
        Ok(deleted)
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
    use crate::testing::{FakeBars, sample_bar};

    const NOW: OffsetDateTime = datetime!(2026-12-21 08:30 UTC);

    fn prune(bars: &Arc<FakeBars>) -> PruneBars {
        PruneBars {
            bars: bars.clone(),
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

        assert_eq!(prune(&bars).execute().await.unwrap(), 4);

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
        assert_eq!(prune(&bars).execute().await.unwrap(), 0);
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let bars = Arc::new(FakeBars::default());
        bars.outage.set(true);
        assert_code(prune(&bars).execute().await, MarketsError::UNAVAILABLE);
    }
}
