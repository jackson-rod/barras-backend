# BAR-6: The ingest foundation

Date: 2026-12-08. Status: approved by the owner on 2026-12-08.

Ticket: BAR-6 (F-06), <https://trello.com/c/ah9x7ckY>. It depends on BAR-4, whose pools, migrations, testkit containers and `Secret` it reuses. Design: [foundation design](2026-11-15-barras-foundation-design.md) §6.1 and §6.11; [ADR-0012](../adr/0012-outside-systems-are-ports.md), [ADR-0013](../adr/0013-ingestion-jobs.md), ADR-0006, ADR-0027, ADR-0029 and ADR-0030.

**Call** marks a decision of this spec that the owner has not confirmed one by one. Approving the spec accepts them.

## 1. Intent

`barras-ingest` must run scheduled jobs and live feeds safely before any real source exists. Its market, news and indicator jobs come in later tickets, and each needs the same machinery: a schedule, one instance at a time, a record of what ran, retries that do not hammer a fragile source, and adapters built the same way with contract tests.

After this ticket:

- A sample job runs once per slot, even when two instances of `barras-ingest` are up.
- A run whose source fails is recorded in `ingest_runs` with its error code, and is retried with backoff.
- A provider adapter is built from a template: an explicit timeout, retries with backoff and jitter, typed errors, and the attribution its source requires.
- A contract-test harness replays a recorded response in a test.
- `barras-ingest` reports its jobs' health and metrics on its internal port.

## 2. Scope

In scope:

1. `barras-adapter-jobs`, a new driving adapter: the job runner, with schedules, locks, run records, retries, feeds, shutdown and metrics (section 4.1).
2. `barras-adapter-postgres`: advisory locks, the `ingest_runs` table and its repository, and the pruning of old runs.
3. `barras-adapter-providers`: the provider template, and a sample provider behind `testing`.
4. `barras-testkit`: the contract-test harness.
5. `barras-ingest`: its database settings, the wiring, the `postgres` probe, and the jobs' close on shutdown.
6. Checks: the bans and the workspace-hack that the new crates need.
7. Docs: one ADR, `CLAUDE.md`, the schema document and `README.md`.

Not in this ticket:

- Real sources and their jobs: Binance and Buda (the markets ticket), news (the news ticket), TRM, DANE and bank rates (the indicators tickets).
- Publishing to Valkey. `INGEST_VALKEY_URL` comes with the first feed that publishes (section 3.4).
- Backfills, a jobs UI, and changing a schedule without a deploy.

## 3. Decisions

### 3.1 The runner is a driving adapter of its own (**Call**)

The runner calls the modules' use cases on a schedule, as the HTTP adapter calls them on a request. So it is an adapter, `crates/adapters/jobs` (`barras-adapter-jobs`), which takes tokio and declares the ports it needs: `JobLock` and `RunLog`. `barras-ingest` bridges those ports to the Postgres adapter, since adapters do not depend on each other.

The other places are worse. A module may not take a runtime. The kernel holds no I/O. And `apps/ingest` is a composition root only.

### 3.2 The scheduler is ours, small and tested under a paused clock (**Call**)

The schedules are few and plain: every N seconds or minutes, daily at a time, monthly on a day at a time. A small scheduler on tokio, written here, keeps every rule testable with tokio's paused clock. A scheduler crate, such as `tokio-cron-scheduler`, would bring its own clock and its own store.

Calendar schedules are written in Bogotá time, UTC−5. Colombia keeps no daylight saving time, so a fixed offset of the `time` crate is exact, and no time-zone database is needed.

### 3.3 The contract harness is `wiremock`, in the testkit alone (**Call**)

The testkit may not take `hyper` or `axum` directly. `wiremock` (MIT or Apache-2.0) serves recorded responses on `127.0.0.1:0` and fails a test on a request it does not expect. It joins the bans with `barras-testkit` as its only wrapper, and becomes a wrapper of `hyper` and `hyper-util`.

### 3.4 No Valkey in `barras-ingest` yet (**Call**)

BAR-5's spec said `INGEST_VALKEY_URL` would come in this ticket. No job here publishes anything, so the variable would be read and never used. It comes with the first feed that publishes ticks, in the markets ticket.

### 3.5 No sample job in the binary (**Call**)

The binary registers no job until the first real source. The sample job lives behind `testing`. The tests run two instances of the ingest app in one process, each with its own pool, against one Postgres container. Advisory locks belong to a database session, so two pools contend exactly as two processes would. One process test checks the binary as wired: it starts with no job and answers its health with the `postgres` probe.

