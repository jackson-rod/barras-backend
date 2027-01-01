//! The jobs of the bars (BAR-34 plan S6, S7): `market_bars` keeps the hours and the days, and mends
//! what is missing of every interval; `prune_market_bars` deletes the bars too old to be kept, and
//! with them the old rankings of the trends and the old rates of the banks. Each writes through the
//! modules' use cases, by natural keys, so a run done twice is harmless.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use barras_adapter_jobs::{Job, JobError, Schedule};
use barras_bootstrap::with_sources;
use barras_indicators::application::PruneBankRates;
use barras_indicators::ports::BankRateStore;
use barras_kernel::{AppError, Clock};
use barras_markets::application::{KeepBars, ListSourcedInstruments, PruneBars};
use barras_markets::domain::bar_interval::BarInterval;
use barras_markets::ports::{BarStore, InstrumentStore, MarketSource, TrendStore};
use time::macros::time;
use tokio::time::sleep;
use tokio_util::sync::CancellationToken;

use crate::market_feed::SOURCE;
use crate::market_log::{LeftOut, NUMBER_REFUSED, PAIR_MISSING, warn_failed};

/// The code of a run of either job that failed.
const MARKET_BARS_FAILED: &str = "MARKET_BARS_FAILED";

/// What the job's lines name as their reading.
const READING: &str = "bars";

/// How far past the hour a run reads its first bar. For some 3 seconds Bitstamp gives the hour that
/// starts without the one that just closed, which would leave a gap until the next run.
const AFTER_THE_HOUR: time::Duration = time::Duration::seconds(10);

/// Writes the newest hours and days of each pair of Bitstamp, mends the gaps, and goes on with the
/// first fill, every hour.
pub struct KeepMarketBars {
    instruments: ListSourcedInstruments,
    clock: Arc<dyn Clock>,
    keep: KeepBars,
}

impl KeepMarketBars {
    pub fn new(
        instruments: Arc<dyn InstrumentStore>,
        source: Arc<dyn MarketSource>,
        bars: Arc<dyn BarStore>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            instruments: ListSourcedInstruments { instruments },
            clock: Arc::clone(&clock),
            keep: KeepBars {
                source,
                bars,
                clock,
                old_pages: KeepBars::OLD_PAGES,
            },
        }
    }

    async fn keep(&self) -> Result<(), JobError> {
        let now = self.clock.now();
        let ready = BarInterval::Hour.newest_start(now) + AFTER_THE_HOUR;
        if now < ready {
            sleep((ready - now).unsigned_abs()).await;
        }
        let failed = |error| JobError::with_source(MARKET_BARS_FAILED, error);
        let instruments = self.instruments.execute(SOURCE).await.map_err(failed)?;
        let report = self.keep.execute(&instruments).await.map_err(failed)?;
        LeftOut::new(READING, PAIR_MISSING).replace(&report.missing, &[]);
        LeftOut::new(READING, NUMBER_REFUSED).replace(&report.refused, &[]);
        warn_failed(READING, &report.failed);
        match report.failed.into_iter().next() {
            Some(first) => Err(failed(first.error)),
            None => Ok(()),
        }
    }
}

#[async_trait]
impl Job for KeepMarketBars {
    fn name(&self) -> &'static str {
        "market_bars"
    }

    fn schedule(&self) -> Schedule {
        Schedule::Every(Duration::from_secs(60 * 60))
    }

    /// Stops where it is once cancelled: what it wrote stays, whole pages, and the next run goes on.
    /// The runner records a run it cancelled as such, whatever its code.
    async fn run(&self, cancel: CancellationToken) -> Result<(), JobError> {
        let stopped = Err(JobError::new(MARKET_BARS_FAILED));
        cancel
            .run_until_cancelled(self.keep())
            .await
            .unwrap_or(stopped)
    }
}

/// Deletes the minutes older than 30 days, the hours older than 2 years, and the rankings of the
/// trends and the cuts of the banks' rates older than 400 days, each day at 03:30 in Bogotá. No
/// switch turns it off, so that the bars of a source switched off grow old too.
pub struct PruneMarketBars {
    bars: PruneBars,
    bank_rates: PruneBankRates,
}

impl PruneMarketBars {
    pub fn new(
        bars: Arc<dyn BarStore>,
        trends: Arc<dyn TrendStore>,
        bank_rates: Arc<dyn BankRateStore>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            bars: PruneBars {
                bars,
                trends,
                clock: Arc::clone(&clock),
            },
            bank_rates: PruneBankRates {
                rates: bank_rates,
                clock,
            },
        }
    }

    async fn prune_bars(&self) -> Result<(), JobError> {
        let deleted = self.bars.execute().await.map_err(not_deleted)?;
        tracing::info!(
            deleted = deleted.bars,
            trends = deleted.trends,
            "the bars too old to be kept were deleted"
        );
        Ok(())
    }

    async fn prune_bank_rates(&self) -> Result<(), JobError> {
        let deleted = self.bank_rates.execute().await.map_err(not_deleted)?;
        tracing::info!(deleted, "the bank rates too old to be kept were deleted");
        Ok(())
    }
}

