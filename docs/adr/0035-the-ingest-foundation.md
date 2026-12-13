# ADR-0035: The ingest foundation

Status: Accepted
Date: 2026-12-12

## Context

- ADR-0013 runs each ingestion job on one instance at a time, under its own Postgres advisory lock, and records each run in `ingest_runs`. ADR-0012 reaches every outside system through an outbound adapter with an explicit timeout, retries with backoff and jitter, typed errors, the attribution its source requires, and a contract test with recorded responses. Neither says how.
- BAR-6 builds that machinery once, before any source exists: the runner, the record of the runs, the template of a provider and the contract harness (BAR-6 spec §1). The market, news and indicator jobs of later tickets use it.
- The owner approved the spec on 2026-12-08. Its **Calls** are accepted with it: the runner as an adapter of its own, a scheduler of our own, `wiremock` in the testkit alone, no Valkey in `barras-ingest` yet, no sample job in the binary, idempotent jobs, the retries, the catch-up, the pruning after 90 days, and fixtures captured by hand.
- The work refined the spec eight times, each numbered in the plan's refinements: a slot that has succeeded already is skipped; the release of a lock and the stop of the runner are bounded; a feed whose lock was lost is given up; the locks' connections stand outside the pool; the providers' contract tests run under `just test`; a recording names its `origin`; a plain `http` origin is refused; and a run that fails after the shutdown cancelled it is recorded `interrupted`. The rest below that the spec does not name is a call of the implementation: each job's own retry policy and deadline, and the details of the runner and of the provider template.

## Decision

### The runner

- `barras-adapter-jobs`, in `crates/adapters/jobs`, is the runner of `barras-ingest`. It is a driving adapter: it calls a job's work on a schedule, as the HTTP adapter calls a use case on a request (spec §3.1). It takes `barras-kernel`, for `Clock`, and async-trait, tokio, tokio-util, tracing, prometheus, time and uuid: no technology crate, and no other adapter.
- It declares its ports: `JobLock`, which takes a job's lock without waiting; `HeldLock`, a lock taken, which checks that it is still held and releases it; and `RunLog`, which records a run's start and end and reads a job's last success. `apps/ingest/src/runner.rs` bridges them to the Postgres adapter, call for call. The time comes from the kernel's `Clock`.
- A `Job` has a name, a schedule, a retry policy, a deadline, and an async `run` that takes a cancellation token and returns `Result<(), JobError>`. A `Feed` has a name and a `run` that goes on until it fails or is cancelled, with no deadline. A name is snake_case and stable: it names the lock, the metrics and the runs.
- `JobError` carries a stable `SCREAMING_SNAKE_CASE` code, and its source for the logs. Its message names the code alone, never the source's text. A job turns a provider's failure into a `JobError` with the provider's code.
- `Runner::new` refuses a name that is not snake_case, a name taken twice, a schedule with no slot, and a registry that holds one of its metrics' names already.
- Each run is a task of its own, so a panic ends that run alone. The run is recorded `failed` with the code `JOB_PANICKED`, and the job keeps its schedule.
- Each try of a slot has a deadline: `STANDARD_DEADLINE`, 10 minutes, unless the job's `deadline()` says otherwise. A try that reaches it is cancelled, aborted 2 seconds later if it has not ended, and recorded `failed` with the code `JOB_TIMED_OUT`, whatever it returned once cancelled; its lock is released, it counts as a failed run, and it is retried as any failed try is, with one warning that names the job and the code. Without it, a run that hangs would hold its job's loop, and its lock, until the next restart.
- Jobs are idempotent: they write with upserts keyed by natural keys, so a run done twice is harmless (spec §3.6). Review enforces it.

### Schedules

