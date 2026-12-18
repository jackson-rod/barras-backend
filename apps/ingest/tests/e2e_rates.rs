//! The jobs of the rates, `fx_trm` and `fx_pairs`, as `rates::jobs` builds them, each run once in
//! process against a Postgres container of its own, a recorded source and a fixed clock (BAR-21
//! plan S12): what each writes to `barras.fx_rates`, and the code each fails with. The runner's
//! part, the lock, the record and the retries, is the sample job's tests'.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // integration test crate: every item is test code

use std::future::Future;
use std::io::{self, Write};
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex, PoisonError};

use barras_adapter_jobs::{Job, JobError};
use barras_adapter_postgres::{DatabaseUrl, Pools, RateRepository, migrate};
use barras_adapter_providers::{ProviderMetrics, SourceUrl, UserAgent};
use barras_ingest::{Dependencies, rates};
use barras_kernel::FixedClock;
use barras_testkit::{PostgresContainer, RecordedSource};
use serde_json::Value;
use time::OffsetDateTime;
use time::macros::datetime;
use tokio_util::sync::CancellationToken;
use tracing_subscriber::fmt::MakeWriter;

/// The recordings captured from the two sources on the spike's day, read where the providers'
/// contract tests keep them, so that both read the same.
const CAPTURED: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/adapters/providers/tests/fixtures"
);

/// The recordings written by hand, for the cases the captured ones cannot serve.
const WRITTEN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");

/// The spike's day at 06:00 in Bogotá, when `fx_trm` runs: the day's TRM is published.
const TRM_TIME: OffsetDateTime = datetime!(2026-12-18 11:00 UTC);

/// The spike's day at 06:30 in Bogotá, when `fx_pairs` runs: its pairs date from 00:02:31 UTC.
const PAIRS_TIME: OffsetDateTime = datetime!(2026-12-18 11:30 UTC);

/// A database of the test's own, with every migration applied.
struct Rates {
    database: PostgresContainer,
    pools: Pools,
}

impl Rates {
    async fn start() -> Self {
        let database = PostgresContainer::start().await;
        let url = DatabaseUrl::parse(database.url()).unwrap();
        migrate(&url).await.unwrap();
        let pools = Pools::new("e2e_rates", &url, &url, NonZeroU32::new(2).unwrap());
        Self { database, pools }
    }

    /// The job named `name`, reading its source's path on `source`, at the time `now`.
    fn job(&self, name: &str, source: &RecordedSource, now: OffsetDateTime) -> Arc<dyn Job> {
        let dependencies = Dependencies::new(self.pools.clone()).unwrap();
        let metrics = ProviderMetrics::register(dependencies.metrics.registry()).unwrap();
        let trm_url = format!("{}/resource/32sa-8pi3.json", source.url());
        let fx_pairs_url = format!("{}/v6/latest/USD", source.url());
        let user_agent = UserAgent::new("barras-ingest", env!("CARGO_PKG_VERSION")).unwrap();

        rates::jobs(
            &SourceUrl::parse(&trm_url).unwrap(),
            &SourceUrl::parse(&fx_pairs_url).unwrap(),
            &user_agent,
            &metrics,
            Arc::new(RateRepository::new(&self.pools)),
            Arc::new(FixedClock::new(now)),
        )
        .unwrap()
        .into_iter()
        .find(|job| job.name() == name)
        .unwrap()
    }

    /// Stores the dollar's rate of `day`, as `fx_trm` would have.
    fn seed_trm(&self, day: &str) {
        self.seed("USD", day, "3459.43", "datos_gov_co");
    }

    fn seed(&self, currency: &str, day: &str, cop_per_unit: &str, source: &str) {
        self.database.psql(&format!(
            "INSERT INTO barras.fx_rates (currency, valid_on, cop_per_unit, source, fetched_at) \
             VALUES ('{currency}', '{day}', {cop_per_unit}, '{source}', now())"
        ));
    }

    /// Every row, one a line: its currency, its day, its rate and its source.
    fn rows(&self) -> String {
        self.database.psql(
            "SELECT currency, valid_on, cop_per_unit, source FROM barras.fx_rates \
             ORDER BY currency, valid_on",
        )
    }
}