/// Logs a deletion that failed, since the run names only the first, and gives the run's error.
fn not_deleted(error: impl AppError) -> JobError {
    tracing::warn!(
        code = error.code(),
        error = %with_sources(&error),
        "rows too old to be kept could not be deleted"
    );
    JobError::with_source(MARKET_BARS_FAILED, error)
}

#[async_trait]
impl Job for PruneMarketBars {
    fn name(&self) -> &'static str {
        "prune_market_bars"
    }

    fn schedule(&self) -> Schedule {
        Schedule::Daily(time!(03:30))
    }

    /// Short statements, which the shutdown does not cut: they get the runner's grace. A deletion
    /// that fails stops no other, and the run then fails (BAR-39 plan R12).
    async fn run(&self, _cancel: CancellationToken) -> Result<(), JobError> {
        let bars = self.prune_bars().await;
        let bank_rates = self.prune_bank_rates().await;
        bars.and(bank_rates)
    }
}

#[cfg(test)]
mod tests {
    use barras_adapter_jobs::{RetryPolicy, STANDARD_DEADLINE};
    use barras_indicators::domain::bank_rate::{AnnualRate, BankProduct, BankRate};
    use barras_indicators::testing::FakeBankRates;
    use barras_kernel::{FixedClock, Institution};
    use barras_markets::domain::instrument::Instrument;
    use barras_markets::domain::instrument_class::InstrumentClass::Crypto;
    use barras_markets::testing::{
        FakeBars, FakeInstruments, FakeMarkets, FakePair, FakeSource, sample,
    };
    use time::OffsetDateTime;
    use time::macros::{date, datetime};
    use tokio::time::Instant;

    use super::*;
    use crate::tests::support::logged;

    const NOW: OffsetDateTime = datetime!(2026-12-21 15:07:30 UTC);
    const LISTED: OffsetDateTime = datetime!(2026-12-21 10:00 UTC);

    struct Held {
        bitcoin: Instrument,
        instruments: Arc<FakeInstruments>,
        bars: Arc<FakeBars>,
    }

    /// A catalog of Bitcoin and Ether, and no bar yet.
    fn held() -> Held {
        let bitcoin = sample("BTC-USD", "Bitcoin", Crypto);
        let ether = sample("ETH-USD", "Ether", Crypto);
        Held {
            instruments: Arc::new(FakeInstruments::with([bitcoin.clone(), ether])),
            bitcoin,
            bars: Arc::new(FakeBars::default()),
        }
    }

    impl Held {
        fn job(&self, source: FakeSource) -> KeepMarketBars {
            KeepMarketBars::new(
                self.instruments.clone(),
                Arc::new(source),
                self.bars.clone(),
                Arc::new(FixedClock::new(NOW)),
            )
        }

