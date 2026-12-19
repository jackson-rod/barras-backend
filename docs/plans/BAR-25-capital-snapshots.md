# BAR-25: daily capital snapshots, implementation plan

Date: 2026-12-19. Spec: [BAR-22 spec](../specs/BAR-22-home.md), approved.

The spec says what BAR-25 builds:

- `barras.capital_snapshots`: the capital of one person at the end of one Bogotá day, one row per class and currency they held, in that currency, account balances counting in `bank`. A person who holds no active account and no investment has no row that day. The rows are kept (§3.9, `:158-165`; §3.20, `:323-324`).
- The job `capital_snapshots` of `barras-ingest`, daily just after midnight in Bogotá, which writes the rows of the day before through capital's use case `RecordSnapshots` and its port `SnapshotStore`, in batches of people, each one statement (§3.9, `:160-161`; §4, `:351`).
- The demo user's snapshots of the last 35 days, and the rates of those days, which BAR-21 left to capital's tickets (§3.20, `:326`; [BAR-21 plan](BAR-21-fx-rates.md), `:327`).
- The tests of §6 that touch them (`:384`, `:386`, `:393`, `:395-396`, `:399`) and the docs of §8 (`:434-435`).

Where the card and the spec differ, the spec wins (§3.1, `:66`):

- The card asks for one row per person and day, in COP. The table has a row per class and currency, in the holdings' own currency.
- The card asks for a snapshot on the first read of a day the job has not run. No read writes (`:162`).
- The card is done when a test checks the change over 24 hours, 7 days and 30 days. The change is computed by `GetDashboard`, which is BAR-26's (§2, `:40`; §6, `:385`), so that test is too. BAR-25 gives it what it compares with: the seeds hold a baseline for each period, and a test says so (S7).

What §10 leaves to the plan and this plan settles: the job's exact time (S4) and the size of a batch, measured (S2) (`:459-460`).

The ADRs that bind it: ADR-0043 (a past day is a snapshot, never rebuilt, and no read writes one), ADR-0013 and ADR-0035 (the jobs and their runner), ADR-0003 (ports), ADR-0007 (hand-written SQL, a CHECK with its comment), ADR-0008 (money as decimals, `numeric(20,2)`), ADR-0030 (migrations, seeds) and ADR-0042 (fixed codes guarded by a CHECK).

It adds two migrations and two seed files. `apps/ingest` takes `barras-capital`; no crate enters from crates.io. No variable, no route, no change of `openapi.json`.

## How the work runs

- **One pull request**, `feat/BAR-25-capital-snapshots`, from `develop` at `206ec8b`, which holds BAR-24: the statement reads `barras.investments`. It is green alone under `just verify` and `just test-int`.
- **Citations of BAR-24's code name the file and the symbol**, not the line. Its plan is [`BAR-24-capital-investments.md`](BAR-24-capital-investments.md).
- **One task at a time, test first.** Each task's tests are written and seen to fail before its code (`ub-mode`). Errors are asserted by `code`, never by message (ADR-0017).
- **Every commit compiles and passes the hooks.** A query's `.sqlx/` file is committed with it (`just db-prepare`), and the new dependency is followed by `just hakari`.
- **The migration enters with the repository that writes it and the tests that hold it.**
- **Docs move with the code.** The schema's `capital_snapshots` (`docs/schema/barras-schema.md:114-116`) and the glossary's `baseline day` and `capital snapshot` (`docs/glossary.md:76`, `:79`) came with the spec.
- **No new ADR.** ADR-0043 holds the decision and names the job (`:22`, `:25`).
- **The card** went to `EN PROCESO` when this plan started, and goes to `EN PRUEBA` when the branch is pushed (ADR-0025).

## Refinements of the spec

**R1. A person whose sum does not fit is left out of the day, whole, and the others are written.** The spec sums a class's values into an amount that holds 18 integer digits (`:158`, `:323`). Each balance is under 10^18 (`Money::checked_amount`, `crates/kernel/src/money.rs`), but two of them can add up to more, and any signed-in person can save two such balances. Measured: the plain `INSERT … SELECT` then fails whole. A batch that fails ends the run, so one such person would stop the snapshots of their batch and of everyone after it, every night. The statement leaves such a person out instead. Whole, not the one row: a class with no row reads as a baseline of 0 when the person has another row that day (§3.10, `:174`), which would show a false change, while a person with no row reads as `null` (`:172`). The run succeeds, and logs how many were left out, with no id and no amount: one person's figures must not raise the alert of everyone's job.