- `Schedule::Every(interval)`, `Daily(time)` and `Monthly(day, time)`, read in Bogotá time, UTC−5, which keeps no daylight saving time (`BOGOTA`).
- `Every` runs on a fixed grid, counted from midnight of 1 January 1970 in Bogotá. So every instance agrees on the slots, and an interval that divides a day falls at the same times each day. An interval of zero has no slot.
- `Monthly` on a day past the month's end runs on the month's last day. A day outside 1 to 31 has no slot.
- The scheduler is our own, small, on tokio, so that every rule is tested under tokio's paused clock (spec §3.2). It sleeps at most an hour at a time, then reads the clock again.
- A slot that comes while a run of the job goes on is left out: the next run is the first slot after it ends.

### One instance per slot

- Before each try of a slot, the runner takes the job's lock without waiting. When another instance holds it, the slot is skipped: counted and logged, not recorded.
- Once it holds the lock, the runner reads the job's last success. When that is at or after the slot, another instance has run the slot already: the runner releases the lock and skips the slot, counted and not recorded (plan, refinement 1). The lock keeps runs from overlapping, not a late instance from running a slot again. A failed read runs the slot anyway: a run too many is harmless, a missed slot is not.
- The lock is a session-level advisory lock of Postgres in its two-key form: the namespace `0x42415252` (`BARR`) and the 32-bit FNV-1a hash of the job's name.
- It is held on a connection of its own for the run, taken from the primary pool and detached from it at once. So it does not count against the pool's size, and no connection goes back to the pool holding a lock. The release (`pg_advisory_unlock`), a drop or the network ends that connection, which frees the lock.
- That connection asks the server for TCP keepalives: a probe after 10 seconds of silence, then every 5 seconds, given up after 3. So the lock of a holder that died without a word is freed within about 25 seconds.
- The keepalives and `statement_timeout` are the server's: they never end a client that waits on a socket the network cut, which the system gives up only after about 15 minutes. So the client gives every wait for the server on that connection 2 seconds, each statement of a take and the whole of a release, unlock and close (plan, refinement 2). A take with no answer in time is a lock that cannot be taken. A release with no answer in time drops the connection, which frees the lock on the server; the runner gives a release 3 seconds, and logs a warning when one did not end in time.
- A lock that cannot be taken, or a run whose start cannot be recorded, does not run. It counts as a failed try, and is retried.

### The record of the runs

- `barras.ingest_runs` holds one row per try of a slot, and one per connection of a feed. Its columns are in [the schema](../schema/barras-schema.md).
- The row is written when the run starts, as `running`, and again when it ends: `succeeded`, `failed` with its code, or `interrupted`. The outcome is a CHECK, not an enum type: a value of an enum type can never be dropped.
- `error_code` keeps the job's or the provider's code, never a message or a body.
- `instance` is the id each runner takes at start, a UUID v7, to tell instances apart.
- A job's last success is the slot of its succeeded run that started last. The index `(job, started_at DESC)` serves it, and a job's history.
- `barras-api migrate` applies the migration, as it applies every other, so there is one history (spec §4.5). `barras-ingest` migrates nothing.
- `barras-ingest` runs one job of its own, `prune_ingest_runs`, daily at 03:00 in Bogotá. It deletes the runs that started more than 90 days ago, ended or not. A run that cannot reach the database fails with `DATABASE_UNAVAILABLE`.

### Retries

- Each job has its own `RetryPolicy`: the longest wait before the first retry, the longest wait before any retry, and the tries of a slot, the first included. The spec set one policy for every job (spec §4.1); a source whose limits differ needs its own.
- `RetryPolicy::STANDARD` is every job's unless the job says otherwise: from a minute, doubling, up to an hour, for five tries in all.
- A failed try is retried in its slot after a wait of full jitter, from zero to a bound. The bound starts at the policy's first retry, doubles with each retry, and stops at its longest.
- A job on `Every` never waits longer than its interval. A retry that would start at the next slot or after is dropped, and left to that slot.
- Each try is a row of its own.

### Catch-up and shutdown

