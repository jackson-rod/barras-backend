//! Fake ports over one shared world, scripted jobs, and a wall clock that follows tokio's paused
//! clock, so that a test moves both at once.

use std::collections::{HashMap, HashSet, VecDeque};
use std::error::Error;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use async_trait::async_trait;
use barras_kernel::Clock;
use prometheus::{Registry, TextEncoder};
use time::{OffsetDateTime, UtcOffset};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::backoff::Jitter;
use crate::{
    Feed, HeldLock, Job, JobError, JobLock, NewRun, PortError, Ports, RetryPolicy, RunEnd, RunLog,
    Runner, STANDARD_DEADLINE, Schedule,
};

pub(super) const MINUTE: Duration = Duration::from_secs(60);

/// The wall clock of a test: it starts at an instant the test picks, and moves with tokio's
/// clock, which the test pauses.
#[derive(Debug)]
pub(super) struct TestClock {
    origin: OffsetDateTime,
    start: Instant,
}

impl Clock for TestClock {
    fn now(&self) -> OffsetDateTime {
        (self.origin + self.start.elapsed()).to_offset(UtcOffset::UTC)
    }
}

/// What the fake ports were asked, in order. A lock's event carries the time it was asked at; a
/// run's start and end carry the times the runner gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Event {
    Taken(String, OffsetDateTime),
    Busy(String, OffsetDateTime),
    Started {
        job: String,
        attempt: u8,
        slot: OffsetDateTime,
        at: OffsetDateTime,
    },
    Finished {
        job: String,
        end: RunEnd,
        at: OffsetDateTime,
    },
    Released(String, OffsetDateTime),
}

pub(super) fn taken(job: &str, at: OffsetDateTime) -> Event {
    Event::Taken(job.to_owned(), at)
}

pub(super) fn busy(job: &str, at: OffsetDateTime) -> Event {
    Event::Busy(job.to_owned(), at)
}

pub(super) fn started(job: &str, attempt: u8, slot: OffsetDateTime, at: OffsetDateTime) -> Event {
    Event::Started {
        job: job.to_owned(),
        attempt,
        slot,
        at,
    }
}

pub(super) fn finished(job: &str, end: RunEnd, at: OffsetDateTime) -> Event {
    Event::Finished {
        job: job.to_owned(),
        end,
        at,
    }
}

pub(super) fn released(job: &str, at: OffsetDateTime) -> Event {
    Event::Released(job.to_owned(), at)
}

/// A call of a fake port, which fails while the test wants it to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Call {
    TryLock,
    Release,
    Start,
    Finish,
    LastSuccess,
}

#[derive(Debug)]
struct Refused;

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the test refused the call")
    }
}

impl Error for Refused {}

#[derive(Debug, Default)]
struct World {
    events: Vec<Event>,
    held_elsewhere: HashSet<String>,
    held_here: HashSet<String>,
    failing: HashSet<Call>,
    /// The job and the slot of each run that started and has not ended.
    running: HashMap<Uuid, (String, OffsetDateTime)>,
    last_success: HashMap<String, OffsetDateTime>,
    instances: HashSet<Uuid>,
    /// How long the lock takes to answer.
    lock_delay: Duration,
    /// Whether a release never answers, as one sent on a dead socket would not.
    release_hangs: bool,
    /// The jobs whose lock this instance held until the server ended its session.
    lost: HashSet<String>,
}

/// The lock and the record of runs, over one world that the test reads and steers.
#[derive(Debug, Clone)]
pub(super) struct Fakes {
    world: Arc<Mutex<World>>,
    clock: Arc<TestClock>,
}

