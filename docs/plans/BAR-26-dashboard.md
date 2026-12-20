# BAR-26: the Home dashboard, implementation plan

Date: 2026-12-19. Spec: [BAR-22 spec](../specs/BAR-22-home.md), approved.

The spec says what BAR-26 builds (§2, `:40`):

- `GET /api/v1/dashboard`: the person's capital in every offered currency with a rate, its change over 1, 7 and 30 days, by class and in total, each holding with the change of its price, and the 10 latest movements (§3.8, §3.10, `:167`; §3.11, `:178-228`; §3.18, §3.19).
- Capital's port `ExchangeRates`, which `barras-api` bridges to indicators' `GetRatesInForce`, and the attributions of the rates used (§3.6, `:121-122`).
- The load test: `apps/api/examples/load_dashboard.rs`, `just load-dashboard` and `.github/workflows/load-dashboard.yml` (§3.17, `:263-270`).
- The tests of §6 that touch them (`:385`, `:398`, `:407`), the test of the change against known snapshots that [BAR-25](BAR-25-capital-snapshots.md) carried here, and the docs of §8 (`:434-435`).

Where the card and the spec differ, the spec wins (§3.1, `:67`, `:69`):

- The card asks for the total in COP and in the display currency. The payload holds every offered currency that has a rate.
- The card asks for one round trip that adds up in SQL. Two reads run at once, one per module.
- The card's change per investment is the change of its unit price, not one against snapshots.

What §10 leaves to the plan and this plan settles: the SQL of the statements and whether four can be fewer (S2; `:457`), the names of the schemas (S6), the load test's data and its machine (S8, S9; `:462`).

The ADRs that bind it: ADR-0043 (one conversion and one rounding, in Rust, in one place), ADR-0014 (the budgets), ADR-0007 (the read pool, one batch per read model), ADR-0003 (ports and bridges), ADR-0008 (money as decimals and strings), ADR-0028 (the route and its document).

It adds one route and one schema family to `openapi.json`. `apps/api` takes `barras-indicators`, a member of the workspace; no crate enters from crates.io. One migration, of one index (R6). No variable, no permission, no event.

## How the work runs

- **One pull request**, `feat/BAR-26-dashboard`, from `develop` **once BAR-25 is merged**: the dashboard reads `barras.capital_snapshots`, and its tests read BAR-25's seeds.
- **Citations of BAR-24's and BAR-25's code name the file and the symbol**, not the line.
- **One task at a time, test first.** Each task's tests are written and seen to fail before its code (`ub-mode`). Errors are asserted by `code`, never by message (ADR-0017).
- **Every commit compiles and passes the hooks.** A query's `.sqlx/` file is committed with it (`just db-prepare`), the new dependency is followed by `just hakari`, and the route by `just openapi`.
- **The database is measured at full size first.** Before any code, the load test's data (S8) and the spike's statements run against a throwaway Postgres with 10,000 people. A miss there reopens §3.11 while nothing is built on it (§11, `:466`).
- **No new ADR.** ADR-0043 and ADR-0014 hold the decisions. A budget missed is brought to the owner; it is never loosened here (§3.17, `:269`).
- **The card** went to `EN PROCESO` when this plan started, and goes to `EN PRUEBA` when the branch is pushed (ADR-0025).

## Refinements of the spec

**R1. A figure may pass 18 integer digits; a percent no number holds is `null`.** One balance is under 10^18, and a person may have 100 holdings, so a total in pesos reaches 24 digits. The figures take a type of their own, `Figure`: 2 decimals, up to about 7.9 × 10^25, the most a `Decimal` holds with the third decimal the rounding needs. In the document their pattern takes up to 26 integer digits, and a change takes a `-`. Past that, a total is `CAPITAL_UNAVAILABLE`, with its cause in the log. It takes the largest holdings and two currencies whose rates differ more than 790,000 times. The furthest apart in the seeds, the euro and the bolívar, differ about 1,000 times, so no person can reach it. A percent can be reached, with a baseline of 0.01 and a huge total: it is `null`, and its amount stays.

