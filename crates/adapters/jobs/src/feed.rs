//! The task of a feed: it takes the feed's lock, trying again while another instance holds it,
//! and keeps the feed running under it until the runner stops.

use std::sync::Arc;
use std::time::Duration;

use tokio::time::Instant;

use crate::backoff::longest_wait;
use crate::job::Feed;
use crate::metrics::JobMetrics;
use crate::ports::HeldLock;
use crate::runner::{Chain, Context, release};

/// How long a feed waits before it tries again to take its lock, while another instance holds it
/// or the lock cannot be taken. When the instance that holds it dies, the lock goes with its
/// connection, and the feed is taken over within this time.
const LOCK_RETRY: Duration = Duration::from_secs(10);

/// The longest wait before the first reconnection of a feed; each one after may wait twice as
/// long as the one before.
const FIRST_RECONNECTION: Duration = Duration::from_secs(1);

/// No reconnection waits longer than a minute.
const LONGEST_RECONNECTION: Duration = Duration::from_secs(60);

/// A run that stays up this long starts the count of the reconnections again.
const STAYED_UP: Duration = Duration::from_secs(60);

/// Takes the lock of `feed`, holds it while the feed runs, and releases it when the runner stops.
pub(crate) async fn run(context: Arc<Context>, feed: Arc<dyn Feed>, metrics: JobMetrics) {
    let name = feed.name();
    let Some(lock) = take_lock(&context, name, &metrics).await else {
        return;
    };
    // The lock may come as the runner stops, while the database was slow to answer.
    if !context.stop.is_cancelled() {
        hold(&context, &feed, &metrics).await;
    }
    release(name, lock).await;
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

/// Runs the feed until the runner stops. Each run is recorded; one that ends is followed by
/// another, after a wait of full jitter: from a second, doubling with each run in a row that
/// ended within a minute of its start, up to a minute.
async fn hold(context: &Context, feed: &Arc<dyn Feed>, metrics: &JobMetrics) {
    let name = feed.name();
    // The runs that ended in a row, counted from the last one that stayed up, that one included.
    let mut ended = 0_u32;
    loop {
        let attempt = u8::try_from(ended.saturating_add(1)).unwrap_or(u8::MAX);
        let began = Instant::now();
        let running = Arc::clone(feed);
        let spawn = move |cancel| tokio::spawn(async move { running.run(cancel).await });
        context
            .run_recorded(name, metrics, None, attempt, spawn)
            .await;
        if context.stop.is_cancelled() {
            return;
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
            return;
        }
    }
}