impl Fakes {
    fn world(&self) -> MutexGuard<'_, World> {
        self.world.lock().unwrap()
    }

    pub(super) fn events(&self) -> Vec<Event> {
        self.world().events.clone()
    }

    /// The instances the runs were recorded for.
    pub(super) fn instances(&self) -> Vec<Uuid> {
        self.world().instances.iter().copied().collect()
    }

    pub(super) fn hold_elsewhere(&self, job: &str) {
        self.world().held_elsewhere.insert(job.to_owned());
    }

    pub(super) fn let_go_elsewhere(&self, job: &str) {
        self.world().held_elsewhere.remove(job);
    }

    pub(super) fn fail(&self, call: Call) {
        self.world().failing.insert(call);
    }

    pub(super) fn heal(&self, call: Call) {
        self.world().failing.remove(&call);
    }

    /// Makes the lock take `delay` to answer, as a slow database would.
    pub(super) fn slow_lock(&self, delay: Duration) {
        self.world().lock_delay = delay;
    }

    /// Makes every release wait for an answer that never comes, as one sent to a database cut off
    /// from the instance would. The lock still goes once the runner drops it, as it would with its
    /// connection.
    pub(super) fn hang_release(&self) {
        self.world().release_hangs = true;
    }

    /// Ends the session that holds the lock of `job` here, as a restart of Postgres would: the
    /// lock is free, and its check fails from then on.
    pub(super) fn lose(&self, job: &str) {
        let mut world = self.world();
        world.held_here.remove(job);
        world.lost.insert(job.to_owned());
    }

    /// Records that the last run of `job` that succeeded served `slot`.
    pub(super) fn succeeded(&self, job: &str, slot: OffsetDateTime) {
        self.world().last_success.insert(job.to_owned(), slot);
    }
}

#[async_trait]
impl JobLock for Fakes {
    async fn try_lock(&self, job: &str) -> Result<Option<Box<dyn HeldLock>>, PortError> {
        let delay = self.world().lock_delay;
        if !delay.is_zero() {
            tokio::time::sleep(delay).await;
        }
        let at = self.clock.now();
        let mut world = self.world();
        if world.failing.contains(&Call::TryLock) {
            return Err(PortError::new(Refused));
        }
        if world.held_elsewhere.contains(job) || !world.held_here.insert(job.to_owned()) {
            world.events.push(busy(job, at));
            return Ok(None);
        }
        world.lost.remove(job);
        world.events.push(taken(job, at));
        Ok(Some(Box::new(Held {
            job: job.to_owned(),
            fakes: self.clone(),
        })))
    }
}

#[derive(Debug)]
struct Held {
    job: String,
    fakes: Fakes,
}

#[async_trait]
impl HeldLock for Held {
    async fn check(&mut self) -> Result<(), PortError> {
        if self.fakes.world().lost.contains(&self.job) {
            return Err(PortError::new(Refused));
        }
        Ok(())
    }

    async fn release(self: Box<Self>) -> Result<(), PortError> {
        let hangs = self.fakes.world().release_hangs;
        if hangs {
            std::future::pending::<()>().await;
        }
        let at = self.fakes.clock.now();
        let mut world = self.fakes.world();
        world.events.push(released(&self.job, at));
        if world.failing.contains(&Call::Release) {
            return Err(PortError::new(Refused));
        }
        Ok(())
    }
}

/// A lock goes with its connection: released, refused, or dropped while its release waited.
impl Drop for Held {
    fn drop(&mut self) {
        self.fakes.world().held_here.remove(&self.job);
    }
}

#[async_trait]
impl RunLog for Fakes {
    async fn start(&self, run: &NewRun<'_>) -> Result<Uuid, PortError> {
        let mut world = self.world();
        if world.failing.contains(&Call::Start) {
            return Err(PortError::new(Refused));
        }
        let id = Uuid::now_v7();
        world.running.insert(id, (run.job.to_owned(), run.slot));
        world.instances.insert(run.instance);
        world
            .events
            .push(started(run.job, run.attempt, run.slot, run.started_at));
        Ok(id)
    }

    async fn finish(
        &self,
        id: Uuid,
        end: RunEnd,
        finished_at: OffsetDateTime,
    ) -> Result<(), PortError> {
        let mut world = self.world();
        if world.failing.contains(&Call::Finish) {
            return Err(PortError::new(Refused));
        }
        let (job, slot) = world.running.remove(&id).unwrap();
        if end == RunEnd::Succeeded {
            world.last_success.insert(job.clone(), slot);
        }
        world.events.push(finished(&job, end, finished_at));
        Ok(())
    }

    async fn last_success(&self, job: &str) -> Result<Option<OffsetDateTime>, PortError> {
        let world = self.world();
        if world.failing.contains(&Call::LastSuccess) {
            return Err(PortError::new(Refused));
        }
        Ok(world.last_success.get(job).copied())
    }
}