- When the runner starts, a `Daily` or `Monthly` job runs its latest slot once when its last success is older, when it has none, or when the read fails. So a deploy across the time of a slot does not skip it.
- A job on `Every` needs no catch-up: its next slot is never far.
- On shutdown the runner stops scheduling and cancels the runs. In `barras-ingest` they get 6 of the 10 seconds of the drain (ADR-0029), the runner's grace; the spec gave them all 10 (plan, refinement 2). A run still going then is aborted, recorded `interrupted`, and its lock released.
- After the grace the runner waits at most 2 seconds for the interrupted runs to be recorded and their locks released, then returns, with a warning. What is left goes with the runtime, and a lock with its connection.
- A run that fails once the shutdown has cancelled it is recorded `interrupted`, not `failed`. So is a run whose deadline comes after the shutdown cancelled it: the grace bounds it from then on.

### Feeds

- A feed holds its lock for as long as the runner runs. While another instance holds it, the runner tries again every 10 seconds, each try counted as a skip. When the holder dies, its lock goes with its connection, and another instance takes the feed over.
- A lock also goes when the server ends its session, as a restart or a failover of Postgres does, while the instance that held it goes on. So while a feed runs, the runner checks its lock every 10 seconds, and before each run after the first; the Postgres adapter checks it with a round trip on the lock's connection, within 2 seconds, and the runner gives a check 3 (plan, refinement 3). A check that fails or has no answer in time is a lost lock: the run is cancelled, aborted when it has not ended 2 seconds later, and recorded `interrupted`, as a run the shutdown ended is, since its source did not fail it. The lock is then dropped, not released, with a warning, and the feed takes its lock again, as it did at start.
- Each run of a feed is recorded. Its slot is the time it starts. Its `attempt` is 1 for the first run after the feed takes its lock. After that it is one more than the runs that ended in a row since the last one that stayed up a minute or longer, that one included, or since the lock was taken when none did. So a run after one that stayed up is attempt 2, and each run before it that ended within a minute of its start adds one.
- When a run ends, the feed starts again after a wait of full jitter: from a second, doubling with each run in a row that ended within a minute, up to a minute.

### Metrics

- The runner's metrics go to the registry the composition root hands in, each labelled with the job's name:
  - `ingest_job_runs_total`, by `job` and `outcome`: `succeeded`, `failed` or `interrupted`;
  - `ingest_job_run_seconds`, by `job`;
  - `ingest_job_skipped_total`, by `job`: another instance held the lock or ran the slot;
  - `ingest_job_last_success_timestamp_seconds`, by `job`: the slot of the last success;
  - `ingest_feed_connected`, by `job`: 1 while a run of the feed goes on in this instance.

### The provider template

- `barras-adapter-providers` holds one provider per outside source, each built from one template (spec §4.3).
- `ProviderClient` is the template's HTTP client: reqwest without default features, HTTP/1.1 alone, over rustls on `ring` with the operating system's root certificates (`rustls-platform-verifier`). No OpenSSL, and no HTTP/2, so no release build takes `h2`.
- `ClientSettings` gives a connect timeout of 2 seconds, a request timeout of 10 seconds and a body of at most 8 MiB, unless the provider sets its own.
- The user agent is `barras-ingest/<version>`. No proxy is read from the environment. `rustls-platform-verifier` reads the roots where the system keeps them: on Linux where OpenSSL would, `SSL_CERT_FILE` and `SSL_CERT_DIR` included. No redirect is followed: a redirect is an unexpected response.
- A request goes only to an `https` URL, or to an `http` one whose host is loopback (`127.0.0.0/8`, `::1` or `localhost`), as a recorded source's is. Any other URL is refused before a request, with `InsecureOrigin`, and makes no attempt: plain HTTP would carry the request, a key in its query included, in the clear.
- Every request is a GET, so idempotent. It is made again after a timeout, a connection error, a 5xx or a 429: at most three attempts in all, each retry after a wait of full jitter, from 250 ms and doubling.
- A 429's `Retry-After`, in seconds or as an HTTP date, is waited for when it is 30 seconds or less. A longer one goes back to the caller at once. Any other 4xx, and an unexpected response, are not retried.
- `ProviderError` says why a request failed, with a stable code:
  - `Timeout`, `PROVIDER_TIMEOUT`;
  - `Unavailable`, `PROVIDER_UNAVAILABLE`: the connection failed, the exchange broke off, or the source answered 5xx;
  - `RateLimited { retry_after }`, `PROVIDER_RATE_LIMITED`: a 429;
  - `Rejected { status }`, `PROVIDER_REJECTED`: any other 4xx;
  - `UnexpectedResponse`, `PROVIDER_UNEXPECTED_RESPONSE`: a redirect or another status, a body over the limit, not JSON, or not the document;
  - `InsecureOrigin`, `PROVIDER_INSECURE_ORIGIN`: a URL that is not `https`, nor `http` on a loopback host. It is never retried.