**R2. An activity's `amount` is `null` when `quantity × unit price` passes 10^18.** A trade is accepted by the value it leaves, so one trade can be out of range while the holding is fine. Failing the request would lock the person out of Home.

**R3. A display currency with no rate on the baseline day has no change that period.** The spec says it of a currency the person holds (`:172`). The currency shown needs a rate too: without it, its figures of that day cannot be computed. Only that currency's change is `null`; the others keep theirs. A currency held at 0, as an empty account's, needs no rate on either day: 0 is worth 0 at any, so it blanks no change.

**R4. Holdings that tie are ordered by id.** The spec orders by class, then by value in COP (`:224`). Those whose currency has no rate go last in their class, and ties go by id, so that two requests give one order.

**R5. The load test also fails when an answer is not 200.** The histogram the spec reads has no status (`crates/adapters/http/src/metrics.rs:45`), so 12,000 fast 401s would pass it. S9 says what is counted.

**R6. One more index on the movements.** The spec lists two (§3.20, `:322`). `investment_movements_priced_idx` holds `(investment_id, occurred_at, id) WHERE unit_price IS NOT NULL`, for the past prices. S3 says why.

## Settled points

**S1. The reads, and what they cost.** `GetDashboard` reads the clock once, works out today and the three baseline days, and runs two reads at once: the new port `DashboardStore`, and `ExchangeRates` for the four days. Each takes one connection of the read pool and none waits for the other while holding its own. Measured on a throwaway Postgres with the schema of BAR-25 and 1,000 people (1,000,000 movements, 3,600,000 snapshot rows), at 200 transactions a second for 20 seconds over 10 connections:

| Step | Mean |
| --- | --- |
| `BEGIN` | 0.14 ms |
| Accounts | 0.22 ms |
| Investments with their three past prices | 0.86 ms |
| Snapshots of the three days | 0.21 ms |
| Activity | 0.23 ms |
| `COMMIT` | 0.09 ms |

The whole transaction: p50 3.2 ms, p95 10.1 ms, p99 12.1 ms, none failed. This is the database alone, on loopback, with pgbench's wait for its schedule included: not the route's time, and with a tenth of the people of the load test. The rates' statement was not in it.

Then at the load test's full size (S8), with the rates' statement added and 60 seconds a run, about 11,900 transactions each, none failed:

| Run | p50 | p95 | p99 | Slowest |
| --- | --- | --- | --- | --- |
| Right after the fill | 3.4 ms | 8.3 ms | 43.9 ms | 223 ms |
| The next one | 3.2 ms | 7.1 ms | 8.4 ms | 25 ms |

Both are far under the 80 ms and 200 ms of the route, so §3.11 stands.

**S2. Four statements, one moment.** The spec allows four (`:228`). Three would join snapshots or activity to the holdings and repeat rows, to save about 0.2 ms, so they stay four. They run in one transaction, opened with sqlx's `Pool::begin_with("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY")`, so a movement recorded meanwhile cannot show in the activity and not in the total. The opening runs in a task of its own, `begin_with` of `crates/adapters/postgres/src/transaction.rs`: sqlx 0.9.0 counts a transaction as open once the server has answered its `BEGIN`, so a request dropped before that answer would leave it open on a connection that goes back to the pool, and on the one pool of staging the next write would be refused as read only.

```sql
-- 2. Active investments, each with its last price at the end of each baseline day.
SELECT i.id, i.name, i.class, i.institution, i.currency, i.quantity, i.last_price, i.value,
       i.created_at, i.updated_at,
       CASE WHEN i.class <> 'bank' THEN (
           SELECT m.unit_price FROM barras.investment_movements AS m
           WHERE m.investment_id = i.id AND m.unit_price IS NOT NULL AND m.occurred_at < $2
           ORDER BY m.occurred_at DESC, m.id DESC LIMIT 1) END AS price_1
       -- and the same for $3 and $4
FROM barras.investments AS i
WHERE i.user_id = $1 AND i.archived_at IS NULL;

-- 3. The rows of the three baseline days.
SELECT day, class, currency, amount FROM barras.capital_snapshots
WHERE user_id = $1 AND day = ANY($2);

-- 4. The latest activity, archived investments included.
SELECT m.id, m.investment_id, i.name, i.class, i.currency, m.kind, m.occurred_at, m.quantity,
       m.unit_price, m.amount
FROM barras.investment_movements AS m JOIN barras.investments AS i ON i.id = m.investment_id
WHERE m.user_id = $1 AND m.kind <> 'price_update'
ORDER BY m.occurred_at DESC, m.id DESC LIMIT 10;
```