/// What a scripted run does.
#[derive(Debug, Clone)]
pub(super) enum Step {
    /// Works this long, deaf to its cancellation, then succeeds, or fails with the code.
    Work(Duration, Option<&'static str>),
    /// Waits for its cancellation, then succeeds, or fails with the code.
    UntilCancelled(Option<&'static str>),
    /// Never ends, deaf to its cancellation.
    Forever,
    Panic,
}

pub(super) const SUCCEED: Step = Step::Work(Duration::ZERO, None);

pub(super) fn fail(code: &'static str) -> Step {
    Step::Work(Duration::ZERO, Some(code))
}

/// A job, or a feed, that does a step of its script per run, then `then` at each run after.
#[derive(Debug)]
pub(super) struct Scripted {
    name: &'static str,
    schedule: Schedule,
    retry_policy: RetryPolicy,
    deadline: Duration,
    steps: Mutex<VecDeque<Step>>,
    then: Step,
    starts: Mutex<Vec<OffsetDateTime>>,
    ends: Mutex<Vec<OffsetDateTime>>,
    clock: Arc<TestClock>,
}

/// Notes, by the test's clock, when a run ends: when it returns, panics, or is aborted.
struct Ending<'a>(&'a Scripted);

impl Drop for Ending<'_> {
    fn drop(&mut self) {
        if let Ok(mut ends) = self.0.ends.lock() {
            ends.push(self.0.clock.now());
        }
    }
}

impl Scripted {
    /// When each run started, by the test's clock.
    pub(super) fn starts(&self) -> Vec<OffsetDateTime> {
        self.starts.lock().unwrap().clone()
    }

    /// When each run ended, by the test's clock, an aborted one included.
    pub(super) fn ends(&self) -> Vec<OffsetDateTime> {
        self.ends.lock().unwrap().clone()
    }

    async fn act(&self, cancel: CancellationToken) -> Result<(), JobError> {
        self.starts.lock().unwrap().push(self.clock.now());
        let _ending = Ending(self);
        let step = self.steps.lock().unwrap().pop_front();
        let failure = match step.unwrap_or_else(|| self.then.clone()) {
            Step::Work(took, failure) => {
                tokio::time::sleep(took).await;
                failure
            }
            Step::UntilCancelled(failure) => {
                cancel.cancelled().await;
                failure
            }
            Step::Forever => std::future::pending::<Option<&'static str>>().await,
            Step::Panic => panic!("the scripted run panicked"),
        };
        failure.map_or(Ok(()), |code| Err(JobError::new(code)))
    }
}

#[async_trait]
impl Job for Scripted {
    fn name(&self) -> &'static str {
        self.name
    }

    fn schedule(&self) -> Schedule {
        self.schedule
    }

    fn retry_policy(&self) -> RetryPolicy {
        self.retry_policy
    }

    fn deadline(&self) -> Duration {
        self.deadline
    }

    async fn run(&self, cancel: CancellationToken) -> Result<(), JobError> {
        self.act(cancel).await
    }
}

#[async_trait]
impl Feed for Scripted {
    fn name(&self) -> &'static str {
        self.name
    }

    async fn run(&self, cancel: CancellationToken) -> Result<(), JobError> {
        self.act(cancel).await
    }
}

/// Full jitter that draws the longest wait it may, or the shortest when told, and notes each
/// upper bound it was given.
#[derive(Debug, Default)]
pub(super) struct TestJitter {
    shortest: AtomicBool,
    uppers: Mutex<Vec<Duration>>,
}

impl Jitter for TestJitter {
    fn draw(&self, upper: Duration) -> Duration {
        self.uppers.lock().unwrap().push(upper);
        if self.shortest.load(Ordering::SeqCst) {
            Duration::ZERO
        } else {
            upper
        }
    }
}

/// The world of a test: the fake ports, the clock, the jitter, and the registry of the runner's
/// metrics.
pub(super) struct Harness {
    pub(super) fakes: Fakes,
    pub(super) clock: Arc<TestClock>,
    pub(super) jitter: Arc<TestJitter>,
    pub(super) registry: Registry,
}

impl Harness {
    /// A world whose wall clock starts at `origin` and follows tokio's.
    pub(super) fn at(origin: OffsetDateTime) -> Self {
        let clock = Arc::new(TestClock {
            origin,
            start: Instant::now(),
        });
        Self {
            fakes: Fakes {
                world: Arc::default(),
                clock: Arc::clone(&clock),
            },
            clock,
            jitter: Arc::default(),
            registry: Registry::new(),
        }
    }