**R2. A person's day is written once.** The spec makes a second run write nothing by `ON CONFLICT DO NOTHING` on the key, which holds the class and the currency (`:160`). A person who opens a dollar account between two runs of one day would then gain a row taken later than their others. So the statement skips each person who already has a row that day, and a person's rows all come from one moment. `ON CONFLICT DO NOTHING` stays, for two runs at once, which the job's lock already prevents. Measured: the check costs about 5 ms a batch.

**R3. `barras.accounts` refuses `NaN`.** `numeric(20,2)` takes it, and `balance >= 0` is true of it, since Postgres sorts it above every number. No code of ours writes one, but this job is the first to add balances up, where one `NaN` would make the whole sum `NaN`. BAR-24 left this to a new migration; it is one CHECK, `balance < 1e18`, as `barras.investments.value` has.

## Settled points

**S1. The statement** (§3.9, `:160`). One `query!` per batch, on the primary pool. It was tried, with literals for its two parameters, on a throwaway Postgres of the image of `compose.yaml` with every migration applied. Task 2 times the final text again, and checks that `query!` takes `$2::date`, which stands bare in a select list:

```sql
WITH people AS MATERIALIZED (
    SELECT id FROM barras.users
    WHERE id > $1
    ORDER BY id LIMIT 1000
), due AS (
    SELECT id FROM people
    WHERE NOT EXISTS (
        SELECT FROM barras.capital_snapshots AS written
        WHERE written.user_id = people.id AND written.day = $2::date
    )
), held AS (
    SELECT account.user_id, 'bank' AS class, account.currency, account.balance AS amount
    FROM due JOIN barras.accounts AS account ON account.user_id = due.id
    WHERE account.archived_at IS NULL
    UNION ALL
    SELECT investment.user_id, investment.class, investment.currency, investment.value
    FROM due JOIN barras.investments AS investment ON investment.user_id = due.id
    WHERE investment.archived_at IS NULL
), sums AS (
    SELECT user_id, class, currency, sum(amount) AS amount
    FROM held GROUP BY user_id, class, currency
), judged AS (
    SELECT *, bool_and(amount < 1e18) OVER (PARTITION BY user_id) AS fits FROM sums
), written AS (
    INSERT INTO barras.capital_snapshots (user_id, day, class, currency, amount)
    SELECT user_id, $2::date, class, currency, amount FROM judged WHERE fits
    ON CONFLICT DO NOTHING
    RETURNING user_id
)
SELECT (SELECT id FROM people ORDER BY id DESC LIMIT 1) AS last,
       (SELECT count(*) FROM written) AS rows,
       (SELECT count(DISTINCT user_id) FROM judged WHERE NOT fits) AS left_out
```

For the first batch the repository passes the nil UUID, below every id, rather than a `NULL` the statement would test: `$1 IS NULL OR id > $1` can keep a prepared statement from seeking in the index. An archived account or investment is left out. An active one worth 0 writes a row of 0, which is not the same as no row: it is a baseline of 0, not a missing one.

**S2. A batch is 1,000 people** (§10, `:460`). Measured on a laptop, with about 14.7 million snapshots already in the table, two accounts and three investments a person, four rows each:

| People in all | People a batch | Batches | Median | Slowest |
| --- | --- | --- | --- | --- |
| 10,000 | 1,000 | 10 and the empty one | 55 ms | 61 ms |
| 100,000 | 1,000 | 100 and the empty one | 77 ms | 101 ms |
| 100,000 | 5,000 | 20 and the empty one | 259 ms | 458 ms |
| 100,000, a second run that writes nothing | 1,000 | 100 and the empty one | 6 ms | 13 ms |

The first row was measured before R2's check was added. So was the worst a batch can hold, 1,000 people each at the limit of 50 accounts and 50 investments, twelve rows each: 106 to 165 ms. 1,000 is about fifty times under the 5 seconds of a statement (`crates/adapters/postgres/src/pools.rs:13`), and under the 250 ms past which the pools log a slow statement (`crates/adapters/postgres/src/database_url.rs:15`), which 5,000 is not. At 100,000 people Postgres reads both tables whole in every batch, so a batch's time grows with everyone's holdings, not with the batch: the figures hold for the spec's 10,000 people and ten times that, no further. The size is a constant of the repository.

