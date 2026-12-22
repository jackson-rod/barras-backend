//! The jobs of the bars (BAR-34 plan S6, S7): `market_bars` keeps the hours and the days, and mends
//! what is missing of every interval; `prune_market_bars` deletes the bars too old to be kept. Each
//! writes through markets' use cases, by the bars' natural key, so a run done twice is harmless.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use barras_adapter_jobs::{Job, JobError, Schedule};
use barras_kernel::Clock;
use barras_markets::application::{KeepBars, ListSourcedInstruments, PruneBars};
use barras_markets::ports::{BarStore, InstrumentStore, MarketSource};
use time::macros::time;
use tokio_util::sync::CancellationToken;

use crate::market_feed::SOURCE;
use crate::market_log::{LeftOut, NUMBER_REFUSED, PAIR_MISSING, warn_failed};

/// The code of a run of either job that failed.
const MARKET_BARS_FAILED: &str = "MARKET_BARS_FAILED";

/// What the job's lines name as their reading.
const READING: &str = "bars";

/// Writes the newest hours and days of each pair of Bitstamp, and mends the gaps, every hour.
pub struct KeepMarketBars {
    instruments: ListSourcedInstruments,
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
            keep: KeepBars {
                source,
                bars,
                clock,
            },
        }
    }

    async fn keep(&self) -> Result<(), JobError> {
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

/// Deletes the minutes older than 30 days and the hours older than 2 years, each day at 03:30 in
/// Bogotá. No switch turns it off, so that the bars of a source switched off grow old too.
pub struct PruneMarketBars {
    prune: PruneBars,
}

impl PruneMarketBars {
    pub fn new(bars: Arc<dyn BarStore>, clock: Arc<dyn Clock>) -> Self {
        Self {
            prune: PruneBars { bars, clock },
        }
    }
}

#[async_trait]
impl Job for PruneMarketBars {
    fn name(&self) -> &'static str {
        "prune_market_bars"
    }

    fn schedule(&self) -> Schedule {
        Schedule::Daily(time!(03:30))
    }

    /// Short statements, which the shutdown does not cut: they get the runner's grace.
    async fn run(&self, _cancel: CancellationToken) -> Result<(), JobError> {
        let deleted = self
            .prune
            .execute()
            .await
            .map_err(|error| JobError::with_source(MARKET_BARS_FAILED, error))?;
        tracing::info!(deleted, "the bars too old to be kept were deleted");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use barras_adapter_jobs::{RetryPolicy, STANDARD_DEADLINE};
    use barras_kernel::FixedClock;
    use barras_markets::domain::bar_interval::BarInterval;
    use barras_markets::domain::instrument::Instrument;
    use barras_markets::domain::instrument_class::InstrumentClass::Crypto;
    use barras_markets::testing::{FakeBars, FakeInstruments, FakePair, FakeSource, sample};
    use time::OffsetDateTime;
    use time::macros::datetime;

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
    }

    #[test]
    fn the_bars_are_kept_every_hour_and_pruned_each_day_at_half_past_3_with_the_standard_policy() {
        let held = held();
        let keep = held.job(FakeSource::default());
        let prune = PruneMarketBars::new(held.bars.clone(), Arc::new(FixedClock::new(NOW)));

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
        let prune = PruneMarketBars::new(held.bars.clone(), Arc::new(FixedClock::new(NOW)));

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
