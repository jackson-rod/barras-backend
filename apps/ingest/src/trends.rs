//! The job of the trends (BAR-38 plan, task 4): `trend_scores` ranks the instruments by what is
//! happening to them, through markets' use case, with the headlines news counts.

use std::collections::HashMap;
use std::num::NonZeroU8;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use barras_adapter_jobs::{Job, JobError, RetryPolicy, Schedule};
use barras_bootstrap::with_sources;
use barras_kernel::{AppError, Clock, InstrumentId};
use barras_markets::application::{ScoreTrends, TopChange};
use barras_markets::domain::errors::MarketsError;
use barras_markets::ports::{HeadlineCounts, TrendPublisher, TrendStore};
use barras_news::application::CountTaggedHeadlines;
use barras_news::ports::HeadlineStore;
use time::OffsetDateTime;
use tokio_util::sync::CancellationToken;

/// The code of a run that failed.
const TREND_SCORES_FAILED: &str = "TREND_SCORES_FAILED";

/// How often the instruments are ranked.
const EVERY: Duration = Duration::from_secs(60);

/// The most a run takes, inside its minute.
const DEADLINE: Duration = Duration::from_secs(50);

/// Ranks the instruments every minute, whatever sources are switched on: without a quote of the
/// last 24 hours the ranking is empty (BAR-38 plan R10, R12). A run replaces the ranking of the one before, so one
/// done twice is harmless.
pub struct TrendScores {
    score: ScoreTrends,
}

impl TrendScores {
    /// The job that keeps the ranking in `trends`, counting the news in `headlines`, and tells
    /// `publisher` of a new top, at the time `clock` gives.
    pub fn new(
        trends: Arc<dyn TrendStore>,
        headlines: Arc<dyn HeadlineStore>,
        publisher: Arc<dyn TrendPublisher>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            score: ScoreTrends::new(
                trends,
                Arc::new(NewsCounts(CountTaggedHeadlines { headlines })),
                publisher,
                clock,
            ),
        }
    }
}

#[async_trait]
impl Job for TrendScores {
    fn name(&self) -> &'static str {
        "trend_scores"
    }

    fn schedule(&self) -> Schedule {
        Schedule::Every(EVERY)
    }

    /// One try: the next minute's run is its retry.
    fn retry_policy(&self) -> RetryPolicy {
        RetryPolicy::new(EVERY, EVERY, NonZeroU8::MIN)
    }

    fn deadline(&self) -> Duration {
        DEADLINE
    }

    /// Two reads, one transaction and one publish, which the shutdown does not cut: they get the
    /// runner's grace, and an abort leaves the ranking whole or as it was. A top that could not be
    /// published fails no run, and the next one tells it (BAR-38 plan R7).
    async fn run(&self, _cancel: CancellationToken) -> Result<(), JobError> {
        let output = self
            .score
            .execute()
            .await
            .map_err(|error| JobError::with_source(TREND_SCORES_FAILED, error))?;
        if let TopChange::Unpublished(error) = &output.top {
            tracing::warn!(
                code = error.code(),
                error = %with_sources(error),
                "the top of the trends was not published"
            );
        }
        tracing::info!(
            scored = output.scored,
            published = matches!(output.top, TopChange::Published),
            "the trends were scored"
        );
        Ok(())
    }
}

/// Markets' `HeadlineCounts`, bridged to the headlines news keeps (BAR-32 spec §3.2): a module
/// depends on no other, so the composition root hands the call over.
struct NewsCounts(CountTaggedHeadlines);

#[async_trait]
impl HeadlineCounts for NewsCounts {
    async fn since(
        &self,
        published_after: OffsetDateTime,
    ) -> Result<HashMap<InstrumentId, u32>, MarketsError> {
        let counts = self.0.execute(published_after).await;
        counts.map_err(|error| MarketsError::Unavailable(Box::new(error)))
    }
}

#[cfg(test)]
mod tests {
    use std::error::Error as _;

    use barras_kernel::FixedClock;
    use barras_markets::domain::instrument_class::InstrumentClass::Crypto;
    use barras_markets::ports::QuoteStore;
    use barras_markets::testing::{
        FakeInstruments, FakeMarkets, FakeTrendPublisher, sample, sample_quote,
    };
    use barras_news::domain::errors::NewsError;
    use barras_news::testing::FakeHeadlines;
    use time::macros::datetime;

    use super::*;

    const NOW: OffsetDateTime = datetime!(2026-12-23 20:05 UTC);

    /// The job over a catalog of Bitcoin alone, quoted now.
    async fn job(headlines: FakeHeadlines) -> (Arc<FakeMarkets>, TrendScores) {
        let bitcoin = sample("BTC-USD", "Bitcoin", Crypto);
        let quote = sample_quote(bitcoin.id, 88_250, NOW);
        let markets = Arc::new(FakeMarkets::of(FakeInstruments::with([bitcoin])));
        markets.quotes.save(&[quote]).await.unwrap();
        let job = TrendScores::new(
            markets.clone(),
            Arc::new(headlines),
            Arc::new(FakeTrendPublisher::default()),
            Arc::new(FixedClock::new(NOW)),
        );
        (markets, job)
    }

    #[tokio::test]
    async fn it_runs_once_every_minute_for_50_seconds_at_most() {
        let (_, job) = job(FakeHeadlines::default()).await;

        assert_eq!(job.name(), "trend_scores");
        assert_eq!(job.schedule(), Schedule::Every(Duration::from_secs(60)));
        assert_eq!(job.deadline(), Duration::from_secs(50));
        assert_eq!(job.retry_policy().tries(), NonZeroU8::MIN);
    }

    #[tokio::test]
    async fn news_that_is_down_fails_the_run_as_trend_scores_failed_and_keeps_why() {
        let headlines = FakeHeadlines::default();
        headlines.outage.set(true);
        let (markets, job) = job(headlines).await;

        let error = job.run(CancellationToken::new()).await.unwrap_err();

        assert_eq!(error.code(), "TREND_SCORES_FAILED");
        let cause = error.source().unwrap();
        assert!(cause.is::<MarketsError>(), "{cause}");
        assert!(cause.source().unwrap().is::<NewsError>(), "{cause}");
        assert_eq!(markets.list(1).await.unwrap(), []);
    }
}