The first is the list of active accounts, as `CapitalAccountRepository` reads it. The past prices use the index of R6; the others use indexes that exist (§3.20, `:320-323`). The `CASE` skips bank products, whose movements carry no price. The four are checked macros. The `BEGIN` is a fixed string of the code, which sqlx takes without `AssertSqlSafe`: it carries no value, and no macro can check it (ADR-0030).

**S3. Why the index.** The slow case is an investment with thousands of dividends newer than its last price: without the index, the read walks all of them. With 50 investments of 5,000 movements each, the limits (`crates/modules/capital/src/domain/limits.rs:14`, `:18`), and one price at the bottom, the second statement took 37 to 50 ms; with the index, about 0.5 ms. The ordinary person gains little, from 0.86 to 0.79 ms. But all requests share 10 connections, and nothing limits how often a signed-in person reads, so one person built that way could hold them all and slow everyone. In the spike the index took 42 MB beside the 100 MB of the full one. It is a plain `CREATE INDEX`: no deployed database has users yet.

**S4. The end of a day is computed in Rust.** A price counts when it is dated before the next day's midnight in Bogotá. The kernel gets `bogota_midnight(day)`, beside `bogota_date` (`crates/kernel/src/clock.rs:15`), and the statement gets the instants. SQL never names the zone: `AT TIME ZONE '-05'` means UTC+5 in Postgres.

**S5. One function converts, and it is exact.** `Decimal`'s own `*` and `/` round in silence past 28 digits. So `domain/conversion.rs` works on whole numbers: `mul_div(a, b, c)` gives `a × b ÷ c` cut to a whole number, or nothing when it does not fit. The amount goes in as thousandths, the answer is cut to three decimals, and `round_money` rounds it once: cutting first never changes that rounding, since it goes half away from zero. The conversion, the percents and the change of a price all use it. A spike compared it with Python's integers in 200,005 cases, with none wrong. It took 0.3 to 0.5 µs, so the largest person's 550 or so conversions take about 0.3 ms.

**S6. The port and the names.**

- `ExchangeRates::in_force(days)` answers one `ExchangeRate` per day and currency that has one: the day, the currency, its pesos per unit and the `Attribution`s behind it. Both types are capital's own: the module knows neither indicators nor the providers.
- The bridge, `apps/api/src/exchange_rates.rs`, calls `GetRatesInForce` and maps each `RateSource`: `datos_gov_co` to the TRM's attribution, and `open_er_api` to both, since a crossed rate goes through the TRM ([BAR-21 plan](BAR-21-fx-rates.md), `:325`). Its error becomes `CAPITAL_UNAVAILABLE`, kept as the source for the log.
- `sources` lists each attribution once, the TRM first.
- The schemas: `Dashboard`, `UnconvertedSum`, `CapitalFigure`, `CapitalChange`, `PeriodChange`, `ClassFigure`, `HoldingFigure`, `ClassCount`, `Holding`, `PriceChange`, `Activity` and `RateAttribution`. None is taken in `openapi.json`.

**S7. Two futures at once, without a runtime.** A module may not take tokio's runtime nor `futures`. A private function of `get_dashboard.rs`, `both`, polls the two reads with `std::future::poll_fn`, as `crates/bootstrap/src/shutdown.rs:96` does. Both always finish; when both fail, the answer is the store's error.

