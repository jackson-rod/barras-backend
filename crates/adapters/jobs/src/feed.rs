//! The task of a feed: it takes the feed's lock, trying again while another instance holds it,
//! and keeps the feed running under it until the runner stops, or until the lock is lost, when
//! it gives the feed up and takes the lock again.

use std::sync::Arc;
use std::time::Duration;

use tokio::time::Instant;

use crate::backoff::longest_wait;
use crate::job::Feed;
use crate::metrics::JobMetrics;
use crate::ports::HeldLock;
use crate::runner::{Chain, Context, GiveUp, release};

/// How long a feed waits before it tries again to take its lock, while another instance holds it
/// or the lock cannot be taken. When the instance that holds it dies, the lock goes with its
/// connection, and the feed is taken over within this time. A feed that runs checks its lock as
/// often, so that two instances run it together for little longer than this.
const LOCK_RETRY: Duration = Duration::from_secs(10);

/// The most a check of a lock may take. A lock's port bounds its own, within this; a check with
/// no answer counts as a lost lock.
const CHECK_LIMIT: Duration = Duration::from_secs(3);

/// The longest wait before the first reconnection of a feed; each one after may wait twice as
/// long as the one before.
const FIRST_RECONNECTION: Duration = Duration::from_secs(1);

/// No reconnection waits longer than a minute.
const LONGEST_RECONNECTION: Duration = Duration::from_secs(60);

/// A run that stays up this long starts the count of the reconnections again.
const STAYED_UP: Duration = Duration::from_secs(60);

/// Takes the lock of `feed`, holds it while the feed runs, and releases it when the runner stops.
/// A lock found lost is dropped, and taken again.
pub(crate) async fn run(context: Arc<Context>, feed: Arc<dyn Feed>, metrics: JobMetrics) {
    let name = feed.name();
    loop {
        let Some(mut lock) = take_lock(&context, name, &metrics).await else {
            return;
        };
        // The lock may come as the runner stops, while the database was slow to answer.
        if context.stop.is_cancelled() {
            release(name, lock).await;
            return;
        }
        if hold(&context, &feed, &metrics, lock.as_mut()).await == Held::Stopped {
            release(name, lock).await;
            return;
        }
        // Not released: its session is gone, or cannot be reached. Dropped, it closes its
        // connection, which frees the lock if that session still held it.
        drop(lock);
    }
}

/// Why a feed stopped holding its lock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Held {
    /// The runner stopped.
    Stopped,
    /// The lock was found lost.
    Lost,
}

/// Takes the lock of the feed `name`, trying again while another instance holds it or the lock
/// cannot be taken: `None` when the runner stops first.
async fn take_lock(
    context: &Context,
    name: &'static str,
    metrics: &JobMetrics,
) -> Option<Box<dyn HeldLock>> {
    loop {
        match context.locks.try_lock(name).await {
            Ok(Some(lock)) => return Some(lock),
            Ok(None) => {
                metrics.skipped();
                tracing::debug!(job = name, "another instance holds the lock of a feed");
            }
            Err(error) => tracing::warn!(
                job = name, error = %Chain(&error),
                "the lock of a feed could not be taken"
            ),
        }
        if !context.sleep(LOCK_RETRY).await {
            return None;
        }
    }
}

/// Runs the feed under `lock` until the runner stops or the lock is lost. Each run is recorded;
/// one that ends is followed by another, after a wait of full jitter: from a second, doubling
/// with each run in a row that ended within a minute of its start, up to a minute. The lock is
/// checked every 10 seconds while a run goes on, and before each run after the first: once it
/// is found lost, the run is given up and recorded as interrupted.
async fn hold(
    context: &Context,
    feed: &Arc<dyn Feed>,
    metrics: &JobMetrics,
    lock: &mut dyn HeldLock,
) -> Held {
    let name = feed.name();
    // The runs that ended in a row, counted from the last one that stayed up, that one included.
    let mut ended = 0_u32;
    loop {
        if ended > 0 && !still_held(name, lock).await {
            return Held::Lost;
        }
        let attempt = u8::try_from(ended.saturating_add(1)).unwrap_or(u8::MAX);
        let began = Instant::now();
        let running = Arc::clone(feed);
        let spawn = move |cancel| tokio::spawn(async move { running.run(cancel).await });
        let mut lost = false;
        let watching = async {
            watch(name, &mut *lock).await;
            lost = true;
            GiveUp::LockLost
        };
        context
            .run_recorded(name, metrics, None, attempt, spawn, watching)
            .await;
        if context.stop.is_cancelled() {
            return Held::Stopped;
        }
        if lost {
            return Held::Lost;
        }
        ended = if began.elapsed() < STAYED_UP {
            ended.saturating_add(1)
        } else {
            1
        };
        let upper = longest_wait(FIRST_RECONNECTION, ended, LONGEST_RECONNECTION);
        let wait = context.jitter.draw(upper);
        tracing::info!(
            job = name,
            seconds = wait.as_secs_f64(),
            "a feed will reconnect"
        );
        if !context.sleep(wait).await {
            return Held::Stopped;
        }
    }
}

/// Checks `lock` every 10 seconds, and returns once it is found lost.
async fn watch(name: &'static str, lock: &mut dyn HeldLock) {
    loop {
        tokio::time::sleep(LOCK_RETRY).await;
        if !still_held(name, lock).await {
            return;
        }
    }
}

/// Whether `lock` is still held: false, with a warning, when its check fails or has no answer
/// within 3 seconds.
async fn still_held(name: &'static str, lock: &mut dyn HeldLock) -> bool {
    match tokio::time::timeout(CHECK_LIMIT, lock.check()).await {
        Ok(Ok(())) => true,
        Ok(Err(error)) => {
            tracing::warn!(
                job = name, error = %Chain(&error),
                "the lock of a feed was lost, so the feed is given up until it takes the lock again"
            );
            false
        }
        Err(_) => {
            tracing::warn!(
                job = name,
                waited_seconds = CHECK_LIMIT.as_secs(),
                "the check of a feed's lock did not answer in time, so the lock counts as lost"
            );
            false
        }
    }
}
