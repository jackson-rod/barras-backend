//! The task of a job on a schedule: it waits for each slot and runs it under the job's lock.

use std::sync::Arc;

use time::OffsetDateTime;

use crate::job::Job;
use crate::metrics::JobMetrics;
use crate::runner::{Chain, Context, Tried, release};

/// Runs each slot of `job`'s schedule, one after another, until the runner stops. A slot that
/// comes while a run goes on is left out: the next run is the first slot after it ends.
pub(crate) async fn run(context: Arc<Context>, job: Arc<dyn Job>, metrics: JobMetrics) {
    let schedule = job.schedule();
    while let Some(slot) = schedule.next_after(context.clock.now()) {
        if !context.sleep_until(slot).await {
            return;
        }
        try_slot(&context, &job, &metrics, slot, 1).await;
    }
}

/// One try of `slot`, under the job's lock, taken without waiting.
async fn try_slot(
    context: &Context,
    job: &Arc<dyn Job>,
    metrics: &JobMetrics,
    slot: OffsetDateTime,
    attempt: u8,
) -> Tried {
    let name = job.name();
    let lock = match context.locks.try_lock(name).await {
        Ok(Some(lock)) => lock,
        Ok(None) => {
            metrics.skipped();
            tracing::info!(
                job = name, %slot, attempt,
                "a run was skipped: another instance holds the job's lock"
            );
            return Tried::Skipped;
        }
        Err(error) => {
            tracing::warn!(
                job = name, %slot, attempt, error = %Chain(&error),
                "the lock of a job could not be taken, so it did not run"
            );
            return Tried::NotRun;
        }
    };
    let tried = if context.stop.is_cancelled() {
        Tried::NotRun
    } else {
        let job = Arc::clone(job);
        let spawn = move |cancel| tokio::spawn(async move { job.run(cancel).await });
        context
            .run_recorded(name, metrics, slot, attempt, spawn)
            .await
    };
    release(name, lock).await;
    tried
}