    /// Makes the jitter draw no wait at all, instead of the longest.
    pub(super) fn draw_the_shortest_waits(&self) {
        self.jitter.shortest.store(true, Ordering::SeqCst);
    }

    /// The upper bounds the jitter was given, in order.
    pub(super) fn uppers(&self) -> Vec<Duration> {
        self.jitter.uppers.lock().unwrap().clone()
    }

    /// A job on the standard retry policy and the standard deadline.
    pub(super) fn job(
        &self,
        name: &'static str,
        schedule: Schedule,
        steps: impl IntoIterator<Item = Step>,
        then: Step,
    ) -> Arc<Scripted> {
        self.job_with_retries(name, schedule, RetryPolicy::STANDARD, steps, then)
    }

    /// A job on the standard deadline.
    pub(super) fn job_with_retries(
        &self,
        name: &'static str,
        schedule: Schedule,
        retry_policy: RetryPolicy,
        steps: impl IntoIterator<Item = Step>,
        then: Step,
    ) -> Arc<Scripted> {
        self.scripted(name, schedule, retry_policy, STANDARD_DEADLINE, steps, then)
    }

    /// A job on the standard retry policy, with a deadline of its own.
    pub(super) fn job_with_deadline(
        &self,
        name: &'static str,
        schedule: Schedule,
        deadline: Duration,
        steps: impl IntoIterator<Item = Step>,
        then: Step,
    ) -> Arc<Scripted> {
        self.scripted(name, schedule, RetryPolicy::STANDARD, deadline, steps, then)
    }

    fn scripted(
        &self,
        name: &'static str,
        schedule: Schedule,
        retry_policy: RetryPolicy,
        deadline: Duration,
        steps: impl IntoIterator<Item = Step>,
        then: Step,
    ) -> Arc<Scripted> {
        Arc::new(Scripted {
            name,
            schedule,
            retry_policy,
            deadline,
            steps: Mutex::new(steps.into_iter().collect()),
            then,
            starts: Mutex::default(),
            ends: Mutex::default(),
            clock: Arc::clone(&self.clock),
        })
    }

    /// A feed, whose schedule nothing reads.
    pub(super) fn feed(
        &self,
        name: &'static str,
        steps: impl IntoIterator<Item = Step>,
        then: Step,
    ) -> Arc<Scripted> {
        self.job(name, Schedule::Every(MINUTE), steps, then)
    }

    pub(super) fn ports(&self) -> Ports {
        Ports {
            locks: Arc::new(self.fakes.clone()),
            runs: Arc::new(self.fakes.clone()),
            clock: self.clock.clone(),
        }
    }

    pub(super) fn runner(&self, jobs: &[&Arc<Scripted>]) -> Runner {
        self.runner_with_feeds(jobs, &[])
    }

    pub(super) fn runner_with_feeds(
        &self,
        jobs: &[&Arc<Scripted>],
        feeds: &[&Arc<Scripted>],
    ) -> Runner {
        let jobs = jobs
            .iter()
            .map(|job| Arc::clone(job) as Arc<dyn Job>)
            .collect();
        let feeds = feeds
            .iter()
            .map(|feed| Arc::clone(feed) as Arc<dyn Feed>)
            .collect();
        Runner::new(self.ports(), jobs, feeds, &self.registry)
            .unwrap()
            .with_jitter(self.jitter.clone())
    }

    /// The wall clock's time.
    pub(super) fn now(&self) -> OffsetDateTime {
        self.clock.now()
    }

    /// Lets tokio's paused clock, and the wall clock with it, run until `at`.
    pub(super) async fn until(&self, at: OffsetDateTime) {
        let now = self.clock.now();
        assert!(now <= at, "{now} is after {at}");
        tokio::time::sleep((at - now).unsigned_abs()).await;
    }

    /// The samples of the metric `name` in the registry, as the text format writes them.
    pub(super) fn samples(&self, name: &str) -> Vec<String> {
        let text = TextEncoder::new()
            .encode_to_string(&self.registry.gather())
            .unwrap();
        text.lines()
            .filter(|line| line.split(['{', ' ']).next() == Some(name))
            .map(str::to_owned)
            .collect()
    }
}
