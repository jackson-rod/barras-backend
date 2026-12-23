//! The job of the headlines (BAR-37 plan, task 5): `news_el_espectador` reads El Espectador's feed
//! and keeps what is new in it, through news' use case, each headline tagged with the instruments
//! whose aliases, which markets keeps, its title holds.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use barras_adapter_jobs::{Job, JobError, Schedule};
use barras_kernel::{AppError, Clock};
use barras_markets::application::ListAliases;
use barras_markets::ports::InstrumentStore;
use barras_news::application::RecordHeadlines;
use barras_news::domain::errors::NewsError;
use barras_news::domain::tagging::InstrumentAlias;
use barras_news::ports::{HeadlineSource, HeadlineStore, InstrumentAliases};
use tokio_util::sync::CancellationToken;

/// How often the feed is read.
const EVERY: Duration = Duration::from_secs(5 * 60);

/// The most a run takes, well inside its 5 minutes.
const DEADLINE: Duration = Duration::from_secs(60);

/// Keeps the new headlines of El Espectador's feed, every 5 minutes. It writes by link, so a run
/// done twice changes nothing.
pub struct ElEspectadorNews {
    record: RecordHeadlines,
}

impl ElEspectadorNews {
    /// The job that reads `feed` and keeps its headlines in `headlines`, tagged by the aliases of
    /// `instruments`, at the time `clock` gives.
    pub fn new(
        feed: Arc<dyn HeadlineSource>,
        instruments: Arc<dyn InstrumentStore>,
        headlines: Arc<dyn HeadlineStore>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            record: RecordHeadlines {
                source: feed,
                aliases: Arc::new(CatalogAliases(ListAliases { instruments })),
                headlines,
                clock,
            },
        }
    }
}

#[async_trait]
impl Job for ElEspectadorNews {
    fn name(&self) -> &'static str {
        "news_el_espectador"
    }

    fn schedule(&self) -> Schedule {
        Schedule::Every(EVERY)
    }

    fn deadline(&self) -> Duration {
        DEADLINE
    }

    /// One fetch and one statement, which the runner's abort, 2 seconds after it cancels a run,
    /// leaves whole or undone. A run whose every item was refused fails, and its error, which the
    /// runner logs, counts them by code.
    async fn run(&self, _cancel: CancellationToken) -> Result<(), JobError> {
        let recorded = self
            .record
            .execute()
            .await
            .map_err(|error| JobError::with_source(error.code(), error))?;
        if recorded.unread > 0 {
            tracing::warn!(
                count = recorded.unread,
                "items of the feed were left unread"
            );
        }
        for (reason, count) in recorded.refused {
            tracing::warn!(code = reason.code(), count, "headlines were left out");
        }
        tracing::info!(stored = recorded.stored, "the new headlines were stored");
        Ok(())
    }
}

/// News' `InstrumentAliases`, bridged to the catalog markets keeps (BAR-32 spec §3.2): a module
/// depends on no other, so the composition root hands the call over, and the answer back in news'
/// terms.
struct CatalogAliases(ListAliases);

#[async_trait]
impl InstrumentAliases for CatalogAliases {
    async fn all(&self) -> Result<Vec<InstrumentAlias>, NewsError> {
        let aliases = self.0.execute().await;
        let aliases = aliases.map_err(|error| NewsError::Unavailable(Box::new(error)))?;
        let in_news_terms = aliases.into_iter().map(|named| InstrumentAlias {
            instrument: named.instrument,
            alias: named.alias.as_str().to_owned(),
        });
        Ok(in_news_terms.collect())
    }
}

#[cfg(test)]
mod tests {
    use std::error::Error as _;

    use barras_adapter_jobs::RetryPolicy;
    use barras_kernel::FixedClock;
    use barras_markets::domain::errors::MarketsError;
    use barras_markets::domain::instrument_class::InstrumentClass::Crypto;
    use barras_markets::testing::{FakeInstruments, alias, sample};
    use barras_news::testing::{FakeFeed, FakeHeadlines, item};
    use serde_json::json;
    use time::OffsetDateTime;
    use time::macros::datetime;

