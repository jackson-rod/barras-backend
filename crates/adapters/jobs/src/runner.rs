//! The runner: one task per job, which waits for each slot of its schedule and runs it under the
//! job's lock, recording each run at its start and at its end.

use std::collections::HashSet;
use std::error::Error;
use std::fmt;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use barras_kernel::Clock;
use prometheus::Registry;
use time::OffsetDateTime;
use tokio::task::JoinHandle;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;
use uuid::Uuid;

use crate::backoff::{Jitter, RandomJitter};
use crate::job::{Feed, Job, JobError};
use crate::metrics::{JobMetrics, Metrics};
use crate::ports::{HeldLock, JobLock, NewRun, RunEnd, RunLog};
use crate::{feed, scheduled};

/// The code of a run that panicked: the runner's own, since the job could not give one.
pub(crate) const PANICKED: &str = "JOB_PANICKED";

/// The code of a try that reached its job's deadline: the runner's own, whatever the run returned
/// once cancelled.
pub(crate) const TIMED_OUT: &str = "JOB_TIMED_OUT";

/// The longest the runner sleeps before it reads the clock again, so that a slot is late by at
/// most this much when the wall clock jumps.
const LONGEST_SLEEP: Duration = Duration::from_secs(3_600);

/// The time a run gets to end after the shutdown cancels it, unless the runner is given another:
/// the drain of ADR-0029.
const GRACE: Duration = Duration::from_secs(10);

/// The most the shutdown waits, once the grace is over, for the interrupted runs to be recorded
/// and their locks released: a database cut off from the instance would never answer.
const AFTER_INTERRUPT: Duration = Duration::from_secs(2);

/// The most a release may take. A lock's port bounds its own, within this; one that does not
/// would hold its job's loop, and the shutdown, until the network gave up, a quarter of an hour
/// later. The lock goes once dropped, as it does with its connection.
const RELEASE_LIMIT: Duration = Duration::from_secs(3);

/// The time a run gets to end once the runner gives it up before the shutdown: short, since
/// another instance may hold its lock, and run the same feed, already, or since it has had its
/// deadline's whole time already.
const GIVE_UP_GRACE: Duration = Duration::from_secs(2);

/// The ports the runner works through.
#[derive(Clone)]
pub struct Ports {
    pub locks: Arc<dyn JobLock>,
    pub runs: Arc<dyn RunLog>,
    pub clock: Arc<dyn Clock>,
}

/// The runner, built and not started.
///
/// Each job's slots run one after another, each under the job's lock, taken without waiting:
/// when another instance holds it, the slot is skipped and counted, not recorded. A run is
/// recorded when it starts and when it ends. A run that panics is recorded as failed with the
/// code `JOB_PANICKED`, and its job keeps its schedule. A try that reaches its job's deadline is
/// cancelled, aborted 2 seconds later if it has not ended, and recorded as failed with the code
/// `JOB_TIMED_OUT`, whatever it returned once cancelled; it is retried as any failed try is.
///
/// A feed takes its lock, trying again every 10 seconds while another instance holds it, and
/// holds it until the runner stops: each of its runs is recorded, and one that ends is followed
/// by another.
///
/// The shutdown stops the scheduling and cancels the runs. A run that ends within the grace is
/// recorded as it ended, but as interrupted when it failed, since its cancellation most likely
/// made it fail. One still going at the end of the grace is recorded as interrupted, and its lock
/// released.
pub struct Runner {
    context: Context,
    jobs: Vec<(Arc<dyn Job>, JobMetrics)>,
    feeds: Vec<(Arc<dyn Feed>, JobMetrics)>,
    grace: Duration,
}