- Its sentence quotes no body, no query, no header and no URL. Its source, `Cause`, says what lay behind it in the adapter's words, and never keeps reqwest's or serde_json's text. A JSON error keeps its line and column alone.
- Each provider declares the `Attribution` its source requires: the source, the text and the link.
- `ProviderMetrics::register` puts their metrics in the registry the composition root hands in: `provider_requests_total`, by `provider` and `outcome` (`succeeded`, `timeout`, `unavailable`, `rate_limited`, `rejected` or `unexpected_response`), and `provider_request_seconds`, by `provider`. Each attempt counts as a request; a URL refused before a request counts none.
- A provider's name is snake_case: `ProviderClient::new` refuses any other.
- Behind the `testing` feature, `SampleProvider` reads one JSON document under a base URL. It shows the template's shape, for the tests. It refuses a base URL that is not `https`, nor `http` on a loopback host, with `BuildError::BaseUrl`, whose sentence quotes no URL; its `Debug` names the source's host alone, since a URL's user, path and query can hold a key. The binary wires no provider yet (spec §3.5).

### The contract harness

- The testkit's `RecordedSource` is a wiremock server on `127.0.0.1:0` that answers from a recording (spec §3.3, §4.4).
- A recording is JSON: an `origin`, then its exchanges. Each exchange is a request (the method, the path, and the query when there is one) and its response (the status, headers, a body file beside the recording, and a delay).
- Each exchange answers one request. A request with no exchange left is answered 404, and fails the test when the source is dropped. So does an exchange no request asked for.
- `origin` says where the exchanges come from: the source's URL and the capture date, or that they were written by hand. A recording without one is refused.
- Recordings live in `tests/fixtures/<provider>/` of the providers adapter. They are captured by hand and scrubbed of anything secret. The sample's are written by hand, since it has no real source.
- A provider's contract tests run it against recorded sources. They live in the adapter's `src/tests/`, since they need its `testing` feature (ADR-0027). They need no Docker, so `just test` runs them.

### `barras-ingest`

- `INGEST_DATABASE_URL` is a `Secret`, under the rule of `API_DATABASE_URL` (ADR-0030). `INGEST_DATABASE_POOL_SIZE` is the most connections its pool opens, from 1, for the run records and the readiness probe.
- The pool is built without connecting, as `barras-api`'s are. One URL, so one pool serves the writes and the reads. Its connections name `barras-ingest` to Postgres. It is closed however the serving ended.
- The internal port's readiness has one probe, `postgres`, critical: no job runs without its lock and its record. While Postgres is down, `GET /health` answers 503 and the binary goes on serving.
- `build_app` takes `Dependencies`: the metrics, the pool, and the jobs besides its own. The binary hands in none until the first source's ticket (spec §3.5); a test hands in its own. No feed is wired yet.
- The runner's metrics go to the HTTP adapter's registry (`Metrics::registry()`), so the internal `GET /metrics` serves them.
- `serve` starts the runner beside the internal server. One shutdown starts both: the server answers the requests in flight while the runner cancels its runs. `serve` returns once both are done.
- The 10 seconds after a signal are shared out: 6 for the runs, 2 more for the records and the releases of those interrupted, each release within its 3 seconds; `serve` waits at most 9 seconds from the signal for the drain and the runner together, then returns with a warning; the pool gets the last second to close, and the binary logs a warning when it did not (plan, refinement 2). A pool's close waits for every connection it lent, which a task left running could keep.
- `barras-ingest` takes no Valkey yet (spec §3.4).

