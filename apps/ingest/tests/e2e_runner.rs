//! The app of `barras-ingest` as `build_app` wires it and `serve` serves it, in process, against a
//! Postgres container of the test's own (BAR-6 spec §4.5): a job handed in through its
//! dependencies runs beside the pruning job, under its lock, each run recorded; and the shutdown
//! cancels the run beside the drain of the internal port, records it as interrupted and releases
//! its lock before `serve` returns.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // integration test crate: every item is test code

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use barras_adapter_http::bind;
use barras_adapter_http::testing::fetch;
use barras_adapter_jobs::{Job, JobError, Schedule};
use barras_adapter_postgres::{DatabaseUrl, JobLocks, Pools, migrate};
use barras_ingest::{Dependencies, build_app, serve};
use barras_testkit::PostgresContainer;
use tokio::sync::{mpsc, oneshot};
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

/// How long a start, a run or a stop may take before the test fails: far longer than any takes,
/// for an instrumented build on a busy machine.
const PATIENCE: Duration = Duration::from_secs(30);

/// A free port of the loopback interface, which the system picks.
const ANY_PORT: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);

/// The name of the job a test hands in.
const JOB: &str = "until_cancelled";

/// A job whose slot comes every second, and whose run says that it started, then lasts until the
/// runner cancels it, and fails then, as a run cut short does.
struct UntilCancelled {
    started: mpsc::UnboundedSender<()>,
}

#[async_trait]
impl Job for UntilCancelled {
    fn name(&self) -> &'static str {
        JOB
    }

    fn schedule(&self) -> Schedule {
        Schedule::Every(Duration::from_secs(1))
    }

    async fn run(&self, cancel: CancellationToken) -> Result<(), JobError> {
        let _ = self.started.send(());
        cancel.cancelled().await;
        Err(JobError::new("CANCELLED"))
    }
}

#[tokio::test]
async fn a_job_handed_in_runs_under_its_lock_and_the_shutdown_cancels_its_run_beside_the_drain() {
    let container = PostgresContainer::start().await;
    let url = DatabaseUrl::parse(container.url()).unwrap();
    migrate(&url).await.unwrap();
    let pools = Pools::new("barras-ingest", &url, &url, NonZeroU32::new(4).unwrap());
    // Another instance's, which asks for the job's lock.
    let other_pools = Pools::new("another-instance", &url, &url, NonZeroU32::MIN);
    let other_locks = JobLocks::new(&other_pools);
    let (started, mut starts) = mpsc::unbounded_channel();
    let mut dependencies = Dependencies::new(pools.clone()).unwrap();
    dependencies.jobs.push(Arc::new(UntilCancelled { started }));
    let app = build_app(dependencies).unwrap();
    let internal = bind("internal", ANY_PORT).await.unwrap();
    let internal_addr = internal.local_addr().unwrap();
    let (stop, stopped) = oneshot::channel::<()>();
    let serving = tokio::spawn(serve(app, internal, async move {
        let _ = stopped.await;
    }));

    timeout(PATIENCE, starts.recv()).await.unwrap().unwrap();
    let recorded =
        container.psql("SELECT outcome FROM barras.ingest_runs WHERE job = 'until_cancelled'");
    let lock_while_running = other_locks.try_lock(JOB).await.unwrap();
    let health = fetch(internal_addr, "/health").await;
    stop.send(()).unwrap();
    let stopping = Instant::now();
    let served = timeout(PATIENCE, serving).await.unwrap().unwrap();
    let took = stopping.elapsed();
    let runs = container.psql(
        "SELECT job, attempt, outcome, error_code IS NULL FROM barras.ingest_runs ORDER BY job",
    );
    let lock_once_stopped = other_locks.try_lock(JOB).await.unwrap();

    assert_eq!(recorded, "running");
    assert!(lock_while_running.is_none(), "the run held no lock");
    assert_eq!(health.status, 200);
    assert_eq!(health.json()["dependencies"][0]["status"], "up");
    assert!(served.is_ok(), "{served:?}");
    // The run ended once cancelled, not at the end of the grace.
    assert!(took < Duration::from_secs(10), "{took:?}");
    // A run that fails once the shutdown cancelled it is interrupted; the pruning job's run,
    // which caught up with its latest slot at start, succeeded.
    assert_eq!(
        runs,
        "prune_ingest_runs|1|succeeded|t\nuntil_cancelled|1|interrupted|t"
    );
    let lock = lock_once_stopped.expect("the lock was not released");
    lock.release().await.unwrap();
    other_pools.close().await;
    pools.close().await;
}