impl Runner {
    /// A runner of `jobs` and `feeds`, with its metrics registered in `registry`. Refused when a
    /// name is not snake_case or is taken already, when a schedule has no slot, or when the
    /// registry holds the metrics already.
    pub fn new(
        ports: Ports,
        jobs: Vec<Arc<dyn Job>>,
        feeds: Vec<Arc<dyn Feed>>,
        registry: &Registry,
    ) -> Result<Self, RunnerError> {
        let mut names = HashSet::new();
        let all = jobs.iter().map(|job| job.name());
        for name in all.chain(feeds.iter().map(|feed| feed.name())) {
            if !is_snake_case(name) {
                return Err(RunnerError::NotSnakeCase { job: name });
            }
            if !names.insert(name) {
                return Err(RunnerError::NameTaken { job: name });
            }
        }
        if let Some(job) = jobs.iter().find(|job| !job.schedule().has_slots()) {
            return Err(RunnerError::NoSlots { job: job.name() });
        }
        let metrics = Metrics::register(registry).map_err(RunnerError::Metrics)?;
        let jobs = jobs
            .into_iter()
            .map(|job| metrics.of(job.name()).map(|metrics| (job, metrics)))
            .collect::<Result<_, _>>()
            .map_err(RunnerError::Metrics)?;
        let feeds = feeds
            .into_iter()
            .map(|feed| metrics.of_feed(feed.name()).map(|metrics| (feed, metrics)))
            .collect::<Result<_, _>>()
            .map_err(RunnerError::Metrics)?;
        Ok(Self {
            context: Context {
                locks: ports.locks,
                runs: ports.runs,
                clock: ports.clock,
                instance: Uuid::now_v7(),
                stop: CancellationToken::new(),
                interrupt: CancellationToken::new(),
                jitter: Arc::new(RandomJitter),
            },
            jobs,
            feeds,
            grace: GRACE,
        })
    }

    /// The same runner, giving each run `grace` to end after the shutdown cancels it, instead of
    /// the 10 seconds of the drain: barras-ingest gives it less, so that its whole stop fits in
    /// those 10 seconds.
    pub fn with_grace(mut self, grace: Duration) -> Self {
        self.grace = grace;
        self
    }

    /// The same runner, drawing its waits from `jitter`.
    #[cfg(test)]
    pub(crate) fn with_jitter(mut self, jitter: Arc<dyn Jitter>) -> Self {
        self.context.jitter = jitter;
        self
    }

    /// The id the runner took when it was built, which each run it records carries.
    pub fn instance(&self) -> Uuid {
        self.context.instance
    }

    /// Starts a task per job and per feed, on the current tokio runtime.
    pub fn start(self) -> RunnerHandle {
        let tracker = TaskTracker::new();
        let stop = self.context.stop.clone();
        let interrupt = self.context.interrupt.clone();
        let context = Arc::new(self.context);
        for (job, metrics) in self.jobs {
            tracker.spawn(scheduled::run(Arc::clone(&context), job, metrics));
        }
        for (feed, metrics) in self.feeds {
            tracker.spawn(feed::run(Arc::clone(&context), feed, metrics));
        }
        RunnerHandle {
            stop,
            interrupt,
            tracker,
            grace: self.grace,
        }
    }
}

/// A runner that runs, until it is shut down.
pub struct RunnerHandle {
    stop: CancellationToken,
    interrupt: CancellationToken,
    tracker: TaskTracker,
    grace: Duration,
}

impl RunnerHandle {
    /// Stops scheduling and cancels the runs. After the grace, the runs still going are
    /// recorded as interrupted and their locks released. Returns when every job and every feed
    /// has stopped, or 2 seconds after the grace, with a warning: so within the grace and 2
    /// seconds, whatever the database does.
    pub async fn shutdown(self) {
        tracing::info!("the job runner stops");
        self.stop.cancel();
        self.tracker.close();
        if tokio::time::timeout(self.grace, self.tracker.wait())
            .await
            .is_err()
        {
            tracing::warn!("the runs still going at the end of the grace are interrupted");
            self.interrupt.cancel();
            if tokio::time::timeout(AFTER_INTERRUPT, self.tracker.wait())
                .await
                .is_err()
            {
                // What is left goes with the runtime, and a lock with its connection.
                tracing::warn!(
                    waited_seconds = AFTER_INTERRUPT.as_secs(),
                    "stopped waiting for the interrupted runs to be recorded and their locks released"
                );
            }
        }
    }
}

/// What the runner's tasks share.
pub(crate) struct Context {
    pub(crate) locks: Arc<dyn JobLock>,
    pub(crate) runs: Arc<dyn RunLog>,
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) instance: Uuid,
    /// Cancelled when the runner shuts down: no slot starts after it, and each run's token is a
    /// child of it.
    pub(crate) stop: CancellationToken,
    /// Cancelled at the end of the shutdown's grace: a run still going is interrupted.
    pub(crate) interrupt: CancellationToken,
    /// Where the waits before a retry are drawn from.
    pub(crate) jitter: Arc<dyn Jitter>,
}