**S3. The port records one batch, and the use case walks them** (§3.9, `:161`). `SnapshotStore::record(day, after: Option<UserId>) -> Result<SnapshotBatch, CapitalError>`, where `SnapshotBatch` holds `last: Option<UserId>`, `rows` and `left_out`. `RecordSnapshots::execute` calls it from `None`, each time after the last person of the batch before, until a batch has no one, and answers the day with the rows and the people left out, added up. The last call finds no one and costs 2 ms, so the use case never needs to know the size of a batch. A batch that fails ends the run with `CAPITAL_UNAVAILABLE`; the batches before it stay, and the retry skips the people they wrote (R2).

**S4. The day, and the job's time** (§3.9, `:160`; §10, `:459`). The job stays at 00:05, `Schedule::Daily(time!(00:05))`: the batches take under a second at 10,000 people, and `fx_trm` and `fx_pairs` run hours later. The runner does not tell a job its slot (`Job::run`, `crates/adapters/jobs/src/job.rs`), so the job reads its clock once, takes its Bogotá day with `bogota_date`, and hands it to the use case, which records the day before. What follows from that:

- A retry, or a catch-up at start, on the same day writes the same day. It writes the figures of when it runs: a catch-up at 15:00 stores the capital of 15:00 as yesterday's close, which the spec accepts (`as stored at that moment`).
- A binary that starts between 00:00 and 00:05 catches up with the slot of the day before, but its clock is already on the new day, so it writes the day that just ended, some minutes early. The 00:05 slot then adds only people without a row. The day whose slot it was stays missed: its figures are gone.
- A run that crosses midnight writes one day, since the clock is read once.

**S5. A run that is cut short leaves whole batches.** Each batch is one statement, so a person's day is written whole or not at all. As the jobs beside it, the job does not watch its cancellation (`apps/ingest/src/pruning.rs`, `apps/ingest/src/rates.rs:77-79`): the runner gives it the shutdown's grace, aborts it, and records it `interrupted`, and the catch-up at the next start writes the people it did not reach. The standard retries and deadline apply.

**S6. The job is handed in beside the rates'** (§4, `:351`). `apps/ingest/src/snapshots.rs` holds `CapitalSnapshots`, built by `run` and added to `Dependencies::jobs`, not by `build_app`: so the in-process tests that hand in their own jobs do not change. It logs the day and the rows at `info`, and at `warn` the people left out, when there are any, as a count alone (R1). Its name joins the runner's metrics by itself; `ingest_job_last_success_timestamp_seconds` is the alert the spec names (§11, `:467`).

**S7. The seeds** (§3.20, `:326`). Two files, `<timestamp>_demo_rates.sql` and `<timestamp>_demo_snapshots.sql`, each covering the 35 days before the Bogotá day they run on, `(now() AT TIME ZONE 'America/Bogota')::date`. They were tried: a second run writes nothing, and the expression agrees with `bogota_date` on both sides of midnight, while the offset written as text, `'-05'`, gives the wrong day.

- These are the first seeds whose rows depend on the day. Fixed dates would leave every baseline empty a month later. So two resets on two days differ, and a second `just db-seed` on a later day adds the days since.
- The rates are of USD, EUR and VES, each moving a little every day, so that no change in development is 0. They take the codes the CHECK allows, `datos_gov_co` and `open_er_api`, though their figures are invented. `ON CONFLICT DO NOTHING` never replaces a rate the jobs stored. `fx_trm` replaces the seeded dollars of the days it reads again; the seeded euros and bolívares stay, since `fx_pairs` writes the day of its run alone.
- The snapshots are the classes and currencies the demo user holds, each drifting from today's figure. They are invented too, not the replay of the demo's movements on each day, which no code computes. They skip a day that has a row already, so they never mix with the job's.
- `int_seed` checks 35 days in a row ending the day before the Bogotá day read around the run; the same classes and currencies as the demo user's active holdings; a row for each baseline day, 1, 7 and 30 days back, with a rate in force for each currency; and that a second run leaves the first one's rows as they were. Neither table joins `demo_rows`, whose comparison of two runs would fail when midnight falls between them.

## Tasks

### Task 1: the use case and its port

**Files:**