### 3.6 Jobs are idempotent (**Call**)

A session lock is lost when its connection drops, and another instance may then start the same run. Every job must therefore write with upserts keyed by natural keys, so that a run done twice is harmless. The runner cannot enforce this; review does, and the ADR says so.

## 4. Crates and layers

### 4.1 `barras-adapter-jobs`

- **The jobs.** A `Job` has a name (snake_case, stable, used in locks, metrics and `ingest_runs`), a schedule, a retry policy, and an async `run` that takes a cancellation token and returns `Result<(), JobError>`. `JobError` carries a stable code and never the source's text.
- **The schedules.** `Every(duration)`, `Daily(time)` and `Monthly(day, time)` in Bogotá time; a day past the month's end means the month's last day.
- **One instance per run.** Before each run, the runner asks `JobLock` for the job's lock without waiting. When another instance holds it, the run is skipped and counted, not recorded.
- **The run record.** A run is recorded when it starts and when it ends, through `RunLog`: `succeeded`, `failed` with its error code, or `interrupted`.
- **Retries.** A failed run is retried in its slot with exponential backoff and full jitter: from one minute, doubling, capped at the job's interval or one hour, for at most five attempts (**Call**). Each attempt is a row of its own.
- **Catch-up.** A calendar job whose last success is older than its latest slot runs once when the runner starts (**Call**), so a deploy across 6 p.m. does not skip a day.
- **Feeds.** A feed is a job that runs until it fails or is cancelled, holding its lock the whole time. When it fails, the failure is recorded and it reconnects with backoff and jitter. When its instance dies, the session lock goes with the connection, and another instance takes the feed over.
- **Shutdown.** On SIGTERM, the runner stops scheduling and cancels what runs. A job gets the 10 seconds of the drain (ADR-0029). One still running then is recorded as `interrupted`, its lock is released, and the binary exits 0.
- **Metrics,** in the registry handed in, with labels from code alone:
  - `ingest_job_runs_total{job,outcome}`;
  - `ingest_job_run_seconds{job}`;
  - `ingest_job_skipped_total{job}`;
  - `ingest_job_last_success_timestamp_seconds{job}`;
  - `ingest_feed_connected{job}`.

### 4.2 `barras-adapter-postgres`

- **Advisory locks.** `pg_try_advisory_lock` in its two-key form: a fixed namespace, and a stable hash of the job's name. The lock is held on a connection kept for the run, and released with `pg_advisory_unlock` or by closing that connection.
- **`ingest_runs`,** in a migration, with its repository. Run ids are UUID v7, as every id is (ADR-0008); the columns are in section 6.
- **Pruning.** A built-in daily job deletes runs older than 90 days (**Call**). Trend scores alone write half a million rows a year.

### 4.3 `barras-adapter-providers`

- **The template.** `reqwest` with rustls and no default features; no OpenSSL.
  - Timeouts: a connect timeout of 2 seconds and a request timeout of 10 seconds by default; a provider may set its own.
  - Retries: an idempotent request is retried after a timeout, a connection error, a 5xx or a 429, at most three attempts in all, with full jitter from 250 ms. A 429 honours `Retry-After` up to a cap.
  - Errors: `ProviderError` has `Timeout`, `Unavailable`, `RateLimited { retry_after }`, `Rejected { status }` and `UnexpectedResponse`, each with a stable code. Its `Display` never quotes a body, a URL's query or a header.
  - Each provider declares its `Attribution`: the source, the text, the link.
  - The user agent is `barras-ingest/<version>`, naming no person or company contact.
- **The sample provider,** behind `testing`: it reads a JSON document from a base URL. It shows the template's shape, and the sample job uses it.
- **Metrics:** `provider_requests_total{provider,outcome}` and `provider_request_seconds{provider}`.

### 4.4 `barras-testkit`

- **`RecordedSource`:** a `wiremock` server on `127.0.0.1:0`, loaded from a recording. A recording holds the expected method, path and query, then the response's status, headers and body file. Any other request fails the test.
- **Fixtures** live beside each provider's tests, in `tests/fixtures/<provider>/`, with the source's URL and the capture date in a note. They are captured by hand and scrubbed of anything secret (**Call**); a recording command can come with the first real provider.

### 4.5 `barras-ingest`