/// Why the runner gives up a run before the shutdown does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GiveUp {
    /// The lock the run holds was lost: the run is recorded as interrupted.
    LockLost,
    /// The run reached its job's deadline: it is recorded as failed with `JOB_TIMED_OUT`.
    TimedOut,
}

/// What became of a try to run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tried {
    Succeeded,
    Failed,
    /// The shutdown ended the run.
    Interrupted,
    /// Another instance held the job's lock, or had run the slot to success.
    Skipped,
    /// A port failed before the run could start.
    NotRun,
}

impl Context {
    /// Waits until the clock reaches `at`: false when the runner stopped first.
    pub(crate) async fn sleep_until(&self, at: OffsetDateTime) -> bool {
        loop {
            if self.stop.is_cancelled() {
                return false;
            }
            let now = self.clock.now();
            if now >= at {
                return true;
            }
            let wait = (at - now).unsigned_abs().min(LONGEST_SLEEP);
            tokio::select! {
                biased;
                () = self.stop.cancelled() => return false,
                () = tokio::time::sleep(wait) => {}
            }
        }
    }

    /// Waits for `wait`: false when the runner stopped first.
    pub(crate) async fn sleep(&self, wait: Duration) -> bool {
        tokio::select! {
            biased;
            () = self.stop.cancelled() => false,
            () = tokio::time::sleep(wait) => true,
        }
    }

    /// Resolves once `deadline` has passed, to give up the run started then; never once the
    /// runner stops first, since the shutdown's grace bounds the run from then on, and it is
    /// interrupted, not timed out.
    pub(crate) async fn deadline(&self, deadline: Duration) -> GiveUp {
        tokio::select! {
            biased;
            () = self.stop.cancelled() => std::future::pending().await,
            () = tokio::time::sleep(deadline) => GiveUp::TimedOut,
        }
    }

    /// Records that a run of `job` starts, runs it, and records its end. The run serves `slot`;
    /// a feed's run, which has none, serves the time it starts. `spawn` starts the run as a task
    /// of its own, so that a panic ends that run alone. Once `give_up` resolves, the run is
    /// cancelled, aborted 2 seconds later if it has not ended, and recorded as its [`GiveUp`]
    /// says, whatever it returned once cancelled.
    pub(crate) async fn run_recorded(
        &self,
        job: &'static str,
        metrics: &JobMetrics,
        slot: Option<OffsetDateTime>,
        attempt: u8,
        spawn: impl FnOnce(CancellationToken) -> JoinHandle<Result<(), JobError>>,
        give_up: impl Future<Output = GiveUp>,
    ) -> Tried {
        let started_at = self.clock.now();
        let slot = slot.unwrap_or(started_at);
        let run = NewRun {
            job,
            attempt,
            slot,
            started_at,
            instance: self.instance,
        };
        let id = match self.runs.start(&run).await {
            Ok(id) => id,
            Err(error) => {
                tracing::warn!(
                    job, %slot, attempt, error = %Chain(&error),
                    "the start of a run could not be recorded, so it did not run"
                );
                return Tried::NotRun;
            }
        };
        let began = Instant::now();
        let cancel = self.stop.child_token();
        let mut running = spawn(cancel.clone());
        metrics.running();
        let end = tokio::select! {
            biased;
            joined = &mut running => match joined {
                Ok(Ok(())) => RunEnd::Succeeded,
                Ok(Err(error)) if self.stop.is_cancelled() => {
                    tracing::info!(
                        job, %slot, attempt, code = error.code(),
                        "a run failed once the shutdown cancelled it, so it was interrupted"
                    );
                    RunEnd::Interrupted
                }
                Ok(Err(error)) => {
                    tracing::warn!(
                        job, %slot, attempt, code = error.code(), error = %Chain(&error),
                        "a run failed"
                    );
                    RunEnd::Failed { code: error.code() }
                }
                Err(_) => {
                    // The task is aborted only in the other branches, so it ended by panicking;
                    // the panic hook logged it.
                    tracing::error!(job, %slot, attempt, code = PANICKED, "a run panicked");
                    RunEnd::Failed { code: PANICKED }
                }
            },
            () = self.interrupt.cancelled() => {
                // Not awaited: a run that never yields would hold the shutdown past its grace.
                running.abort();
                tracing::warn!(job, %slot, attempt, "a run was interrupted at the end of the grace");
                RunEnd::Interrupted
            }
            why = give_up => {
                cancel.cancel();
                if tokio::time::timeout(GIVE_UP_GRACE, &mut running).await.is_err() {
                    running.abort();
                }
                match why {
                    GiveUp::LockLost => {
                        tracing::warn!(
                            job, %slot, attempt,
                            "a run was interrupted, since its lock was lost"
                        );
                        RunEnd::Interrupted
                    }
                    GiveUp::TimedOut => {
                        tracing::warn!(
                            job, %slot, attempt, code = TIMED_OUT,
                            "a run reached its deadline, so it was given up"
                        );
                        RunEnd::Failed { code: TIMED_OUT }
                    }
                }
            }
        };
        let took = began.elapsed();
        if let Err(error) = self.runs.finish(id, end, self.clock.now()).await {
            tracing::warn!(
                job, %slot, attempt, error = %Chain(&error),
                "the end of a run could not be recorded"
            );
        }
        metrics.ended(end, took, slot);
        match end {
            RunEnd::Succeeded => {
                tracing::info!(job, %slot, attempt, seconds = took.as_secs_f64(), "a run succeeded");
                Tried::Succeeded
            }
            RunEnd::Failed { .. } => Tried::Failed,
            RunEnd::Interrupted => Tried::Interrupted,
        }
    }
}

