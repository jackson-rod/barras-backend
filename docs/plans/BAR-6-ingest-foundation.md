# BAR-6: The ingest foundation, implementation plan

Date: 2026-12-08. Spec: [`docs/specs/BAR-6-ingest-foundation.md`](../specs/BAR-6-ingest-foundation.md), approved by the owner on 2026-12-08. Branch: `feat/BAR-6-ingest-foundation`, from `develop` at `24c3d50`.

The spec says what and why. This plan says in which order, with which tests, and what each task leaves behind. Where the two disagree, the spec wins until a refinement below says otherwise.

## How the work runs

- The tasks run one after another. Each is built in this checkout by one subagent working alone. It commits each part through the hooks as soon as the part is done, and never pushes.
- Test first: each step writes the failing test, sees it fail for the right reason, then writes the code.
- To spend less, there is one whole-branch code review and one security audit, at the end (Task 6), not one per task. A task that a check refuses for a reason the spec did not foresee stops, and the owner hears it before anything is built on it. That covers `cargo deny`, the bans and `just hakari` refusing a new crate.
- Commits read `type(BAR-6): lower-case description`, go through the hooks, and carry no attribution (ADR-0018). Nothing is pushed until the owner says so.

## Refinements of the spec

A decision made during the work that changes what the spec says is numbered here, with where it is recorded.

1. **A slot that has succeeded already is skipped** (spec §4.1, "One instance per run"). The lock only keeps runs from overlapping, so an instance that asks for it once another's run of the slot has ended would run the slot again: once the lock is taken, the runner reads the job's last success and, when it is at or after the slot, releases the lock and skips the slot, counted and not recorded, while a failed read runs the slot anyway, since jobs are idempotent (spec §3.6); feeds are unchanged. ADR-0035 records it (Task 5).
2. **The release of a lock and the stop of the runner are bounded** (spec §4.1, "Shutdown"). The server's `statement_timeout` and keepalives never end a client that waits on a socket the network cut, so a release during a partition waited about 15 minutes, which froze the job's loop and, after SIGTERM, the shutdown. The client now gives every wait for the server on a lock's connection 2 seconds, and drops the connection when they run out, which frees the lock; the runner gives a release 3 seconds and waits at most 2 more after the grace. So that the binary still exits within the 10 seconds of ADR-0029, the runs get 6 of them rather than all 10, `serve` stops waiting for the drain and the runner 9 seconds after the signal, and the pool gets the last second to close. ADR-0035 records it.
3. **A feed whose lock was lost is given up** (spec §4.1, "Feeds"). A feed took its lock once and never looked at it again, so after a restart or a failover of Postgres, which ends the lock's session, another instance took the lock and both ran the feed until a redeploy. The lock port gains a check, a round trip on the lock's connection in the Postgres adapter, within 2 seconds. While a feed runs, the runner checks its lock every 10 seconds and before each reconnection; a lost lock cancels the run, aborted 2 seconds later if it has not ended, records it `interrupted`, drops the lock, and takes it again. ADR-0035 records it.
4. **A lock's connection is not the pool's** (spec §4.5, "The pool"). The spec left to the plan whether a lock takes its connection from the pool or opens its own, and sized the pool as if it took it from the pool: at least the jobs that can run at once, plus one for the run records. A lock's connection is taken from the primary pool and detached from it at once, so no connection goes back to the pool holding a lock and the locks never drain the pool. `INGEST_DATABASE_POOL_SIZE` counts only the run records and the readiness probe, from 1, and Postgres's `max_connections` counts the locks instead. That connection asks for TCP keepalives, so the lock of a holder that died without a word is freed within about 25 seconds. ADR-0035 records it, and `crates/adapters/postgres/src/ingest/locks.rs`.
5. **The providers' contract tests run under `just test`** (spec §7, "`int_`, `barras-adapter-providers`", and §8). The spec made them `int_` tests. They need the adapter's `testing` feature, so they live in its `src/tests/` (ADR-0027), and they need no Docker, so `just test` runs them, not `just test-int`. The spec's cases are among them. ADR-0035 records it, and `crates/adapters/providers/src/tests/`.
6. **A recording names its origin** (spec §4.4, "Fixtures"). The spec put the source's URL and the capture date in a note, which nothing checks. They are the recording's own `origin` field, which may say instead that the exchanges were written by hand, and `RecordedSource` refuses a recording without one, so a fixture never loses where it came from. ADR-0035 records it, and `crates/testkit/src/recorded_source.rs`.
7. **A provider refuses a plain `http` origin** (spec §4.3, "Errors"). The spec gave `ProviderError` five variants. A sixth, `InsecureOrigin` (`PROVIDER_INSECURE_ORIGIN`), refuses before any attempt, and never retries, a URL that is not `https`, nor `http` on a loopback host as a recorded source's is: plain HTTP would carry the request, a key in its query included, in the clear. ADR-0035 records it, and `crates/adapters/providers/src/error.rs`.
8. **A run that fails once the shutdown cancelled it is `interrupted`** (spec §4.1, "The run record" and "Shutdown"). The spec recorded a run that ends in an error as `failed`, and as `interrupted` only one still running at the end of the grace. A job that stops on its cancellation token often returns an error the cancellation caused, not its source, so such a run is recorded `interrupted`, as the shutdown's other runs are, and never counted as a failure of its source. ADR-0035 records it, and `crates/adapters/jobs/src/runner.rs`.