/// The source that answers `recording`, a path under `folder`.
async fn source(folder: &str, recording: &str) -> RecordedSource {
    RecordedSource::start(format!("{folder}/{recording}")).await
}

/// The code the run of `job` failed with.
async fn failure(job: &Arc<dyn Job>) -> String {
    let error: JobError = job.run(CancellationToken::new()).await.unwrap_err();
    error.code().to_owned()
}

#[tokio::test]
async fn fx_trm_writes_every_day_its_rows_cover() {
    let rates = Rates::start().await;
    let source = source(CAPTURED, "datos_gov_co/success.json").await;

    let job = rates.job("fx_trm", &source, TRM_TIME);
    job.run(CancellationToken::new()).await.unwrap();

    // 30 periods, a weekend's or a holiday's among them, from 31 October to the spike's day.
    assert_eq!(
        rates.database.psql(
            "SELECT currency, source, count(*), min(valid_on), max(valid_on) \
             FROM barras.fx_rates GROUP BY currency, source"
        ),
        "USD|datos_gov_co|49|2026-10-31|2026-12-18"
    );
    assert_eq!(
        rates.database.psql(
            "SELECT valid_on, cop_per_unit FROM barras.fx_rates \
             WHERE valid_on IN ('2026-11-29', '2026-12-18') ORDER BY valid_on"
        ),
        "2026-11-29|3498.460000\n2026-12-18|3459.430000"
    );
}

#[tokio::test]
async fn fx_trm_leaves_out_a_period_that_ends_before_it_starts_and_says_so() {
    let rates = Rates::start().await;
    let source = source(WRITTEN, "datos_gov_co/a_period_reversed.json").await;

    let job = rates.job("fx_trm", &source, TRM_TIME);
    let (run, lines) = logged(job.run(CancellationToken::new())).await;

    run.unwrap();
    assert_eq!(rates.rows(), "USD|2026-12-18|3459.430000|datos_gov_co");
    let warning = warning(&lines, "a TRM period was left out");
    assert_eq!(warning["code"], "PERIOD_REVERSED");
    assert_eq!(warning["first_day"], "2026-12-17");
}

#[tokio::test]
async fn fx_trm_with_no_period_over_its_day_fails_writing_nothing() {
    let rates = Rates::start().await;
    let source = source(CAPTURED, "datos_gov_co/success.json").await;

    // The day after the spike's, whose TRM the recording does not hold yet.
    let job = rates.job("fx_trm", &source, datetime!(2026-12-19 11:00 UTC));

    assert_eq!(failure(&job).await, "TRM_NOT_PUBLISHED");
    assert_eq!(rates.rows(), "");
}

#[tokio::test]
async fn fx_trm_whose_days_period_is_left_out_fails_writing_nothing_and_says_so() {
    let rates = Rates::start().await;
    let source = source(WRITTEN, "datos_gov_co/a_period_reversed.json").await;

    // The day of the reversed period, which the period of the 18th does not cover.
    let job = rates.job("fx_trm", &source, datetime!(2026-12-17 11:00 UTC));
    let (run, lines) = logged(job.run(CancellationToken::new())).await;

    assert_eq!(run.unwrap_err().code(), "TRM_NOT_PUBLISHED");
    assert_eq!(rates.rows(), "");
    let warning = warning(&lines, "a TRM period was left out");
    assert_eq!(warning["code"], "PERIOD_REVERSED");
    assert_eq!(warning["first_day"], "2026-12-17");
}

#[tokio::test]
async fn fx_trm_whose_source_answers_5xx_fails_writing_nothing() {
    let rates = Rates::start().await;
    let source = source(WRITTEN, "datos_gov_co/unavailable.json").await;

    let job = rates.job("fx_trm", &source, TRM_TIME);

    assert_eq!(failure(&job).await, "PROVIDER_UNAVAILABLE");
    assert_eq!(rates.rows(), "");
}

#[tokio::test]
async fn fx_pairs_writes_each_currency_of_the_day_crossed_with_the_trm() {
    let rates = Rates::start().await;
    rates.seed_trm("2026-12-18");
    let source = source(CAPTURED, "open_er_api/success.json").await;

    let job = rates.job("fx_pairs", &source, PAIRS_TIME);
    job.run(CancellationToken::new()).await.unwrap();

    // 3459.43 / 0.93337 and 3459.43 / 940.7704, each to six decimals.
    assert_eq!(
        rates.rows(),
        "EUR|2026-12-18|3706.386535|open_er_api\n\
         USD|2026-12-18|3459.430000|datos_gov_co\n\
         VES|2026-12-18|3.677231|open_er_api"
    );
}