/// Lets the lock of `job` go; a failure is logged, since the lock goes with its connection. A
/// release that has not answered within 3 seconds is dropped, which drops the lock.
pub(crate) async fn release(job: &'static str, lock: Box<dyn HeldLock>) {
    match tokio::time::timeout(RELEASE_LIMIT, lock.release()).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => {
            tracing::warn!(job, error = %Chain(&error), "the lock of a job could not be released");
        }
        Err(_) => tracing::warn!(
            job,
            waited_seconds = RELEASE_LIMIT.as_secs(),
            "the release of a job's lock did not answer in time, so the lock was dropped"
        ),
    }
}

/// An error and each of its sources, after a colon, for the logs.
pub(crate) struct Chain<'a>(pub(crate) &'a (dyn Error + 'static));

impl fmt::Display for Chain<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)?;
        let mut source = self.0.source();
        while let Some(cause) = source {
            write!(f, ": {cause}")?;
            source = cause.source();
        }
        Ok(())
    }
}

/// Lower-case ASCII letters and digits, in words joined by single underscores, the first word
/// starting with a letter.
fn is_snake_case(name: &str) -> bool {
    name.starts_with(|first: char| first.is_ascii_lowercase())
        && name.split('_').all(|word| {
            !word.is_empty()
                && word
                    .chars()
                    .all(|letter| letter.is_ascii_lowercase() || letter.is_ascii_digit())
        })
}

/// Why a runner could not be built: a fault of the code that wires it.
#[derive(Debug)]
pub enum RunnerError {
    /// A job's name is not snake_case: lower-case letters and digits, in words joined by single
    /// underscores, the first word starting with a letter.
    NotSnakeCase { job: &'static str },
    /// Two jobs have this name.
    NameTaken { job: &'static str },
    /// A job's schedule has no slot: an interval of zero, or a day of the month outside 1 to 31.
    NoSlots { job: &'static str },
    /// The metrics could not be registered: the registry holds one of their names already.
    Metrics(prometheus::Error),
}

impl fmt::Display for RunnerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotSnakeCase { job } => write!(f, "the job name `{job}` is not snake_case"),
            Self::NameTaken { job } => write!(f, "two jobs are named `{job}`"),
            Self::NoSlots { job } => write!(f, "the schedule of the job `{job}` has no slot"),
            Self::Metrics(_) => {
                f.write_str("the metrics of the job runner could not be registered")
            }
        }
    }
}

impl Error for RunnerError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Metrics(source) => Some(source),
            Self::NotSnakeCase { .. } | Self::NameTaken { .. } | Self::NoSlots { .. } => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PortError;

    #[derive(Debug)]
    struct Cause;

    impl fmt::Display for Cause {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("no connection within 2 seconds")
        }
    }

    impl Error for Cause {}

    #[test]
    fn a_chain_writes_an_error_and_each_of_its_sources() {
        let error = PortError::new(Cause);

        assert_eq!(
            Chain(&error).to_string(),
            "a port of the job runner failed: no connection within 2 seconds"
        );
    }
}
