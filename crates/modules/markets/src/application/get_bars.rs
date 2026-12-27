//! `GetBars`: an instrument's chart (BAR-32 spec §3.8, §3.17; BAR-36 plan R3, R4; BAR-56 plan
//! R1 to R3).

use std::sync::Arc;

use barras_kernel::{Clock, Entitlements, InstrumentId};

use crate::domain::bar::BarSeries;
use crate::domain::chart::{Chart, ChartBars};
use crate::domain::errors::MarketsError;
use crate::ports::BarStore;

/// What `GetBars` is asked: whose chart, of which bars, and what the person who asks may see.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GetBarsInput {
    pub instrument: InstrumentId,
    pub chart: Chart,
    pub entitlements: Entitlements,
}

/// The bars of an instrument, listed or delisted, of a chart, whole. The plan is judged first,
/// then the day a month ends at, and both before anything is read.
pub struct GetBars {
    pub bars: Arc<dyn BarStore>,
    pub clock: Arc<dyn Clock>,
}

impl GetBars {
    pub async fn execute(&self, input: GetBarsInput) -> Result<BarSeries, MarketsError> {
        let now = self.clock.now();
        let lacks = |feature| !input.entitlements.allows(feature, now);
        if input.chart.feature().is_some_and(lacks) {
            return Err(MarketsError::PlanRequired);
        }
        let series = match input.chart.bars(now)? {
            ChartBars::Span(interval, starts) => {
                self.bars.series(input.instrument, interval, starts).await?
            }
            ChartBars::Every { daily_from } => {
                self.bars.whole_series(input.instrument, daily_from).await?
            }
        };
        series.ok_or(MarketsError::InstrumentNotFound)
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::{Currency, FixedClock, Plan};
    use time::macros::{date, datetime};
    use time::{Duration, OffsetDateTime};

    use super::*;
    use crate::application::tests::assert_code;
    use crate::domain::bar::{InstrumentBar, SeriesInterval};
    use crate::domain::bar_interval::BarInterval;
    use crate::domain::bar_range::BarRange;
    use crate::domain::instrument_class::InstrumentClass::{Crypto, Stocks};
    use crate::testing::{FakeBars, sample, sample_bar};

    const NOW: OffsetDateTime = datetime!(2026-12-22 15:00 UTC);

    async fn chart(
        bars: &Arc<FakeBars>,
        instrument: InstrumentId,
        chart: Chart,
        entitlements: Entitlements,
    ) -> Result<BarSeries, MarketsError> {
        let use_case = GetBars {
            bars: bars.clone(),
            clock: Arc::new(FixedClock::new(NOW)),
        };
        let input = GetBarsInput {
            instrument,
            chart,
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

            let series = chart(&bars, bitcoin.id, Chart::Back(range), pro());
            let series = series.await.unwrap();

            assert_eq!(
                (series.currency, series.interval),
                (Currency::USD, SeriesInterval::Kept(interval))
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

        for range in [BarRange::Day, BarRange::All] {
            let range = Chart::Back(range);
            let series = chart(&bars, stock.id, range, pro()).await.unwrap();
            assert_eq!((series.currency, series.bars), (Currency::COP, vec![]));

            let unknown = chart(&bars, InstrumentId::generate(), range, pro()).await;
            assert_code(unknown, MarketsError::INSTRUMENT_NOT_FOUND);
        }
    }

    #[tokio::test]
    async fn lite_sees_the_day_the_week_and_the_month_and_the_plan_is_judged_before_the_store() {
        let bitcoin = sample("BTC-USD", "Bitcoin", Crypto);
        let bars = Arc::new(FakeBars::over([&bitcoin]));
        let ended = Entitlements::new(Plan::Pro, Some(NOW));
        let trial = Entitlements::new(Plan::Pro, Some(NOW + Duration::SECOND));
        for range in [BarRange::Day, BarRange::Week, BarRange::Month] {
            let seen = chart(&bars, bitcoin.id, Chart::Back(range), Entitlements::lite());
            assert!(seen.await.is_ok(), "{range:?}");
        }
        let of_pro = [
            Chart::Back(BarRange::Year),
            Chart::Back(BarRange::All),
            Chart::MonthBefore(date!(2026 - 03 - 15)),
        ];
        for range in of_pro {
            assert!(chart(&bars, bitcoin.id, range, trial).await.is_ok());
        }
        bars.outage.set(true);
        // A day out of its bounds too: the plan comes first.
        for range in of_pro
            .into_iter()
            .chain([Chart::MonthBefore(date!(2000 - 01 - 01))])
        {
            for entitlements in [Entitlements::lite(), ended] {
                let refused = chart(&bars, InstrumentId::generate(), range, entitlements).await;
                assert_code(refused, MarketsError::PLAN_REQUIRED);
            }
        }
    }

    #[tokio::test]
    async fn a_month_before_a_day_holds_the_hours_that_end_where_it_starts() {
        let bitcoin = sample("BTC-USD", "Bitcoin", Crypto);
        let bars = Arc::new(FakeBars::over([&bitcoin]));
        let end = datetime!(2025-03-15 05:00 UTC);
        let hours = [
            end - Duration::days(30) - Duration::HOUR,
            end - Duration::days(30),
            end - Duration::HOUR,
            end,
        ];
        let given = hours.map(|start| InstrumentBar {
            instrument: bitcoin.id,
            bar: sample_bar(BarInterval::Hour, start),
        });
        bars.save(&given).await.unwrap();

        let month = Chart::MonthBefore(date!(2025 - 03 - 15));
        let series = chart(&bars, bitcoin.id, month, pro()).await.unwrap();
        let starts: Vec<_> = series.bars.iter().map(|bar| bar.starts_at()).collect();
        assert_eq!(starts, hours[1..3]);

        bars.outage.set(true);
        let late = Chart::MonthBefore(date!(2026 - 12 - 24));
        let refused = chart(&bars, bitcoin.id, late, pro()).await;
        assert_code(refused, MarketsError::CHART_DATE_NOT_VALID);
    }

    #[tokio::test]
    async fn everything_goes_by_days_up_to_1000_and_by_weeks_of_bogota_past_them() {
        let bitcoin = sample("BTC-USD", "Bitcoin", Crypto);
        let bars = Arc::new(FakeBars::over([&bitcoin]));
        let today = BarInterval::Day.newest_start(NOW);
        let days = |back: std::ops::Range<i64>| {
            let bar = |back| InstrumentBar {
                instrument: bitcoin.id,
                bar: sample_bar(BarInterval::Day, today - Duration::days(back)),
            };
            back.map(bar).collect::<Vec<_>>()
        };
        let all = Chart::Back(BarRange::All);
        bars.save(&days(0..1_000)).await.unwrap();
        let daily = chart(&bars, bitcoin.id, all, pro()).await.unwrap();
        assert_eq!(daily.interval, SeriesInterval::Kept(BarInterval::Day));
        assert_eq!(daily.bars.len(), 1_000);

        bars.save(&days(1_000..1_001)).await.unwrap();
        let weekly = chart(&bars, bitcoin.id, all, pro()).await.unwrap();
        assert_eq!(weekly.interval, SeriesInterval::Week);
        // The first day is Wednesday the 27th of March of 2024, and today a Tuesday.
        let volumes = weekly.bars.iter().map(|bar| bar.figures().volume.decimal());
        let volumes: Vec<_> = volumes.collect();
        assert_eq!((volumes[0], volumes[1]), (5.into(), 7.into()));
        assert_eq!(volumes.last(), Some(&2.into()));
        let first = weekly.bars[0].starts_at();
        assert_eq!(first, datetime!(2024-03-25 05:00 UTC));
        assert_eq!(volumes.len(), 144);
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let bars = Arc::new(FakeBars::default());
        bars.outage.set(true);
        let day = Chart::Back(BarRange::Day);
        let result = chart(&bars, InstrumentId::generate(), day, pro()).await;
        assert_code(result, MarketsError::UNAVAILABLE);
    }
}