- **Settings:** `INGEST_DATABASE_URL`, a `Secret` under the same rule as `API_DATABASE_URL`, and `INGEST_DATABASE_POOL_SIZE`.
- **The pool** is built lazily, as `barras-api`'s are, so the binary serves while Postgres is down and its readiness answers 503. Each running job or feed holds one connection for its lock, so the pool must be at least the number of jobs that can run at once, plus one for the run records. The plan settles whether the locks take their connections from the pool or open their own.
- **Readiness:** the probe `postgres`, critical.
- **The runner:** wired with its bridges and no jobs. The `testing` build of the app's dependencies can hand it jobs, as `barras-api`'s `Dependencies` hand the gateway a verifier.
- **Migrations:** `barras-api migrate` applies them, including `ingest_runs`. There is one history.

## 5. Configuration

| Variable | What it holds | In `.env.example` |
| --- | --- | --- |
| `INGEST_DATABASE_URL` | Postgres for the ingest jobs, a `Secret` | the local database of `compose.yaml` |
| `INGEST_DATABASE_POOL_SIZE` | the pool's size | `4` |

## 6. `ingest_runs`

| Column | Type | Notes |
| --- | --- | --- |
| `id` | `uuid` | UUID v7, primary key |
| `job` | `text` | the job's name |
| `attempt` | `smallint` | 1 for the first try of a slot |
| `slot` | `timestamptz` | the scheduled time this run serves |
| `started_at` | `timestamptz` | |
| `finished_at` | `timestamptz` | null while it runs |
| `outcome` | `text` | `running`, `succeeded`, `failed` or `interrupted`, with a CHECK |
| `error_code` | `text` | the job's or provider's code when it failed; never a message or a body |
| `instance` | `uuid` | a random id each process takes at start, to tell instances apart |

There is an index on `(job, started_at DESC)`, for the catch-up check and for reading a job's history.

## 7. Tests

- **Unit, under tokio's paused clock:**
  - the next slot of every schedule kind, months' ends included;
  - backoff and jitter bounds;
  - the retry policy;
  - the runner with fake ports: a skip when the lock is held, the records, the retries, the catch-up, the interrupted run on shutdown;
  - the mapping of provider errors.
- **`int_`, `barras-adapter-postgres`:**
  - a lock held by one pool is refused to another, and freed when its connection drops;
  - the `ingest_runs` repository;
  - pruning.
- **`int_`, `barras-adapter-providers`:** the sample provider against `RecordedSource`:
  - a success;
  - a 5xx retried, then a success;
  - a 429 with `Retry-After`;
  - a timeout giving `Timeout`;
  - an unexpected body giving `UnexpectedResponse`.

  This meets the card's third item.
- **`e2e_`, `barras-ingest`:**
  - two instances in one process run the sample job once per slot (the card's first item);
  - a failing sample source is recorded as `failed` and retried (the card's second item);
  - the binary as wired starts with no job and answers its health with the `postgres` probe;
  - SIGTERM during a run records `interrupted` and exits 0.

## 8. Done when

| Card item | Met by |
| --- | --- |
| A sample job runs once when two instances are up | The `e2e_` test of two instances in one process, against one Postgres container |
| A failing source is recorded and retried | The `e2e_` test of a failing sample source |
| The harness replays a recorded response in a test | The sample provider's `int_` tests against `RecordedSource` |

Plus the definition of done of `CLAUDE.md`.

## 9. Decisions to record

One new ADR, "The ingest foundation", at the next free number when it merges:

- the runner as a driving adapter, and its schedules in Bogotá time;
- locks per run and per feed, and runs that must be idempotent;
- `ingest_runs` and its pruning;
- retries and catch-up;
- the provider template, and the contract harness on `wiremock`.

ADR-0013's Consequences get a pointer to it, and so does ADR-0012's.

## 10. Left to the plan

- Versions and features, starting from a spike: `reqwest` with rustls, `wiremock`, and what `cargo deny`, the bans and `just hakari` say about them.
- The lock's namespace and hash.
- The exact metrics buckets.

## 11. Risks

1. A dropped connection loses its session lock while the job runs on, so a second instance can start it. Idempotent jobs (section 3.6) make that harmless; the lock alone cannot.
2. A job that ignores its cancellation token holds the shutdown past 10 seconds. Its run is then recorded as `interrupted`, and the process exits anyway.
3. Recorded fixtures go stale when a source changes shape. The first real provider brings a way to capture them again.