#[tokio::test]
async fn fx_pairs_without_the_days_trm_fails_writing_nothing_and_asking_nothing() {
    let rates = Rates::start().await;
    rates.seed_trm("2026-12-17");
    // A recording with no exchange: a request would fail the test when the source is dropped.
    let source = source(WRITTEN, "open_er_api/no_exchange.json").await;

    let job = rates.job("fx_pairs", &source, PAIRS_TIME);

    assert_eq!(failure(&job).await, "TRM_MISSING");
    assert_eq!(rates.rows(), "USD|2026-12-17|3459.430000|datos_gov_co");
}

#[tokio::test]
async fn fx_pairs_whose_document_is_two_days_old_fails_writing_nothing() {
    let rates = Rates::start().await;
    rates.seed_trm("2026-12-20");
    let source = source(CAPTURED, "open_er_api/success.json").await;

    let job = rates.job("fx_pairs", &source, datetime!(2026-12-20 11:30 UTC));

    assert_eq!(failure(&job).await, "PAIRS_STALE");
    assert_eq!(rates.rows(), "USD|2026-12-20|3459.430000|datos_gov_co");
}

#[tokio::test]
async fn fx_pairs_without_a_currencys_pair_writes_the_others_and_says_so() {
    let rates = Rates::start().await;
    rates.seed_trm("2026-12-18");
    rates.seed("VES", "2026-12-17", "3.65", "open_er_api");
    let source = source(WRITTEN, "open_er_api/without_ves.json").await;

    let job = rates.job("fx_pairs", &source, PAIRS_TIME);
    let (run, lines) = logged(job.run(CancellationToken::new())).await;

    run.unwrap();
    assert_eq!(
        rates.rows(),
        "EUR|2026-12-18|3706.386535|open_er_api\n\
         USD|2026-12-18|3459.430000|datos_gov_co\n\
         VES|2026-12-17|3.650000|open_er_api"
    );
    let warning = warning(&lines, "a rate was left out");
    assert_eq!(warning["code"], "PAIR_MISSING");
    assert_eq!(warning["currency"], "VES");
}

#[tokio::test]
async fn fx_pairs_whose_source_answers_5xx_fails_writing_nothing() {
    let rates = Rates::start().await;
    rates.seed_trm("2026-12-18");
    let source = source(WRITTEN, "open_er_api/unavailable.json").await;

    let job = rates.job("fx_pairs", &source, PAIRS_TIME);

    assert_eq!(failure(&job).await, "PROVIDER_UNAVAILABLE");
    assert_eq!(rates.rows(), "USD|2026-12-18|3459.430000|datos_gov_co");
}

/// The fields of the one warning logged with `message`.
fn warning<'lines>(lines: &'lines [Value], message: &str) -> &'lines Value {
    let mut found = lines
        .iter()
        .filter(|line| line["fields"]["message"] == message)
        .map(|line| {
            assert_eq!(line["level"], "WARN", "{line}");
            &line["fields"]
        });
    let fields = found
        .next()
        .unwrap_or_else(|| panic!("no {message:?} in {lines:?}"));
    assert!(found.next().is_none(), "{message:?} more than once");
    fields
}

/// Where the subscriber of a test writes its lines.
#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'writer> MakeWriter<'writer> for Capture {
    type Writer = Self;

    fn make_writer(&'writer self) -> Self::Writer {
        self.clone()
    }
}

/// What `future` gives, and the lines logged meanwhile, in JSON. The subscriber is the default of
/// this thread alone, which on the current-thread runtime of a test is where its tasks run too.
async fn logged<T>(future: impl Future<Output = T>) -> (T, Vec<Value>) {
    let capture = Capture::default();
    let output = {
        let _default = tracing::subscriber::set_default(
            tracing_subscriber::fmt()
                .json()
                .with_writer(capture.clone())
                .finish(),
        );
        future.await
    };
    let text = String::from_utf8(capture.0.lock().unwrap().clone()).unwrap();
    let lines = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    (output, lines)
}