**S8. The load test's data.** The sizes are the spec's (`:267`): 10,000 people, each with 10 accounts and 20 investments of 50 movements, and 400 days of rates and snapshots. It is written in SQL through the testkit's `PostgresContainer::psql`, with the day as a parameter. Each person has five pairs of class and currency: bank in COP and USD, crypto in USD, stocks in COP and USD. Rows go in by date, not by person, as the jobs and the people write them: one person's rows lie scattered, which is the slow case. Run at that size on the development machine: 20 million snapshot rows (2.3 GB) and 10 million movements (3.1 GB), about 5.5 GB in all, filled in 6 minutes while the machine also compiled.

**S9. The load test's run.**

- The app runs in a process of its own, as the load smoke's node does. It is `Dependencies::offline()` with capital wired to the container and a verifier that knows the run's keys, so it needs no Valkey. It gets the database's URL and the run's `TestKeys` as arguments; both die with it. Its pool has the 10 connections of `.env.example`.
- Requests leave on a fixed clock, 200 a second for 60 seconds, whether or not the earlier ones were answered, so a slow server cannot slow the test down. Each goes as another person, so most reads are cold.
- The load leaves once the filled database is on the disk: a `CHECKPOINT`, then a `sync` inside the container, which runs with `fsync` off. Task 6's runs brought this in. Of four whose load left right behind the fill, two missed the 200 ms, by one stall of about 0.7 s in the load's first seconds, when every statement under way waited for the disk. With the two steps, three runs of three held it, every answer within 80 ms, and the stall fell before the load. A machine that stops for a moment still fails a run: with the data at rest, one of 14 loads missed both limits when the laptop held Docker's processor back, for up to 265 ms at a time.
- It passes when all of these hold: 12,000 answers, each 200; the same 12,000 in `http_requests_total` with status 200 and in the histogram; at least 95% within 80 ms and 99% within 200 ms; and the last request sent within a second of its time.
- After that count, it asks once for the largest person, 50 accounts and 50 investments with the longest names, with `Accept-Encoding: gzip`, and fails over 64 KB. An estimate gives 22 to 40 KB.
- The client is the HTTP adapter's, behind `testing`: an app may not take `hyper`. Today's `fetch` (`crates/adapters/http/src/testing/fetch.rs:21`) sends no header and opens a connection per call. A `HttpClient` beside it takes a `TestRequest` and keeps its connections, and `fetch` becomes a call to it.

**S10. The machine.** The first runs are by hand on the development machine, and their figures go in the pull request. The nightly run is on GitHub's `ubuntu-latest`, which prints its disk and memory first; whether 6 GB of data fit beside a release build is read from its first run. **It will not run until the workflow is on the repository's default branch.** That was `main`, which holds the first commit alone, so the nightly load smoke of BAR-5 had not run either; the owner made `develop` the default on 2026-12-19, as the kickoff asked (`docs/plans/2026-11-15-bar-1-bar-2-foundations-kickoff.md:50`). Until this ticket is merged there, the spec's «holds its budget in the nightly load test» (`:407`) rests on the runs by hand. It starts at 06:17 UTC, two hours after the load smoke and clear of 05:00 UTC, Bogotá's midnight.

**S11. The seeded person's figures are known.** The e2e test seeds a container, reads the last snapshot's day from the table, and only then starts the app, with its fixed clock at noon in Bogotá of the next day, so midnight cannot break it. `App::start` of `e2e_capital` takes the present time today; it gets a variant that takes the time. Computed apart, in Python with exact fractions, from the seeds of BAR-25:

| Shown in | Total | 1 day | 7 days | 30 days |
| --- | --- | --- | --- | --- |
| COP | 12146688.80 | 36161.01 (0.30%) | 274772.48 (2.31%) | 1178909.53 (10.75%) |
| USD | 3513.36 | 10.45 (0.30%) | 66.61 (1.93%) | 282.72 (8.75%) |
| EUR | 3278.82 | 9.76 (0.30%) | 64.81 (2.02%) | 275.92 (9.19%) |
| VES | 3292453.89 | 9801.73 (0.30%) | 136079.51 (4.31%) | 575808.51 (21.20%) |

The change of each investment's price is not asserted there: the seeded movements have fixed dates, so it depends on the day the test runs. An `int_` test with its own movements holds it.