### Crates and bans

- New workspace dependencies: `reqwest` 0.13 without default features, with `rustls-no-provider`; `rustls` 0.23 with `ring` alone; `rustls-platform-verifier` 0.7; `httpdate`; and `wiremock` 0.6, for the testkit.
- `deny.toml` bans `wiremock`, with `barras-testkit` as its one wrapper. It serves through `hyper` and `hyper-util`, so without the ban a crate could serve HTTP past theirs.
- `hyper` and `hyper-util` gain `reqwest` and `wiremock` as wrappers, and `hyper-rustls` gains `reqwest`, its TLS connector. The ban on `reqwest`, with the providers adapter as its wrapper, stands.
- `webpki-root-certs` may carry `CDLA-Permissive-2.0`, through `[[licenses.exceptions]]`: the owner's decision of 2026-12-08. It is Mozilla's root-certificate data, a dependency of `rustls-platform-verifier` on wasm32 alone, so no binary builds it; cargo-deny reads every target. Another crate under that licence is refused.
- `hyper-util` stays under `third-party` in `[traversal-excludes]` of `.config/hakari.toml`. reqwest takes it with `client-legacy` in every build, and the HTTP adapter's test client in its tests alone.
- `check-arch` gains no rule: the jobs adapter is an adapter like the others.

## Consequences

- A new source is a provider on the template, a job or a feed with a stable name, and contract tests against its recordings. Its job writes with upserts on natural keys.
- Cost: each running job and feed holds a connection for its lock, outside the pool and its `INGEST_DATABASE_POOL_SIZE`. Postgres's `max_connections` must count them.
- A lock is lost with its connection, so a second instance can start a run while the first goes on (spec §11, risk 1). Idempotent jobs make that harmless; the lock alone cannot. A feed whose lock was lost stops within about 15 seconds: its next check, the check's 3 seconds, and the run's 2. A slot's run is not checked: its deadline bounds it, and its job is idempotent.
- A job that ignores its cancellation holds the shutdown for the 6 seconds of the grace. Then its run is aborted and recorded `interrupted` (spec §11, risk 2).
- A try that reaches its deadline is aborted, and an abort takes effect only where the run awaits. A run that never yields goes on after it, beside the retry that takes its lock; idempotent jobs make that harmless. A job whose run can take longer than 10 minutes sets its own `deadline()`.
- A slot's tries are counted per instance: two instances that each fail the same slot can try it more often in all than its `RetryPolicy` says, five times for `RetryPolicy::STANDARD`. It stays bounded, since an instance that finds the lock busy skips the slot, so no instance tries it more than its policy says.
- A lock's key is the 32-bit FNV-1a hash of its job's name, so two names could collide, and their jobs would then skip each other's slots. No guard refuses such a pair yet. It would belong in `build_app` of `apps/ingest`, which sees every job's name and may reach the postgres adapter's keys; the jobs adapter cannot reach the postgres adapter.
- A network cut between an instance and Postgres costs a job's loop at most 3 seconds per release, and the shutdown at most its 10 seconds. A run then left unrecorded stays `running` in `ingest_runs`.
- `barras-ingest` migrates nothing: until `barras-api migrate` has applied `ingest_runs`, no run can be recorded, and so none runs.
- Until the first source's ticket, the binary runs `prune_ingest_runs` alone, with no feed and no provider. So it serves no `provider_*` metric yet.
- ADR-0012 and ADR-0013 keep their Decisions, which this record builds; each points here.
- Left to later tickets: Valkey in `barras-ingest`, to publish ticks (spec §3.4), and a recording command, with the first real provider (spec §4.4).
- Pointer: ADR-0040, proposed, gives each binary its own user agent, `<binary>/<version>`, so that `barras-api`, which takes the providers adapter with BAR-15's sign-in routes, sends `barras-api/<version>` where the Decision names `barras-ingest/<version>` alone. It also adds the template's second shape, email over SMTP.
