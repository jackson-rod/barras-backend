//! A sample job, which reads the sample provider, run by the app of `barras-ingest` as `build_app`
//! wires it and `serve` serves it, in process, against a Postgres container and a recorded source
//! of the test's own (BAR-6 spec §4.1, §4.4): two instances run a slot once between them, and a
//! try that the source refuses is tried again in its slot, each try recorded.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // integration test crate: every item is test code

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::num::{NonZeroU8, NonZeroU32};
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use barras_adapter_http::testing::fetch;
use barras_adapter_http::{Listener, bind};
use barras_adapter_jobs::{BOGOTA, Job, JobError, RetryPolicy, Schedule};
use barras_adapter_postgres::{DatabaseUrl, Pools, migrate};
use barras_adapter_providers::sample::SampleProvider;
use barras_adapter_providers::{ClientSettings, ProviderMetrics, UserAgent};
use barras_ingest::{App, Dependencies, RunError, build_app, serve};
use barras_testkit::process::text;
use barras_testkit::{PostgresContainer, RecordedSource};
use time::{OffsetDateTime, Time};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};
use tokio_util::sync::CancellationToken;
use url::Url;

/// How long a start, a run or a stop may take before the test fails: far longer than any takes,
/// for an instrumented build on a busy machine.
const PATIENCE: Duration = Duration::from_secs(30);

/// A free port of the loopback interface, which the system picks.
const ANY_PORT: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);

/// The name of the sample job.
const JOB: &str = "sample";

/// The sample job's label in the metrics.
const JOB_LABEL: &str = r#"job="sample""#;

/// A job that reads the sample document once a day, at `at`, and tries a failed slot once more,
/// 200 ms later at most.
struct SampleJob {
    provider: SampleProvider,
    at: Time,
}

#[async_trait]
impl Job for SampleJob {
    fn name(&self) -> &'static str {
        JOB
    }

    fn schedule(&self) -> Schedule {
        Schedule::Daily(self.at)
    }

    fn retry_policy(&self) -> RetryPolicy {
        let wait = Duration::from_millis(200);
        RetryPolicy::new(wait, wait, NonZeroU8::new(2).unwrap())
    }

    async fn run(&self, _cancel: CancellationToken) -> Result<(), JobError> {
        self.provider
            .fetch()
            .await
            .map(drop)
            .map_err(|error| JobError::with_source(error.code(), error))
    }
}