**S12. What earlier plans left to this one.**

- The class of an account (BAR-23 plan, `:225`): `bank`, in `holdings`, in `classes` and in the figures, as the snapshots count it.
- The attributions (BAR-21 plan, `:325`): S6.
- The terms of open.er-api.com, rates for information and never re-distributed as a feed (BAR-21 plan, `:326`, `:339`): the payload holds a person's own figures and `sources`, and no rate.

## Tasks

### Task 1: the arithmetic

**Files:**

- Create in `crates/modules/capital/src/domain/`: `figure.rs` (`Figure`), `exchange_rate.rs` (`ExchangeRate`, `PesosPerUnit`, `Attribution`), `conversion.rs` (`mul_div`, the conversion), `change.rs` (the change of an amount, of a price, and its percent).
- Modify: `crates/kernel/src/clock.rs` (`bogota_midnight`), `domain/mod.rs`.

**Tests:**

- The spec's worked example (§3.8). The same currency is unchanged, with a rate or without one. COP needs none.
- A tie, `x.xx5`, goes away from zero, up and down; just under it does not. `-0.001` is `0.00`.
- The largest amount at the largest rate, the last value that fits and the first that does not (R1).
- A percent: negative; `null` with a baseline of 0; `null` when it does not fit.
- `bogota_midnight` is 05:00 UTC, across a month's and a year's end, and at the calendar's last day.

**Commit:** `feat(BAR-26): convert an amount and measure its change`

### Task 2: the use case and its ports

**Files:**

- Create: `ports/exchange_rates.rs`, `ports/dashboard_store.rs` (`DashboardStore`, what it answers), `application/get_dashboard.rs`.
- Modify: `ports/mod.rs`, `application/mod.rs`, `testing.rs` (`FakeExchangeRates`, `FakeDashboardStore` over the fakes it has), the module's `README.md`.

**Tests:**

- An empty person: every figure `0.00`, every change `null`, empty lists, the three classes present.
- A person of each class; accounts count in `bank`; the classes add up to the total to the cent, in every currency.
- The three periods, each at its own day's rates; no row that day; a class absent that day; a baseline of 0.
- VES with no rate today: in `unconverted`, out of every figure, `null` in `holdings`. VES with a rate today and none on a baseline day: that period alone is `null`. EUR, not held, with none that day: only EUR's change is `null` (R3).
- The change of a price, `null` without a past price, with one of 0, and for a bank product.
- The order of the holdings, with a tie and an unconverted one (R4). The activity's ten, and a trade out of range (R2).
- `sources`: the TRM alone, both, none.
- The store failing, the rates failing, and both: `CAPITAL_UNAVAILABLE`.
- `both`: each side pending first and woken later, in either order, and both ready at once (S7).

**Commit:** `feat(BAR-26): put the dashboard together`

### Task 3: the statements

**Files:**

- Create: the migration of R6, `crates/adapters/postgres/src/capital/dashboard_repository.rs` (`CapitalDashboardRepository`), `crates/adapters/postgres/tests/int_dashboard.rs`, the `.sqlx/` files.
- Modify: `capital/mod.rs`, whose doc says capital takes the primary pool: the dashboard's repository takes `pools.read()`. `docs/schema/barras-schema.md`, for the index.

**Tests** (`int_`):

- Only the person's own rows, with two people. Archived holdings are out, while their movements show in the activity.
- A past price: the latest before the midnight, not one at the midnight itself; two at the same time go by id; a dividend after it does not hide it; none.
- Only the three baseline days are read. The activity's ten, with no price update.
- One moment (S2): the test locks `capital_snapshots`, waits until the read is blocked on its third statement, records a movement and commits, which frees the lock. The activity does not show the movement.
- Postgres stopped answers `Unavailable`.

**Commit:** `feat(BAR-26): read the dashboard in one moment`

### Task 4: the route and the bridge

**Files:**