## Task 1: Locks and runs in `barras-adapter-postgres`

- **A migration for `ingest_runs`** (spec §6), with the CHECK on `outcome` and the index on `(job, started_at DESC)`, each commented. Then `just db-prepare`.
- **`JobLocks`:** it takes a job's lock without waiting (`pg_try_advisory_lock`, two-key form, a fixed namespace and a stable hash of the name) on a connection held for the run. Releasing the lock, or dropping that connection, frees it.
- **`IngestRuns`:** it records a run's start and its end (`succeeded`, `failed` with a code, `interrupted`), reads a job's last success, and prunes runs older than a given age. The mapper goes both ways.
- **`int_` tests against a container each:**
  - a lock taken by one pool is refused to another, and freed by an unlock and by a dropped connection;
  - the repository round trip;
  - the last success;
  - pruning.
- Commits: `feat(BAR-6): record ingest runs`, `feat(BAR-6): take a job's advisory lock`.

## Task 2: The runner, `barras-adapter-jobs` (new)

- **The crate:** `crates/adapters/jobs`, in `members` and `default-members`, with tokio and tokio-util. Its ports are `JobLock` and `RunLog`, and the kernel's `Clock`.
- **`Job`, `Schedule` and `JobError`** (spec §4.1): `Every`, `Daily` and `Monthly` in Bogotá time (UTC−5); a stable code on every error.
- **The runner** (spec §4.1):
  - a skip when another instance holds the lock, counted and not recorded;
  - a record at the start and at the end of each run;
  - retries in the slot, with full jitter, as the job's `RetryPolicy` says: `RetryPolicy::STANDARD`, from one minute, doubling, up to an hour, at most five attempts, unless the job sets its own; a job on `Every` never waits longer than its interval, and a retry that would reach the next slot is left to it;
  - catch-up for a calendar job when the runner starts;
  - feeds that hold their lock while they run, and reconnect with backoff;
  - on shutdown, cancellation, then `interrupted` for a run still going after the drain;
  - the metrics of spec §4.1.
- **Tests:** unit tests under tokio's paused clock, with fake ports, for every rule above, the schedules' month ends included.
- Commits, one per part: the schedules, the runner, retries and catch-up, feeds, shutdown, metrics.

## Task 3: The provider template and the contract harness

- **Workspace:** `reqwest` without default features, with rustls, and `wiremock` in the testkit. Then the bans of spec §3.3 (`wiremock` with `barras-testkit` as its wrapper, `wiremock` as a wrapper of `hyper` and `hyper-util`), and `just hakari`.
  - If `cargo deny` reports a licence, a ban or an advisory the spec did not foresee, stop and report it.
- **`barras-adapter-providers`:** the template of spec §4.3 (the client with its timeouts and retries, `ProviderError` with its codes, `Attribution`, the user agent, the metrics), and the sample provider behind `testing`.
- **`barras-testkit`:** `RecordedSource` and the fixture loading of spec §4.4.
- **Tests:**
  - unit tests for the error mapping and the retry policy;
  - `int_` contract tests of the sample provider against `RecordedSource`: a success, a 5xx retried then a success, a 429 with `Retry-After`, a timeout, an unexpected body.
- Commits: `build(BAR-6): add the http client and the contract harness's server`, `feat(BAR-6): build providers from one template`, `test(BAR-6): replay recorded responses in contract tests`.

## Task 4: `barras-ingest`

- **Settings:** `INGEST_DATABASE_URL` (a `Secret`, parsed by `DatabaseUrl`) and `INGEST_DATABASE_POOL_SIZE`, in `IngestConfig::VARIABLES` and in `.env.example`.
- **Wiring:**
  - the pool, built lazily;
  - the critical `postgres` probe;
  - the bridges from `JobLock` and `RunLog` to Task 1's types;
  - the runner with no jobs, and the daily pruning job (spec §4.2);
  - the runner's close beside the internal server's drain.

  The app's dependencies let a test hand in jobs, the sample job among them.
- **`e2e_` tests:**
  - two instances in one process, against one Postgres container, run the sample job once per slot;
  - a failing sample source is recorded as `failed` and retried;
  - the binary as wired starts with no jobs and answers its health with the `postgres` probe;
  - SIGTERM during a run records `interrupted` and exits 0.
- Commits: `feat(BAR-6): read the ingest database settings`, `feat(BAR-6): wire the job runner in barras-ingest`, `test(BAR-6): run a sample job once across two instances`.

## Task 5: Docs

- **One ADR, "The ingest foundation",** ADR-0035, the next free number on `develop` once BAR-93 took 0034: `check-structure` refuses a gap in the numbers. Its row goes in the index, with pointers from ADR-0012 and ADR-0013.
- **`CLAUDE.md`:**
  - the jobs adapter, in the layout and the dependency table;
  - the runner's rules;
  - `ingest_runs`;
  - the provider template;
  - the contract harness;
  - the new variables;
  - the new bans.
- **`docs/schema/barras-schema.md`:** the columns of `ingest_runs`.
- **`README.md`:** the new variables.
- Commit: `docs(BAR-6): record the ingest foundation`.

## Task 6: Verification, review and the push decision (gate)

- `just verify` and `just test-int`.
- A whole-branch `agent-skills:code-reviewer` and `agent-skills:security-auditor`; their findings are fixed.
- The card to EN PRUEBA; stop for the owner's decision to push.
