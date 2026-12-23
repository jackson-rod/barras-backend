//! `GetBars`: an instrument's chart (BAR-32 spec §3.8, §3.17; BAR-36 plan R3, R4).

use std::sync::Arc;

use barras_kernel::{Clock, Entitlements, InstrumentId};

use crate::domain::bar::BarSeries;
use crate::domain::bar_range::BarRange;
use crate::domain::errors::MarketsError;
use crate::ports::BarStore;

/// What `GetBars` is asked: whose chart, how far back, and what the person who asks may see.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GetBarsInput {
    pub instrument: InstrumentId,
    pub range: BarRange,
    pub entitlements: Entitlements,
}

/// The bars of an instrument, listed or delisted, over a range back from now, whole. The plan is
/// judged before anything is read.
pub struct GetBars {
    pub bars: Arc<dyn BarStore>,
    pub clock: Arc<dyn Clock>,
}

impl GetBars {
    pub async fn execute(&self, input: GetBarsInput) -> Result<BarSeries, MarketsError> {
        let now = self.clock.now();
        let lacks = |feature| !input.entitlements.allows(feature, now);
        if input.range.feature().is_some_and(lacks) {
            return Err(MarketsError::PlanRequired);
        }
        let (interval, after) = (input.range.interval(), input.range.starts_after(now));
        self.bars
            .series(input.instrument, interval, after)
            .await?
            .ok_or(MarketsError::InstrumentNotFound)
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::{Currency, FixedClock, Plan};
    use time::macros::datetime;
    use time::{Duration, OffsetDateTime};

    use super::*;
    use crate::application::tests::assert_code;
    use crate::domain::bar::InstrumentBar;
    use crate::domain::bar_interval::BarInterval;
    use crate::domain::instrument_class::InstrumentClass::{Crypto, Stocks};
    use crate::testing::{FakeBars, sample, sample_bar};

    const NOW: OffsetDateTime = datetime!(2026-12-22 15:00 UTC);

    async fn chart(
        bars: &Arc<FakeBars>,
        instrument: InstrumentId,
        range: BarRange,
        entitlements: Entitlements,
    ) -> Result<BarSeries, MarketsError> {
        let use_case = GetBars {
            bars: bars.clone(),
            clock: Arc::new(FixedClock::new(NOW)),
        };
        let input = GetBarsInput {
            instrument,
            range,
            entitlements,
        };
        use_case.execute(input).await
    }

    fn pro() -> Entitlements {
        Entitlements::new(Plan::Pro, None)
    }

    #[tokio::test]
    async fn a_chart_holds_the_bars_of_its_interval_after_its_start_oldest_first() {
        let bitcoin = sample("BTC-USD", "Bitcoin", Crypto);
        let bars = Arc::new(FakeBars::over([&bitcoin]));
        let days = Duration::days;
        for (range, interval, window) in [
            (BarRange::Day, BarInterval::Minute, days(1)),
            (BarRange::Week, BarInterval::Hour, days(7)),
            (BarRange::Month, BarInterval::Hour, days(30)),
            (BarRange::Year, BarInterval::Day, days(366)),
        ] {
            let first = NOW - window + interval.duration();
            let given = [NOW - window, NOW, first].map(|start| InstrumentBar {
                instrument: bitcoin.id,
                bar: sample_bar(interval, start),
            });
            bars.save(&given).await.unwrap();

            let series = chart(&bars, bitcoin.id, range, pro()).await.unwrap();

            assert_eq!(
                (series.currency, series.interval),
                (Currency::USD, interval)
            );
            let oldest = series.bars.first().map(|bar| bar.starts_at());
            let newest = series.bars.last().map(|bar| bar.starts_at());
            assert_eq!((oldest, newest), (Some(first), Some(NOW)), "{range:?}");
        }
    }

    #[tokio::test]
    async fn an_instrument_without_bars_has_an_empty_chart_and_an_id_of_none_is_not_found() {
        let stock = sample("ECOPETROL", "Ecopetrol", Stocks);
        let bars = Arc::new(FakeBars::over([&stock]));

        let series = chart(&bars, stock.id, BarRange::Day, pro()).await.unwrap();
        assert_eq!((series.currency, series.bars), (Currency::COP, vec![]));

        let unknown = chart(&bars, InstrumentId::generate(), BarRange::Day, pro()).await;
        assert_code(unknown, MarketsError::INSTRUMENT_NOT_FOUND);
    }

    #[tokio::test]
    async fn lite_sees_the_day_and_the_week_and_the_plan_is_judged_before_the_store() {
        let bitcoin = sample("BTC-USD", "Bitcoin", Crypto);
        let bars = Arc::new(FakeBars::over([&bitcoin]));
        let ended = Entitlements::new(Plan::Pro, Some(NOW));
        let trial = Entitlements::new(Plan::Pro, Some(NOW + Duration::SECOND));
        for range in [BarRange::Day, BarRange::Week] {
            let seen = chart(&bars, bitcoin.id, range, Entitlements::lite()).await;
            assert!(seen.is_ok(), "{range:?}");
        }
        for range in [BarRange::Month, BarRange::Year] {
            assert!(chart(&bars, bitcoin.id, range, trial).await.is_ok());
        }
        bars.outage.set(true);
        for range in [BarRange::Month, BarRange::Year] {
            for entitlements in [Entitlements::lite(), ended] {
                let refused = chart(&bars, InstrumentId::generate(), range, entitlements).await;
                assert_code(refused, MarketsError::PLAN_REQUIRED);
            }
        }
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let bars = Arc::new(FakeBars::default());
        bars.outage.set(true);
        let result = chart(&bars, InstrumentId::generate(), BarRange::Day, pro()).await;
        assert_code(result, MarketsError::UNAVAILABLE);
    }
}