- Create: `crates/adapters/http/src/capital/dto/dashboard.rs`, `apps/api/src/exchange_rates.rs`.
- Modify: `crates/adapters/http/src/capital/routes.rs` (`CapitalUseCases`, `capital_routes`), `apps/api/src/capital.rs` (`CapitalPorts`, its `wire` and `offline`), `apps/api/Cargo.toml`, `crates/workspace-hack` if `just hakari` changes it, `Cargo.lock`, `openapi.json`.

**Tests:**

- The bridge: each source's attributions; indicators failing becomes `CAPITAL_UNAVAILABLE` with its source.
- `e2e_capital`: an empty person; the seeded person with the figures of S11; every amount and percent a string that fits its pattern; a person sees nothing of another's; no token, 401; the route on the offline app, 503.

**Commit:** `feat(BAR-26): serve the dashboard`

### Task 5: the load test

**Files:**

- Create: `apps/api/examples/load_dashboard.rs`, `.github/workflows/load-dashboard.yml` (as `load-smoke.yml`: read-only, no secret, the same pinned actions, at 06:17 UTC).
- Modify: `crates/adapters/http/src/testing/fetch.rs` (`HttpClient`), `justfile`.

**Tests:** `HttpClient` sends its headers and uses one connection for two requests; a silent server still fails at 30 seconds. The example is seen to fail with a wrong key, with a database made 100 ms slower and with a payload limit of 1 KB, before it is believed when it passes. A budget of 5 ms, the first idea, is one the node holds with a few people in the database.

**Commit:** `test(BAR-26): hold the dashboard to its budget`

### Task 6: the docs and the gate

- The docs, in a commit of their own, `docs(BAR-26): describe the dashboard`: `CLAUDE.md` (the command, the layout, `Dependencies`, capital's ports), the capital `README.md`, `docs/glossary.md` (latest activity), `docs/standards/performance.md` (what measures the budget).
- `just load-dashboard` run at full size on the development machine, three times; its figures go in the pull request. A miss stops the ticket: it goes to the owner with the numbers and a fix, starting with the spec's cache of the day's rates (`:228`).
- `just verify` and `just test-int` green. `just quality` on the changed paths, read against `ub-mode`'s targets.
- One code review and one security audit. Their findings are fixed, or carried with a reason.
- The branch is pushed, and the card goes to `EN PRUEBA`.

## Carried to later cards

| What | Why not now | Where |
| --- | --- | --- |
| The words of the change, and the app's order and cut of the holdings | The server answers figures; the app writes the sentences (§3.13) | BAR-27 |
| A read replica's lag: a person who saves a movement could see the old total | Both database URLs are the same today, so one pool serves both | Whoever adds the replica |
| The age of a rate in the payload | The spec leaves it out (§11, `:468`) | A later stage |
| A cache of the day's rates | Nothing measured asks for it | If the load test misses |
| A limit on how often a person reads | Every signed-in route needs it, not this one alone; the limit planned until then was on writes | BAR-108, which the owner widened to reads on 2026-12-19 |
| The budget on a deployed stage | This test guards the code, not the machine it will run on | L-02 (`docs/backlog/work-plan.md:88`) |

## Merge Danger

- **The budget is an estimate until Task 6.** The database's part is measured, with a tenth of the people. *Held by:* the measure at full size before any code, and the full run before the branch is pushed.
- **One person can still ask for Home without limit.** *Held by:* the index, which leaves no slow person to build; a limit on reads does not exist yet.
- **The nightly run does not exist until `develop`, the default branch, holds the workflow** (S10). *Held by:* nothing but the runs by hand until then.
- **GitHub's machine may be too small or too noisy.** *Held by:* the workflow prints its limits, and a failure is read twice (§3.17, `:269`).
- **The figures of a class's holdings may miss it by some cents.** Each is rounded apart, while a class is rounded once per currency (§3.8). *Held by:* the `README.md` says so, so that the app never adds them up.
- **Between midnight and 00:05 the 1-day change is `null`**, and so is any change against a day the job missed (§3.9). *Held by:* the spec's own call; BAR-27 shows it as missing, not as 0.
- **A wrong rate shows as a wrong total.** *Held by:* the checks of BAR-21 when it stores one; the dashboard adds none.