        /// How long a run that starts at `now` waits before it has read and written its bars.
        async fn waited(&self, now: OffsetDateTime) -> Duration {
            let job = KeepMarketBars::new(
                self.instruments.clone(),
                Arc::new(FakeSource::with([
                    ("btcusd", FakePair::listed_at(LISTED)),
                    ("ethusd", FakePair::listed_at(LISTED)),
                ])),
                self.bars.clone(),
                Arc::new(FixedClock::new(now)),
            );
            let started = Instant::now();
            job.run(CancellationToken::new()).await.unwrap();
            started.elapsed()
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_run_reads_no_bar_before_10_seconds_past_the_hour() {
        let on_the_hour = datetime!(2026-12-21 15:00 UTC);
        let after = |seconds| on_the_hour + time::Duration::seconds(seconds);

        assert_eq!(held().waited(on_the_hour).await, Duration::from_secs(10));
        assert_eq!(held().waited(after(4)).await, Duration::from_secs(6));
        assert_eq!(held().waited(after(10)).await, Duration::ZERO);
        assert_eq!(held().waited(after(3_599)).await, Duration::ZERO);
    }

    #[tokio::test(start_paused = true)]
    async fn a_run_cancelled_as_it_waits_for_the_hour_ends_at_once() {
        let held = held();
        let job = KeepMarketBars::new(
            held.instruments.clone(),
            Arc::new(FakeSource::default()),
            held.bars.clone(),
            Arc::new(FixedClock::new(datetime!(2026-12-21 15:00 UTC))),
        );
        let cancel = CancellationToken::new();
        cancel.cancel();
        let started = Instant::now();

        let ran = job.run(cancel).await;

        assert_eq!(ran.unwrap_err().code(), "MARKET_BARS_FAILED");
        assert_eq!(started.elapsed(), Duration::ZERO);
    }

    #[test]
    fn the_bars_are_kept_every_hour_and_pruned_each_day_at_half_past_3_with_the_standard_policy() {
        let held = held();
        let keep = held.job(FakeSource::default());
        let prune = PruneMarketBars::new(
            held.bars.clone(),
            Arc::new(FakeMarkets::default()),
            Arc::new(FakeBankRates::default()),
            Arc::new(FixedClock::new(NOW)),
        );

        let jobs: [&dyn Job; 2] = [&keep, &prune];
        assert_eq!(
            jobs.map(|job| (job.name(), job.schedule())),
            [
                ("market_bars", Schedule::Every(Duration::from_secs(60 * 60))),
                ("prune_market_bars", Schedule::Daily(time!(03:30))),
            ]
        );
        for job in jobs {
            assert_eq!(job.retry_policy(), RetryPolicy::STANDARD);
            assert_eq!(job.deadline(), STANDARD_DEADLINE);
        }
    }

    #[tokio::test]
    async fn a_pair_the_source_no_longer_knows_is_a_warning_and_no_failure() {
        let held = held();
        let job = held.job(FakeSource::with([("btcusd", FakePair::listed_at(LISTED))]));

        let (ran, _, lines) = logged(job.run(CancellationToken::new())).await;

        ran.unwrap();
        assert_eq!(held.bars.of(held.bitcoin.id, BarInterval::Hour).len(), 6);
        let [line] = lines.as_slice() else {
            panic!("not one line: {lines:?}");
        };
        assert_eq!(line["fields"]["symbol"], "ETH-USD");
        assert_eq!(line["fields"]["code"], "MARKET_PAIR_MISSING");
    }

    #[tokio::test]
    async fn a_pair_whose_bars_could_not_be_read_fails_the_run_once_the_others_ran() {
        let held = held();
        let failing = FakePair {
            fails: vec![BarInterval::Minute],
            ..FakePair::listed_at(LISTED)
        };
        let job = held.job(FakeSource::with([
            ("btcusd", FakePair::listed_at(LISTED)),
            ("ethusd", failing),
        ]));

        let (ran, _, lines) = logged(job.run(CancellationToken::new())).await;

        assert_eq!(ran.unwrap_err().code(), "MARKET_BARS_FAILED");
        assert!(
            !held
                .bars
                .of(held.bitcoin.id, BarInterval::Minute)
                .is_empty()
        );
        let [line] = lines.as_slice() else {
            panic!("not one line: {lines:?}");
        };
        assert_eq!(line["fields"]["symbol"], "ETH-USD");
        assert_eq!(line["fields"]["code"], "MARKET_SOURCE_FAILED");
    }

    #[tokio::test]
    async fn a_store_that_is_down_fails_either_job() {
        let held = held();
        held.bars.outage.set(true);
        let prune = PruneMarketBars::new(
            held.bars.clone(),
            Arc::new(FakeMarkets::default()),
            Arc::new(FakeBankRates::default()),
            Arc::new(FixedClock::new(NOW)),
        );

        for job in [&held.job(FakeSource::default()) as &dyn Job, &prune] {
            let error = job.run(CancellationToken::new()).await.unwrap_err();
            assert_eq!(error.code(), "MARKET_BARS_FAILED", "{}", job.name());
        }
        held.instruments.outage.set(true);
        let error = held
            .job(FakeSource::default())
            .run(CancellationToken::new())
            .await
            .unwrap_err();
        assert_eq!(error.code(), "MARKET_BARS_FAILED");
    }

    #[tokio::test]
    async fn bars_and_bank_rates_are_deleted_whichever_of_them_fails() {
        // 401 days before Bogotá's day, one past the last cut kept.
        let old = BankRate {
            institution: Institution::Nu,
            product: BankProduct::Savings,
            cut_date: date!(2025 - 11 - 15),
            rate: AnnualRate::new(8.into()).unwrap(),
        };
        for (bars_down, rates_down) in [(false, false), (true, false), (false, true)] {
            let (bars, rates) = (
                Arc::new(FakeBars::default()),
                Arc::new(FakeBankRates::default()),
            );
            rates.hold(&[old]);
            bars.outage.set(bars_down);
            rates.outage.set(rates_down);
            let job = PruneMarketBars::new(
                bars,
                Arc::new(FakeMarkets::default()),
                rates.clone(),
                Arc::new(FixedClock::new(NOW)),
            );

            let (ran, _, lines) = logged(job.run(CancellationToken::new())).await;

            let failed = bars_down || rates_down;
            let code = ran.err().map(|error| error.code());
            assert_eq!(code, failed.then_some("MARKET_BARS_FAILED"));
            assert_eq!(rates.kept().len(), usize::from(rates_down));
            // A line for each of the two, the bars' first.
            let level = |down| if down { "WARN" } else { "INFO" };
            let levels: Vec<_> = lines.iter().map(|line| &line["level"]).collect();
            assert_eq!(levels, [level(bars_down), level(rates_down)]);
            if !rates_down {
                assert_eq!(lines[1]["fields"]["deleted"], 1);
            }
        }
    }

    #[tokio::test]
    async fn a_cancelled_run_stops_and_writes_nothing_more() {
        let held = held();
        let job = held.job(FakeSource::with([("btcusd", FakePair::listed_at(LISTED))]));
        let cancel = CancellationToken::new();
        cancel.cancel();

        let error = job.run(cancel).await.unwrap_err();

        assert_eq!(error.code(), "MARKET_BARS_FAILED");
        assert!(held.bars.saves().is_empty());
    }
}