/// The source answering the recording `name` of the sample job's fixtures, which fails the test
/// when dropped unless each of its exchanges answered one request and no other request came.
async fn recorded(name: &str) -> RecordedSource {
    RecordedSource::start(format!(
        "{}/tests/fixtures/sample/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .await
}

/// The time of day twelve hours from now, in Bogotá time: the sample job's latest slot, twelve
/// hours ago, is caught up at start, and its next is too far off to come during a test.
fn half_a_day_from_now() -> Time {
    (OffsetDateTime::now_utc().to_offset(BOGOTA) + time::Duration::hours(12)).time()
}

/// An instance of `barras-ingest`, built and bound but not served yet.
struct Instance {
    pools: Pools,
    app: App,
    internal: Listener,
}

impl Instance {
    /// The instance whose pools carry `name`, with the sample job, which reads the source at
    /// `source` daily at `at`, beside the pruning job.
    async fn new(name: &str, url: &DatabaseUrl, source: &str, at: Time) -> Self {
        let pools = Pools::new(name, url, url, NonZeroU32::new(4).unwrap());
        let mut dependencies = Dependencies::new(pools.clone()).unwrap();
        let metrics = ProviderMetrics::register(dependencies.metrics.registry()).unwrap();
        let base = Url::parse(source).unwrap();
        let user_agent = UserAgent::new("barras-ingest", env!("CARGO_PKG_VERSION")).unwrap();
        let provider =
            SampleProvider::new(&base, &user_agent, ClientSettings::default(), &metrics).unwrap();
        dependencies.jobs.push(Arc::new(SampleJob { provider, at }));
        Self {
            pools,
            app: build_app(dependencies).unwrap(),
            internal: bind("internal", ANY_PORT).await.unwrap(),
        }
    }

    /// Serves the instance until it is stopped; its runner starts with it.
    fn serve(self) -> Serving {
        let internal = self.internal.local_addr().unwrap();
        let (stop, stopped) = oneshot::channel::<()>();
        let serving = tokio::spawn(serve(self.app, self.internal, async move {
            let _ = stopped.await;
        }));
        Serving {
            pools: self.pools,
            internal,
            stop,
            serving,
        }
    }
}

/// An instance being served.
struct Serving {
    pools: Pools,
    internal: SocketAddr,
    stop: oneshot::Sender<()>,
    serving: JoinHandle<Result<(), RunError>>,
}

impl Serving {
    /// What the internal port's `/metrics` answers.
    async fn metrics(&self) -> String {
        text(fetch(self.internal, "/metrics").await.bytes()).to_owned()
    }

    /// Stops the instance, waits until `serve` returns, and closes its pools.
    async fn stop(self) {
        self.stop.send(()).unwrap();
        let served = timeout(PATIENCE, self.serving).await.unwrap().unwrap();
        assert!(served.is_ok(), "{served:?}");
        self.pools.close().await;
    }
}

/// The sum of the series of the counter `name` whose labels include each of `labels`, in the
/// text of `/metrics`.
fn sum(metrics: &str, name: &str, labels: &[&str]) -> u64 {
    metrics
        .lines()
        .filter_map(|line| line.strip_prefix(name)?.strip_prefix('{')?.split_once("} "))
        .filter(|(series, _)| {
            labels
                .iter()
                .all(|label| series.split(',').any(|held| held == *label))
        })
        .map(|(_, value)| value.parse::<u64>().unwrap())
        .sum()
}

/// The sample job's runs that succeeded, as `metrics` counts them.
fn samples_that_succeeded(metrics: &str) -> u64 {
    sum(
        metrics,
        "ingest_job_runs_total",
        &[JOB_LABEL, r#"outcome="succeeded""#],
    )
}

#[tokio::test]
async fn two_instances_run_a_slot_of_the_sample_job_once_between_them() {
    let container = PostgresContainer::start().await;
    let url = DatabaseUrl::parse(container.url()).unwrap();
    migrate(&url).await.unwrap();
    // The source holds its one answer back for two seconds, so that the instance that did not
    // take the sample job's lock asks for it while the other's run still holds it.
    let source = recorded("slow_success").await;
    // One time of day for both, so that their slots are the same.
    let at = half_a_day_from_now();
    let first = Instance::new("barras-ingest", &url, &source.url(), at).await;
    let second = Instance::new("another-instance", &url, &source.url(), at).await;
    let first = first.serve();
    let second = second.serve();

    // A run is counted once its record is written; the skip, at once.
    let deadline = Instant::now() + PATIENCE;
    let metrics = loop {
        let metrics = [first.metrics().await, second.metrics().await];
        let succeeded: u64 = metrics.iter().map(|m| samples_that_succeeded(m)).sum();
        let skipped: u64 = metrics
            .iter()
            .map(|m| sum(m, "ingest_job_skipped_total", &[JOB_LABEL]))
            .sum();
        if succeeded >= 1 && skipped >= 1 {
            break metrics;
        }
        assert!(Instant::now() < deadline, "no run and skip: {metrics:?}");
        sleep(Duration::from_millis(50)).await;
    };
    first.stop().await;
    second.stop().await;
    let samples =
        container.psql("SELECT attempt, outcome FROM barras.ingest_runs WHERE job = 'sample'");
    let prunings =
        container.psql("SELECT count(*) FROM barras.ingest_runs WHERE job = 'prune_ingest_runs'");
    // Fails the test unless the source answered exactly one request.
    drop(source);

    let total =
        |name, labels: &[&str]| -> u64 { metrics.iter().map(|m| sum(m, name, labels)).sum() };
    assert_eq!(samples, "1|succeeded");
    // The pruning job's latest slot ran once too: the instance that came second found it either
    // locked or already succeeded.
    assert_eq!(prunings, "1");
    assert_eq!(total("ingest_job_skipped_total", &[JOB_LABEL]), 1);
    assert_eq!(
        total("provider_requests_total", &[r#"provider="sample""#]),
        1
    );
}

#[tokio::test]
async fn a_try_of_the_sample_job_that_the_source_refuses_is_tried_again_in_its_slot() {
    let container = PostgresContainer::start().await;
    let url = DatabaseUrl::parse(container.url()).unwrap();
    migrate(&url).await.unwrap();
    // A 404, which the provider does not try again itself, then the document.
    let source = recorded("rejected_then_success").await;
    let instance = Instance::new("barras-ingest", &url, &source.url(), half_a_day_from_now())
        .await
        .serve();

    let deadline = Instant::now() + PATIENCE;
    while samples_that_succeeded(&instance.metrics().await) < 1 {
        assert!(
            Instant::now() < deadline,
            "no run of the sample job succeeded"
        );
        sleep(Duration::from_millis(50)).await;
    }
    instance.stop().await;
    let runs = container.psql(
        "SELECT attempt, outcome, error_code FROM barras.ingest_runs \
         WHERE job = 'sample' ORDER BY attempt",
    );
    drop(source);

    assert_eq!(runs, "1|failed|PROVIDER_REJECTED\n2|succeeded|");
}