- Create in `crates/modules/capital/src/`: `ports/snapshot_store.rs` (`SnapshotStore`, `SnapshotBatch`) and `application/record_snapshots.rs` (`RecordSnapshots`, its input, the run's day, and its output).
- Modify: `ports/mod.rs`, `application/mod.rs`, `testing.rs` (`FakeSnapshotStore`, over the fakes' accounts and investments, with a batch size of its own and the rules of R1 and R2), `crates/modules/capital/README.md` (the use case, the port, the table).

**Tests:**

- The day recorded is the one before the run's, across a month's and a year's end.
- A person with no holdings has no row; one whose only holding is worth 0 has a row of 0; an archived holding is left out; accounts count in `bank`, added to the investments of that class in the same currency.
- More people than a batch holds are all written, each once, and the totals add up over the batches. No people at all: one call, nothing written.
- A second run of the same day writes nothing, and a class opened between the two adds no row (R2).
- A person whose sum does not fit is counted as left out, has no row in any class, and the others are written (R1).
- The store failing on the first batch, and on a later one, answers `CAPITAL_UNAVAILABLE`.

What a batch writes is the statement's, so the rules on holdings, R1 and R2 here only hold the fake to them: Task 2's `int_` tests are what prove them.

**Commit:** `feat(BAR-25): record the capital of a day`

### Task 2: the tables and the statement

**Files:**

- Create: `migrations/<timestamp>_create_capital_snapshots.sql`: `user_id` with its cascade, `day`, `class` with the CHECK of its codes, `currency` with its reference, `amount numeric(20,2)` with `CHECK (amount >= 0 AND amount < 1e18)`, and the key `(user_id, day, class, currency)`; `CHECK (isfinite(day))`, since a Rust `Date` holds no `infinity`. Each CHECK with a comment that says why.
- Create: `migrations/<timestamp>_bound_account_balances.sql` (R3).
- Create: `crates/adapters/postgres/src/capital/snapshot_repository.rs` (`CapitalSnapshotRepository`, S1), and `crates/adapters/postgres/tests/int_snapshots.rs`.
- Modify: `crates/adapters/postgres/src/capital/mod.rs`, `crates/adapters/postgres/src/lib.rs`, `.sqlx/`, and the lists of tables that a migration changes: `MIGRATED` and `SEEDED` of `crates/adapters/postgres/tests/int_reset.rs`, and the list in `reset_rebuilds_the_database_with_only_the_migrations_and_the_seeds` of `apps/api/tests/e2e_database_commands.rs`.
- Modify: `docs/schema/barras-schema.md`: `capital_snapshots` (a person left out, R1; a person's day written once, R2) and `accounts` (the bound of its balance, R3).

**Tests** (`int_`, each on a database of its own):

- One run writes the sums of each class and currency; a second writes nothing and changes nothing; a class opened between them adds no row.
- 1,001 people: two batches and an empty one, everyone written once, `last` the last person of each batch.
- An archived account and an archived investment are left out; a person with neither has no row.
- Two accounts of 999,999,999,999,999,999.99 leave their person out of every class, and the rest of the batch is written.
- Deleting a user deletes their snapshots. Each CHECK and each reference refuses what it names, `NaN` in `barras.accounts.balance` among them.
- The class the statement gives to accounts is `AssetClass::Bank`'s code, and every code of `AssetClass` is accepted.
- The pool closed: `CAPITAL_UNAVAILABLE`.

The statement as sqlx prepares it is timed once more, on data made again as in S2, the worst batch included, and the pull request gives the figures.

**Commit:** `feat(BAR-25): keep the capital snapshots in Postgres`

### Task 3: the job

**Files:**

- Create: `apps/ingest/src/snapshots.rs` (`CapitalSnapshots`, S4 to S6).
- Modify: `apps/ingest/src/lib.rs` (`run` hands it in; the docs of the crate and of `Dependencies::jobs`), `apps/ingest/Cargo.toml` (`barras-capital`), `Cargo.lock` and what `just hakari` changes, `apps/ingest/tests/e2e_process.rs`, `CLAUDE.md` (the job, beside the rates').
- Create: `apps/ingest/tests/e2e_snapshots.rs`, as `e2e_rates.rs` is for the rates.

**Tests:**

- Unit: the name `capital_snapshots`, the schedule at 00:05, and a closed pool failing the run with `CAPITAL_UNAVAILABLE`.
- In process, the job's `run` called once with a `FixedClock`: at 00:05, at 15:00 and at 00:02 of a day it writes the day before; at 04:59:59 and 05:00:00 UTC it writes two different days. The log has the counts; with a person left out it has one warning, with no id and no amount.
- As a process: `barras-ingest` started on a database with the holdings of a person the test makes, never the demo user, whose days the seeds of Task 4 already hold, writes their rows of the day before and records its run `succeeded`. The test allows for midnight in Bogotá passing while it runs.
- `a_run_that_succeeds_logs_its_job_slot_attempt_and_seconds_as_json` expects one success in the whole log (`apps/ingest/tests/e2e_process.rs`). Two jobs succeed at start now, so it looks for the pruning's by name. The other tests of that file already name their jobs.

**Commit:** `feat(BAR-25): write the capital snapshots every night`

### Task 4: the seeds

**Files:**

- Create: `seeds/<timestamp>_demo_rates.sql`, `seeds/<timestamp>_demo_snapshots.sql` (S7).
- Modify: `crates/adapters/postgres/tests/int_seed.rs`, and `Reference data and seeds` of `docs/schema/barras-schema.md`, which says what they hold. The two tests of `int_identity.rs` that apply the repository's seeds count consents and read an account, so they do not change.

**Tests:** those S7 names. Then, by hand, `just db-seed` on the local database, which keeps what it holds, and `just dev-ingest`, whose job finds the demo user's day written and adds nothing.

**Commit:** `feat(BAR-25): seed the demo user's snapshots and their rates`

### Task 5: the gate

- `just verify` and `just test-int` green. `just quality` on the changed paths, read against `ub-mode`'s targets.
- One code review and one security audit, on a copy of the branch. Their findings are fixed, or carried with a reason.
- The branch is pushed, and the card goes to `EN PRUEBA`.

## Carried to later cards

| What | Why not now | Where |
| --- | --- | --- |
| The change over 1, 7 and 30 days, and its test against known snapshots | `GetDashboard` computes it (§3.10; §6, `:385`) | BAR-26 |
| The alert on `ingest_job_last_success_timestamp_seconds` | No deployed environment has alerts yet (ADR-0037) | The card for metrics and alerts |
| `barras_ingest` writing only the tables its jobs need | The roles' default grants cover every table today (`infra/staging/sql/roles.sql:52-54`) | BAR-106 |
| A batch that survives a person deleted while it runs: tried again at once, and the batches after it still written | No code deletes a user who has signed in yet: the one `DELETE` (`crates/adapters/postgres/src/identity/account_repository.rs:195`) removes a user made in the same transaction, which no run can see | BAR-28, which deletes accounts |
| A limit on how long a migration waits for its lock (`lock_timeout`) | No migration sets one, and it is a rule for all of them, not for these two; no deployed database has users yet | Before the first deploy to a database in use |
| A limit on the archived accounts and investments of one person | The limits of 50 count the active ones alone (`crates/modules/capital/src/domain/limits.rs:9-14`). Three million archived rows in each table leave the median batch at about 100 ms, with 100,000 people, since the partial indexes skip them | BAR-108, which limits one person's writes |
| More than 100,000 people | A batch reads both tables whole; the figures of S2 say when to look again | When the job's run time asks for it |

## Merge Danger

- **A missed day cannot be rebuilt.** The changes that compare with it are `null` 1, 7 and 30 days later. *Held by:* five tries a slot, the catch-up at start, and the success metric; the alert on it is still to come.
- **A late run stores a late figure.** A catch-up at 15:00 stores that moment's capital as yesterday's close, so that day's change misses the morning's moves. *Held by:* the spec's own call (§3.9); the run's time is in `barras.ingest_runs`.
- **A back-dated movement shows as recent change** (§11, `:471`), since no snapshot is rewritten. *Held by:* the spec's own call.
- **A person left out sees no change, and is not told why** (R1). It takes holdings of 10^18 or more in one class and currency. *Held by:* the warning's count.
- **A person who deletes their account while their batch runs can fail that batch** on its reference to `barras.users`, and the run ends there: the batches after it wait for the retry. Postgres's own log then holds that person's id, in the error's detail. Seen in the spike. *Held by:* the retry, which wrote the rest; and no code deletes a user who has signed in yet. BAR-28, which will, closes it first.
- **The seeds depend on the day they run.** *Held by:* `int_seed`, which reads the day on both sides of the run. A local database seeded yesterday has no row for yesterday, so no 1-day change, unless the ingestor ran: `just db-seed` adds the missing days.
- **`barras.accounts` gains a CHECK**, which reads the whole table under a lock as it is added, and waits for that lock without a limit. *Held by:* the table is new and small, the repository has never written a `NaN`, and no deployed database has users yet.