    use super::*;
    use crate::tests::support::logged;

    const NOW: OffsetDateTime = datetime!(2026-12-23 15:00 UTC);
    const TODAY: &str = "Wed, 23 Dec 2026 14:00:00 +0000";

    /// The job over a feed of one headline, which names Bitcoin.
    fn job(instruments: FakeInstruments, headlines: &Arc<FakeHeadlines>) -> ElEspectadorNews {
        let feed = FakeFeed::with([item("¿Bitcóin?", "economia/bitcoin/", TODAY)]);
        job_over(feed, instruments, headlines)
    }

    fn job_over(
        feed: FakeFeed,
        instruments: FakeInstruments,
        headlines: &Arc<FakeHeadlines>,
    ) -> ElEspectadorNews {
        ElEspectadorNews::new(
            Arc::new(feed),
            Arc::new(instruments),
            headlines.clone(),
            Arc::new(FixedClock::new(NOW)),
        )
    }

    #[test]
    fn it_runs_every_5_minutes_for_a_minute_at_most_with_the_standard_retries() {
        let job = job(FakeInstruments::default(), &Arc::default());

        assert_eq!(job.name(), "news_el_espectador");
        assert_eq!(job.schedule(), Schedule::Every(Duration::from_secs(300)));
        assert_eq!(job.deadline(), Duration::from_secs(60));
        assert_eq!(job.retry_policy(), RetryPolicy::STANDARD);
    }

    #[tokio::test]
    async fn a_headline_is_tagged_with_the_instrument_whose_alias_its_title_holds() {
        let bitcoin = sample("BTC-USD", "Bitcoin", Crypto);
        let ether = sample("ETH-USD", "Ether", Crypto);
        let catalog = FakeInstruments::with([bitcoin.clone(), ether.clone()])
            .and_aliases([alias(&bitcoin, "bitcoin"), alias(&ether, "ether")]);
        let headlines = Arc::default();

        // Logged, though no line is read: under `cargo test`, a run without a subscriber can turn
        // its line off for the test beside it that reads one.
        let job = job(catalog, &headlines);
        let (run, _, _) = logged(job.run(CancellationToken::new())).await;
        run.unwrap();

        let kept = headlines.newest(None, None, 2).await.unwrap();
        let [headline] = kept.as_slice() else {
            panic!("not one headline: {kept:?}");
        };
        assert_eq!(headline.instruments, [bitcoin.id]);
    }

    #[tokio::test]
    async fn the_items_past_the_most_a_run_reads_are_told_by_their_count_alone() {
        let each = |n| item(&format!("Titular {n}"), &format!("economia/{n}/"), TODAY);
        let feed = FakeFeed::with((0..203).map(each));
        let job = job_over(feed, FakeInstruments::default(), &Arc::default());

        let (run, _, lines) = logged(job.run(CancellationToken::new())).await;

        run.unwrap();
        let told = lines
            .iter()
            .map(|line| json!([line["level"], line["fields"]]));
        let unread = "items of the feed were left unread";
        assert_eq!(
            told.collect::<Vec<_>>(),
            [
                json!(["WARN", { "message": unread, "count": 3 }]),
                json!(["INFO", { "message": "the new headlines were stored", "stored": 200 }]),
            ]
        );
    }

    #[tokio::test]
    async fn a_catalog_that_is_down_fails_the_run_as_news_unavailable_and_keeps_why() {
        let catalog = FakeInstruments::default();
        catalog.outage.set(true);
        let headlines = Arc::default();

        let failed = job(catalog, &headlines).run(CancellationToken::new()).await;

        let error = failed.unwrap_err();
        assert_eq!(error.code(), "NEWS_UNAVAILABLE");
        let cause = error.source().and_then(|news| news.source()).unwrap();
        assert!(cause.is::<MarketsError>(), "{cause}");
        assert_eq!(headlines.newest(None, None, 1).await.unwrap(), []);
    }
}
