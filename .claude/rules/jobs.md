---
paths:
  - "crates/adapters/jobs/**"
  - "apps/ingest/src/runner.rs"
  - "apps/ingest/src/lib.rs"
---

# The job runner

## Outside systems

- Each ingestion job runs on one instance at a time under its own Postgres advisory lock, and records each run in `ingest_runs` (ADR-0013). The jobs and their frequencies are listed in ADR-0013, and the rates' in ADR-0043.
- The jobs run under the runner of `barras-adapter-jobs`, a driving adapter that declares its ports, `JobLock`, `HeldLock` and `RunLog`, which `apps/ingest/src/runner.rs` bridges to the Postgres adapter (ADR-0035):
  - A `Job` has a snake_case, stable name, which names its lock, its metrics and its runs; a schedule; a `RetryPolicy`; a deadline; and a `run` that takes a cancellation token and returns `Result<(), JobError>`. A `JobError` carries a stable code; its message names the code alone. A `Feed` runs until it fails or is cancelled, with no deadline.
  - A job is idempotent: it writes with upserts keyed by natural keys, so a run done twice is harmless.
  - Schedules are in Bogotá time, UTC−5: `Every(interval)` on a grid counted from midnight of 1 January 1970 there, `Daily(time)` and `Monthly(day, time)`, whose day past the month's end is its last.
  - Each try of a slot takes the job's advisory lock without waiting, on a connection of its own detached from the primary pool, with TCP keepalives that free the lock of a dead holder within about 25 seconds. The client gives each wait for the server on that connection 2 seconds, a release's unlock and close together, and drops the connection when they run out, which frees the lock; the runner gives a release 3 seconds. A lock another instance holds skips the slot; so does a slot whose success is recorded already. Both count in `ingest_job_skipped_total`, and neither is recorded.
  - `barras.ingest_runs` holds one row per try and per connection of a feed: `running` at its start, then `succeeded`, `failed` with its code, or `interrupted`. `error_code` is a stable code, never a message. `barras-api migrate` applies its migration; `barras-ingest` migrates nothing. Its job `prune_ingest_runs` deletes, daily at 03:00, the runs that started more than 90 days ago.
  - A failed try is retried in its slot as the job's `RetryPolicy` says: `RetryPolicy::STANDARD`, unless the job sets its own, waits full jitter from a minute, doubling, up to an hour, for five tries in all. A job on `Every` never waits longer than its interval, and a retry that would reach the next slot is left to it.
  - At start, a `Daily` or `Monthly` job whose latest slot has no success runs it once. A panic is recorded `failed` with `JOB_PANICKED`. A try that reaches its job's deadline, `STANDARD_DEADLINE` of 10 minutes unless the job sets its own `deadline()`, is cancelled, aborted 2 seconds later if it has not ended, recorded `failed` with `JOB_TIMED_OUT` whatever it returned once cancelled, and its lock released; it is retried as any failed try is, and logs one warning. A run the shutdown cancelled before its deadline stays `interrupted`. On shutdown the runs are cancelled, then aborted at the end of the runner's grace, 6 seconds in `barras-ingest`, and recorded `interrupted`; the runner waits at most 2 more seconds for those records and releases. `serve` stops waiting for the drain and the runner 9 seconds after the signal, and the pool gets the last second to close.
  - A feed holds its lock for as long as the runner runs, tried every 10 seconds while another instance holds it, and starts again after a run ends, after full jitter from 1 second up to 60. While it runs, its lock is checked every 10 seconds and before each reconnection, by a round trip on the lock's connection within 2 seconds. A lost lock, a check that fails or has no answer within 3 seconds, cancels the run, aborts it 2 seconds later if it has not ended, records it `interrupted`, drops the lock and takes it again.
