//! The job of the headlines, `news_el_espectador`, run in process against a Postgres container of its
//! own, a recorded source and a fixed clock (BAR-37 plan, task 5): what it writes to
//! `barras.headlines` and its tags, what it logs, and the code it fails with. The runner's part, the
//! lock, the record and the retries, is the sample job's tests'.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // integration test crate: every item is test code

mod support;

use std::num::NonZeroU32;
use std::sync::Arc;

use barras_adapter_jobs::Job;
use barras_adapter_postgres::{
    DatabaseUrl, HeadlineRepository, MarketsInstrumentRepository, Pools, migrate,
};
use barras_adapter_providers::{
    ClientSettings, ElEspectadorProvider, ProviderMetrics, SourceUrl, UserAgent,
};
use barras_ingest::Dependencies;
use barras_ingest::news::ElEspectadorNews;
use barras_kernel::FixedClock;
use barras_testkit::{PostgresContainer, RecordedSource};
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::macros::datetime;
use tokio_util::sync::CancellationToken;

use crate::support::logged;

/// When the runs read the feed: after its newest item.
const NOW: OffsetDateTime = datetime!(2026-12-23 14:10 UTC);

/// Every headline kept, the newest first, one a line: its source, its section, its title and the
/// symbols it is tagged with.
const KEPT: &str = "SELECT source, section, title, \
                        (SELECT string_agg(symbol, ',') FROM barras.headline_instruments \
                         JOIN barras.instruments ON id = instrument_id \
                         WHERE headline_id = headlines.id) \
                    FROM barras.headlines ORDER BY published_at DESC";

/// A database of the test's own, with every migration applied, and the job on it.
struct News {
    database: PostgresContainer,
    job: ElEspectadorNews,
    _source: RecordedSource,
}

impl News {
    /// The job that reads the feed from `recording`.
    async fn of(recording: &str) -> Self {
        let database = PostgresContainer::start().await;
        let url = DatabaseUrl::parse(database.url()).unwrap();
        migrate(&url).await.unwrap();
        let pools = Pools::new("e2e_news", &url, &url, NonZeroU32::new(2).unwrap());
        let source = RecordedSource::start(format!(
            "{}/tests/fixtures/el_espectador/{recording}.json",
            env!("CARGO_MANIFEST_DIR")
        ))
        .await;
        let feed = format!(
            "{}/arc/outboundfeeds/discover/category/economia/",
            source.url()
        );
        let dependencies = Dependencies::new(pools.clone()).unwrap();
        let provider = ElEspectadorProvider::new(
            &SourceUrl::parse(&feed).unwrap(),
            &UserAgent::new("barras-ingest", env!("CARGO_PKG_VERSION")).unwrap(),
            ClientSettings::default(),
            &ProviderMetrics::register(dependencies.metrics.registry()).unwrap(),
        )
        .unwrap();
        let job = ElEspectadorNews::new(
            Arc::new(provider),
            Arc::new(MarketsInstrumentRepository::new(&pools)),
            Arc::new(HeadlineRepository::new(&pools)),
            Arc::new(FixedClock::new(NOW)),
        );
        Self {
            database,
            job,
            _source: source,
        }
    }
}

/// The level and the fields of each line.
fn told(lines: &[Value]) -> Vec<Value> {
    let told = |line: &Value| json!([line["level"], line["fields"]]);
    lines.iter().map(told).collect()
}

#[tokio::test]
async fn two_runs_keep_each_headline_once_tagged_and_tell_the_refused_by_code_alone() {
    let news = News::of("two_runs").await;

    let mut kept = Vec::new();
    for stored in [2, 0] {
        let (run, lines) = logged(news.job.run(CancellationToken::new())).await;

        run.unwrap();
        // Whole, so no line names a title or a link.
        let left_out = "headlines were left out";
        assert_eq!(
            told(&lines),
            [
                json!(["WARN", { "message": left_out, "code": "HEADLINE_LINK_REFUSED", "count": 1 }]),
                json!(["WARN", { "message": left_out, "code": "HEADLINE_TITLE_REFUSED", "count": 2 }]),
                json!(["INFO", { "message": "the new headlines were stored", "stored": stored }]),
            ]
        );
        kept.push(news.database.psql(KEPT));
    }

    assert_eq!(
        kept[0],
        "el_espectador|economia|El Bitcóin inventado sube, según un ejemplo|BTC-USD\n\
         el_espectador|mundo|Un café inventado gana un premio|"
    );
    assert_eq!(kept[1], kept[0]);
}

#[tokio::test]
async fn a_feed_that_answers_5xx_fails_the_run_writing_nothing() {
    let news = News::of("unavailable").await;

    let run = news.job.run(CancellationToken::new()).await;

    assert_eq!(run.unwrap_err().code(), "NEWS_FEED_FAILED");
    assert_eq!(news.database.psql(KEPT), "");
}
