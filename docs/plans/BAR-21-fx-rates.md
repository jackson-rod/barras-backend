# BAR-21: the rates, implementation plan

Date: 2026-12-17. Spec: [BAR-22 spec](../specs/BAR-22-home.md), approved.

The spec says what BAR-21 builds:

- the module `indicators`, from `just new-module indicators`, with its currency part alone: the rate, the rate in force, the port `RateStore`, the use cases that store a day's rates and `GetRatesInForce`, and `IndicatorsError` (§3.6, `:111-122`; §4, `:344`);
- the table `barras.fx_rates`, keyed by currency and day (§3.20, `:319`);
- a provider for the TRM and one for the other pairs, from the template, each with its `Attribution` and recorded contract tests (§4, `:347`);
- the jobs `fx_trm` and `fx_pairs` of `barras-ingest` (§3.6, `:119`; §4, `:351`), and their sources' variables (§5, `:359-366`), in `.env.example` and `infra/staging/main.tf` (§4, `:355`);
- the tests of §6 and the docs of §8 that fall to it (`:434-435`).

ADR-0043 (`docs/adr/0043-valuation-conversion-and-rounding-of-money.md`, Proposed) holds the decisions: the rates go through the peso (`:17`), belong to indicators (`:18`), ADR-0013's jobs grow by two (`:25`), and a TRM that fails to arrive keeps the earlier one in force for every currency (`:32`). This plan says how: the files, the types, the order, the tests. "Refinements of the spec" says where the code or the spike made a statement of the spec incomplete, or where the plan reads it one way of two.

BAR-21 adds one migration, `barras.fx_rates`, and two variables, `INGEST_TRM_URL` and `INGEST_FX_PAIRS_URL`. It adds no crate from crates.io: the providers adapter takes `barras-kernel`, `barras-indicators`, `rust_decimal` and `time`, which the workspace declares already.

## The spike

The throwaway spike of §3.6 (`:118`) fetched each source on 2026-12-17 and 2026-12-18, and read the archived answers of open.er-api.com and of the BCV's home page on six earlier dates. Its samples become the recordings of the contract tests (Task 4).

**The TRM.** `GET https://www.datos.gov.co/resource/32sa-8pi3.json?$order=vigenciadesde DESC&$limit=30` answers 200 with 30 rows, each `{"valor":"3459.43","unidad":"COP","vigenciadesde":"2026-12-18T00:00:00.000","vigenciahasta":"2026-12-18T00:00:00.000"}`. The value is a string with two decimals. A row covers one day, or every day from `vigenciadesde` to `vigenciahasta` when the next business day is later: in the sample, spans of 2, 3 and 4 days (`2026-11-14` to `2026-11-17`, a Monday holiday). The rate of day D is published on D−1 at about 18:05 in Bogotá. The query string as the `url` crate writes it, `%24order=vigenciadesde+DESC&%24limit=30`, is answered the same; an unknown column answers 400. The source is the Superintendencia Financiera de Colombia, under CC BY-SA 4.0, on the dataset's page <https://www.datos.gov.co/d/32sa-8pi3>.

**The other pairs.** `GET https://open.er-api.com/v6/latest/USD` answers `result` `success`, `base_code` `USD`, `time_last_update_unix` and `rates`, 166 currencies as JSON numbers, such as `"EUR": 0.93337` and `"VES": 940.7704`. It updates once a day, at about 00:02 UTC. Its terms ask:

- for the attribution "Rates By Exchange Rate API", linking to <https://www.exchangerate-api.com>, on the pages that use the rates;
- for one request a day ("If you only request once every 24 hours you won't need to read any more of this section"); an address over the limit gets 429 for 20 minutes;
- that the rates serve "informational or illustrative purposes" alone, and are not re-distributed.

**The bolívar.** open.er-api.com says that for VES it defaults "to the rates published by the appropriate central banks". Its VES rate equals the BCV's official rate, to every decimal, on all six dates compared:

| Day | VES per USD, both sources |
| --- | --- |
| 2026-10-05 | 871.3689 |
| 2026-10-13 | 876.7976 |
| 2026-10-14 | 877.9023 |
| 2026-10-15 | 879.1225 |
| 2026-10-16 | 880.1159 |
| 2026-12-18 | 940.7704 |

So VES comes from `open_er_api`, a relay of the BCV's rate, not from the BCV itself: no third variable, `INGEST_VES_URL`, and no scraping of the BCV's page (§5, `:366`). The relay can drop a currency: it suspended the Iranian rial in 2026-03. A VES that stops arriving leaves its last rate in force, and a person whose display currency has no rate sees their bolívares unconverted (§9 Q8, `:448`).

**The decimals.** A JSON number read as its text, through serde_json's `RawValue`, then `Decimal::from_str_exact`, or `Decimal::from_scientific` for one with an exponent, never passes through a float (ADR-0008): `0.93337`, `1e-5`, `1.5E3` and `-0.0` read exactly, and a number of more digits than `Decimal` holds is refused. With the TRM of 2026-12-18, `3459.43 ÷ 0.93337 = 3706.386535` pesos per euro and `3459.43 ÷ 940.7704 = 3.677231` pesos per bolívar.

## How the work runs

- **One pull request**, `feat/BAR-21-fx-rates`, from `develop` at `7cbb05f`. It is green alone under `just verify` and `just test-int`.
- **One task at a time, test first.** Each task's tests are written and seen to fail before its code (`ub-mode`). Errors are asserted by `code`, never by message (ADR-0017).
- **Every commit compiles and passes the hooks:** `cargo check --workspace --all-targets` passes after it, and so does `just lint`, which fails on a workspace dependency that no member takes. So `barras-indicators` enters `[workspace.dependencies]` in the task whose crate first takes it, followed by `just hakari`; a port gains a method only in a task that gives every implementor that method; a query's `.sqlx/` file is committed with it (`just db-prepare`); and every file under `src/domain/` and `src/application/` holds its `#[cfg(test)]` from its first commit (`check-structure`).
- **The migration enters with the repository that reads it and the test that holds it.**
- **Docs move with the code.** Each task names the lines it makes false or adds: `CLAUDE.md`, the new `indicators` `README.md`, `docs/schema/barras-schema.md` and `docs/glossary.md`. The glossary's `TRM`, `rate in force` and `unconverted` (`docs/glossary.md:60-65`) and the schema's `fx_rates` (`docs/schema/barras-schema.md:200-202`) came with the spec.
- **No new ADR.** ADR-0043 holds the decisions, and ADR-0020 names open.er-api.com for every pair but the TRM (`docs/adr/0020-market-data-sources.md:17`).
- **The card** went to `EN PROCESO` when the spike started, and goes to `EN PRUEBA` when the branch is pushed (ADR-0025).

## Refinements of the spec

**R1. The Bogotá day moves to the kernel in BAR-21, not BAR-23.** §4 gives `BOGOTA` and `bogota_date` to BAR-23 (`:342`, `:348`). Indicators' use cases need the Bogotá day of an instant, and a module cannot take the jobs adapter, where `BOGOTA` lives (`crates/adapters/jobs/src/schedule.rs:10`). So both enter `crates/kernel/src/clock.rs` here, and the jobs adapter re-exports the kernel's (`crates/adapters/jobs/src/lib.rs:49`), so that `barras_adapter_jobs::BOGOTA` still names it. BAR-23 still moves the catalogs.

**R2. The bolívar comes from open.er-api.com.** The spike found that its VES rate is the BCV's official rate, relayed (above). So the spec's third source (§3.6, `:118`; §3.20, `:319`) is none: VES is a pair of `fx_pairs`, its `source` is `open_er_api`, and there is no `INGEST_VES_URL` (§5, `:366`). Home converts VES while the relay carries it; a VES that stops arriving keeps its last rate in force, and a person with no VES rate sees their bolívares unconverted (§9 Q8). ADR-0020 names open.er-api.com for the pairs other than the TRM (`:17`), and no ADR names the BCV, so R2 changes no decision: it drops a source the spec had expected.

**R3. `fx_pairs` runs at 06:30, not 06:10.** The spec lets the plan move the times (`:119`). `fx_pairs` crosses through the TRM of its day, and `fx_trm`, at 06:00, retries as `RetryPolicy::STANDARD` says (`crates/adapters/jobs/src/job.rs:62-69`): its waits add up to 15 minutes at most before its fifth try. At 06:30, `fx_pairs` comes after the last of them.

**R4. A currency left out is not a failed run.** The spec says that a failure writes nothing (`:119`). A document that is not the source's, or that is too old, is a failure: nothing is written and the run is retried. But in a document that is the source's, a currency can be absent, or give a rate that is not valid. Then the other currencies are written, the run succeeds, and the currency left out keeps its last rate in force. The job logs it at `warn`, with the currency and a code of the log alone. A retry would get the same document, which changes once a day, and each retry is a request to a source that asks for one a day. The same holds for a TRM period: an old period that is not valid does not stop today's rate from being stored.

**R5. The cross divides by the units per dollar.** The source gives units of each currency per dollar, so `cop_per_unit = TRM ÷ units per USD`. That is the spec's `TRM × (USD per EUR)` (`:117`) without rounding the inverse first. The division is `checked_div`, then rounded once to 6 decimals, half away from zero, the strategy of §3.8 (`:151`), as indicators' `round_rate`. It rounds a rate, not money: `round_money` (BAR-24) rounds to 2 decimals, and the methods its clippy rule refuses, `Decimal::round_dp` and `Decimal::round` (`:151`), are not the one `round_rate` calls, `round_dp_with_strategy`.

**R6. The day of a crossed rate.** The pairs' document is dated by its `time_last_update_unix`. The crossed rate is stored on the Bogotá day of the run, crossed with that day's TRM. A document dated more than 36 hours before the run fails it, `PAIRS_STALE`, and writes nothing. The source updates at about 00:02 UTC, 19:02 of the day before in Bogotá, so at 06:30 its document is about 11.5 hours old: 36 hours allows one missed update, never two. A document dated more than 5 minutes after the run fails it too, `PAIRS_DATED_AHEAD`: a clock gone wrong at the source must not pass the age check.

**R7. The TRM's days.** `fx_trm` reads the latest 30 rows, about seven weeks, and writes every day they cover. So one run repairs a day that an earlier run missed, and takes in a correction the source made. A period is left out when:
- it ends before it starts;
- it covers more than 10 days;
- its value is not a rate;
- a day of it falls more than 90 days before the run's Bogotá day or more than 10 after it, so that a broken source rewrites neither history nor the future: the 30 latest rows span about seven weeks, holidays included;
- a day of it has another value in another period.

A day that two periods give the same value is written once. The run fails, `TRM_NOT_PUBLISHED`, and writes nothing, only when no period left covers the run's Bogotá day; the error carries the periods left out, so that the job logs them before it fails. `fx_pairs` checks for the day's TRM before it asks for the pairs, so that a day without it costs the pairs' source, which allows one request a day, nothing but the retries of a failed request.

**R8. The variables are the documents' URLs, and the providers write the query.** `.env`'s rule refuses `$`, `&` and `?` (CLAUDE.md), so neither variable can carry a query: `INGEST_TRM_URL` is `https://www.datos.gov.co/resource/32sa-8pi3.json`, to which the provider adds `$order=vigenciadesde DESC&$limit=30`, in place of any query the URL carries, and `INGEST_FX_PAIRS_URL` is `https://open.er-api.com/v6/latest/USD`, asked as it is.

**R9. One type for a source's URL.** The rule that a provider's URL keeps (`https`, or `http` on a loopback host) has one type today, `KeySetUrl` (`crates/adapters/providers/src/key_sets.rs:44-80`), which `barras-api` reads its two key-set variables into. The two new variables follow the same rule (§5, `:361`). So `KeySetUrl` becomes `SourceUrl`, and `KeySetUrlError` becomes `SourceUrlError`, used by the key sets and by both new sources, so that the rule lives in one type. The rename is mechanical; no behaviour changes.

**R10. The rated currencies are indicators' own list until BAR-23.** Indicators has `RATED`, `[USD, EUR, VES]`, and `CROSSED`, `[EUR, VES]`. `GetRatesInForce` answers the currencies of `RATED`, which it hands to the store, so no indicators query reads `barras.currencies`. BAR-23 moves `CURRENCIES` to the kernel (§3.3), and both lists then derive from it.

**R11. `GetRatesInForce` answers each rate's source, not its attribution.** The spec has it answer "the Attribution of the sources behind them" (§3.6, `:121`). An `Attribution` is the providers adapter's (`crates/adapters/providers/src/attribution.rs:6-12`), which no module may take. So each rate in force carries its `RateSource`, and BAR-26's bridge in `barras-api`, which may take both, maps each source to the attributions behind it.

## Settled points

**S1. The module.** `just new-module indicators` writes `crates/modules/indicators`, package `barras-indicators`. It takes `barras-kernel`, `async-trait`, `rust_decimal`, `thiserror` and `time`. It has a `testing` feature with the fake store in `src/testing.rs`, as settings has (`crates/modules/settings/src/testing.rs`). The generator's example port and use case are removed.

**S2. The domain**, in `src/domain/`:
- `rate.rs`:
  - `CopPerUnit`, a `Decimal` over 0, with at most 6 decimals, under `10^14`, so that it fits `numeric(20,6)`. Its constructor returns `CopPerUnitError`, which has no code and names the rule broken.
  - `RateSource`, `DatosGovCo` and `OpenErApi`, with the codes `datos_gov_co` and `open_er_api`.
  - `Rate`: a currency, the day it is valid on, its `CopPerUnit` and its `RateSource`.
  - `RATED` and `CROSSED` (R10).
- `trm.rs`: `TrmPeriod`, its first and last days and its value as given. `trm::days` keeps the valid periods, expands them into one `Rate` per day of USD, and names each period left out with its first day and its reason (R7).
- `cross.rs`: `round_rate` (R5); `cross::rates` crosses the units per dollar of each currency of `CROSSED` with a day's TRM. Each currency is written, or left out with its reason (R4).
- `in_force.rs`: `RateInForce`, the day asked, the currency, the day of the row, its `CopPerUnit` and its source. `in_force::pick` is the rate in force, a pure function of some rows, the days and the currencies, which the fake store calls (§3.6, `:120`).
- `errors.rs`: `IndicatorsError` (S3).
- A reason to leave out is an enum with a `code()` that only the log uses, as `MAIL_NOT_AN_ADDRESS` is (CLAUDE.md):

| Code | Left out |
| --- | --- |
| `PERIOD_REVERSED` | a TRM period that ends before it starts |
| `PERIOD_TOO_LONG` | a TRM period of more than 10 days |
| `PERIOD_OUT_OF_RANGE` | a TRM period with a day more than 90 days before the run's Bogotá day or more than 10 after it (R7) |
| `RATE_NOT_VALID` | a value that is not a `CopPerUnit`; for a pair, a units per dollar of 0 or less, or a cross that rounds to 0 or reaches `10^14` |
| `DAYS_IN_CONFLICT` | a TRM period with a day that another period gives another value |
| `PAIR_MISSING` | a currency of `CROSSED` absent from the pairs' document |

**S3. `IndicatorsError`.** Each variant has the kind `Unavailable`. None of them reaches a route in this stage (§3.19, `:312`).

| Code | When |
| --- | --- |
| `INDICATORS_UNAVAILABLE` | the store failed; its source is kept |
| `TRM_NOT_PUBLISHED` | no valid TRM period covers the run's Bogotá day |
| `TRM_MISSING` | `fx_pairs` found no USD row for its day (ADR-0043, `:32`) |
| `PAIRS_STALE` | the pairs' document is more than 36 hours old (R6) |
| `PAIRS_DATED_AHEAD` | the pairs' document is dated more than 5 minutes after the run (R6) |

**S4. The port**, `src/ports/rate_store.rs`, `RateStore`:
- `upsert(&[Rate], fetched_at)` writes the rates in one statement, keyed by currency and day.
- `rate_on(currency, day)` reads the row of that exact day, or none.
- `in_force(days, currencies)` reads, in one statement, the rate in force of each currency on each day.

**S5. The use cases**, each one struct with one `execute`, its own input and output types. Each holds `Arc<dyn RateStore>`; all but `GetRatesInForce` also hold `Arc<dyn Clock>`.
- `StoreTrm` takes the periods. It reads the clock once, for the Bogotá day and `fetched_at`. It writes the valid days and answers how many, with the periods left out (R7). Without a valid period over its day it answers `TRM_NOT_PUBLISHED` with the periods left out.
- `CheckTrmOfTheDay` takes nothing. It reads the clock once and answers `TRM_MISSING` without the USD row of its Bogotá day, so that `fx_pairs` asks the pairs' source for nothing on such a day (R7).
- `StoreCrossedRates` takes the document's time and the units per dollar of each currency. It checks the age and that the document is not dated ahead (R6), reads the USD row of its Bogotá day, crosses each currency (R5), writes those that cross, and answers them with those left out (R4). With nothing to write, it calls no `upsert`.
- `GetRatesInForce` takes some days, each counted once, and answers `in_force` of `RATED` on them. A currency with no row at or before a day is absent for that day, so the caller leaves it unconverted.

**S6. The table**, by `just db-migrate create_fx_rates`:

```sql
CREATE TABLE barras.fx_rates (
    currency text NOT NULL REFERENCES barras.currencies (code) CHECK (currency <> 'COP'),
    valid_on date NOT NULL,
    cop_per_unit numeric(20,6) NOT NULL CHECK (cop_per_unit > 0),
    source text NOT NULL CHECK (source IN ('datos_gov_co', 'open_er_api')),
    fetched_at timestamptz NOT NULL,
    PRIMARY KEY (currency, valid_on)
);
```

Each CHECK carries the comment that says why (ADR-0007). The primary key serves the rate in force: the latest row at or before a day is one step back in the index (§3.20, `:319`). `roles.sql` gives `barras_ingest` its rights on new tables already (`infra/staging/sql/roles.sql:53-55`).

**S7. The repository**, `crates/adapters/postgres/src/indicators/rate_repository.rs`, `RateRepository`, built like `SettingsRepository` (`crates/adapters/postgres/src/settings/settings_repository.rs:26-39`), with a `RateRow` and a mapper in both directions:
- `upsert` is one `INSERT … SELECT FROM UNNEST(…) ON CONFLICT (currency, valid_on) DO UPDATE` of the value, the source and `fetched_at`, on the primary pool.
- `rate_on` reads one row by its key, on the primary pool, since `fx_pairs` reads what `fx_trm` may have written a minute before.
- `in_force` is one statement on the read pool: `UNNEST` of the days, crossed with the currencies, each with a `LATERAL` read of the latest row at or before the day.
- Every `sqlx` error is `INDICATORS_UNAVAILABLE`, with it as its source.
- A row that does not map back, such as a source the code does not know, is `INDICATORS_UNAVAILABLE` too, as settings' repository does.

**S8. The providers**, from the template of `crates/adapters/providers/src/sample.rs`, each with its `NAME`, its `ATTRIBUTION`, a constructor that takes the `SourceUrl`, the user agent, `ClientSettings` and the metrics, and a `fetch()`:
- `TrmProvider`, `datos_gov_co`. Its attribution is the Superintendencia Financiera de Colombia, under CC BY-SA 4.0, linked to the dataset's page. It reads each row through `TrmRow`, its first and last days and its value, into a `TrmPeriod`.
  - A row whose `unidad` is not `COP`, whose dates are not at midnight, or whose `valor` is not an exact decimal, makes the document `PROVIDER_UNEXPECTED_RESPONSE`.
  - A value that is a decimal but not a rate is the use case's to refuse (R7).
  - More than 30 rows, a source that ignored `$limit`, makes the document `PROVIDER_UNEXPECTED_RESPONSE`, so that the job's warnings stay bounded.
- `UsdPairsProvider`, `open_er_api`. Its attribution is "Rates By Exchange Rate API", linked to <https://www.exchangerate-api.com>. It answers `UsdRates`: the document's time and the units per dollar of each currency asked for that it carries.
  - A `result` other than `success`, a `base_code` other than `USD`, a time that is not a whole number of seconds, or a rate asked for that is not a JSON number, makes the document `PROVIDER_UNEXPECTED_RESPONSE`.
  - The rates are read through `RawValue` into `Decimal`, the asked ones alone (above, "The decimals").
- The providers adapter takes `barras-kernel`, for `Currency`; `barras-indicators`, for `TrmPeriod` and `UnitsPerDollar`; `rust_decimal`; `time`; and serde_json's `raw_value` feature.

**S9. The jobs**, in `apps/ingest/src/rates.rs`, beside `pruning.rs`, its template (`apps/ingest/src/pruning.rs:1-52`):
- `FxTrm` is `fx_trm`, `Daily(06:00)`. It fetches through `TrmProvider`, calls `StoreTrm`, and logs each period left out at `warn`, `a TRM period was left out`, with its first day and its code, on `TRM_NOT_PUBLISHED` too.
- `FxPairs` is `fx_pairs`, `Daily(06:30)` (R3). It calls `CheckTrmOfTheDay`, then fetches through `UsdPairsProvider` the currencies of `CROSSED`, calls `StoreCrossedRates`, and logs each currency left out at `warn`, `a rate was left out`, with the currency and its code.
- Both use `RetryPolicy::STANDARD` and the standard deadline. A failure is `JobError::with_source(code, error)`, with the code of the `ProviderError` or the `IndicatorsError`, so `ingest_runs` records it (`crates/adapters/jobs/src/job.rs:115-135`).
- `rates::jobs(…)` builds both from the URLs, the user agent, the metrics' registry, the store and a clock. `run` wires them with `SystemClock` and `RateRepository` on the primary pool, and pushes them into `Dependencies::jobs` (`apps/ingest/src/lib.rs:60-79`, `:118-145`), so that `build_app` stays as it is. The tests call the same function.

**S10. The configuration.** `IngestConfig` (`apps/ingest/src/config.rs:18-28`) gains `trm_url` and `fx_pairs_url`, each a `SourceUrl` read like `KeySetUrlValue` (`apps/api/src/config.rs:657`). `VARIABLES` (`:33-38`) gains both names.
- `.env.example` holds the real URLs (R8), as §5 asks (`:363`). So `just dev-ingest` fetches the real sources.
- `infra/staging/main.tf` writes both into the environment of `barras-ingest` (`:125-150`). Its tasks reach the internet already (`infra/modules/network/main.tf:177`; `infra/modules/ecs_service/main.tf:95`).

**S11. The process tests stay off the internet.** Every binary that `apps/ingest/tests/e2e_process.rs` starts takes the values of `.env.example`, whose URLs are now the real sources. So the helper behind `with_database` (`:79-81`) sets both URLs to a closed port, as `unreachable_database` does for the database (`:70`). Every start that serves goes through it; the others stop before they serve, on a configuration or a command line refused (`:123`, `:140`, `:386`, `:404`, `:426`). With a real database, both jobs now run at start and fail there, so the assertion that reads every run (`:215-216`) reads only `sample` and `prune_ingest_runs`.

**S12. Where each behaviour is tested.** The binary reads the system's clock, and the runner runs each daily job once at start (CLAUDE.md, the jobs).
- So the process tests (Task 6) write their recordings when they run: a TRM period from yesterday to tomorrow, and the pairs dated at the start of the test. They seed USD's rows of those three days with the recording's value, so that `fx_pairs` finds the same TRM whichever job runs first, and a run that crosses Bogotá's midnight, 05:00 UTC, still finds its day.
- A test that would run across 11:00 or 11:30 UTC, the slots, first waits for the slot to pass, at most the half-minute the test runs, so that the scheduled run never asks a recording a second time.
- A start that kept a real source's URL would reach the internet from CI without failing a test. So the helper of S11 sets both URLs for every serving start, and the tests that run the jobs replace them with their recordings.
- What depends on a date (`TRM_NOT_PUBLISHED`, `PAIRS_STALE`, the cross's figures, a currency left out) is tested on the jobs themselves, in process, with a `FixedClock` and the spike's recordings: each test calls the job's `run` once, so no retry of the runner meets a recording.

## Tasks

The order goes from the kernel to the binary, each layer on the one before it. Every task's tests are written first and assert errors by their code.

### Task 1: the Bogotá day in the kernel

**Files:**
- `crates/kernel/src/clock.rs`: `BOGOTA` and `bogota_date(at)`. For an instant whose Bogotá form falls outside `time`'s calendar, `bogota_date` answers the instant's own date, so it never panics. Both are exported from `lib.rs` (`:23-24`). The kernel's `time` takes its `macros` feature.
- `crates/adapters/jobs/src/schedule.rs:10` and `lib.rs:49`: the kernel's `BOGOTA`, re-exported (R1).
- `CLAUDE.md`: the kernel's line of the layout names the Bogotá day.
- `crates/workspace-hack/`, `Cargo.lock`: `just hakari`, since the kernel's `time` takes a feature.

**Tests:**
- `bogota_date` of 04:59:59 UTC is the day before, and of 05:00:00 UTC the same day.
- An instant at the end of the calendar answers its own date.
- The jobs adapter's schedule tests pass unchanged.

**Commit:** `refactor(BAR-21): move the bogota day to the kernel`.

### Task 2: one type for a source's URL

**Files:**
- `crates/adapters/providers/src/key_sets.rs:44-80` and `lib.rs:47-52`: `SourceUrl` and `SourceUrlError` take the place of `KeySetUrl` and `KeySetUrlError`, in a file of their own, `source_url.rs` (R9).
- Every use, in the providers adapter, `apps/api` and their tests; `CLAUDE.md`, where it names the key sets' URL type.

**Tests:** the key sets' tests, renamed, pass unchanged; `SourceUrl` keeps its own tests: `https`, `http` on `127.0.0.1`, `::1` and `localhost` pass; `http` elsewhere, another scheme and no URL are refused, each by its error; `Debug` shows the host alone.

**Commit:** `refactor(BAR-21): name the url every source is read from`.

### Task 3: the indicators module

**Files:**
- `crates/modules/indicators/`, by `just new-module indicators`: the domain (S2), the error (S3), the port (S4), the use cases (S5), `src/testing.rs` with `FakeRateStore`, which keeps its rows in memory, answers `in_force` with `in_force::pick`, and fails every call when told to, and `README.md`: its use cases, its port and the table it owns.
- `CLAUDE.md`: the module in the list of modules (`indicators` is there), its error codes where the modules' are named.

**Tests:**
- `CopPerUnit`: `0.000001` and `99999999999999.999999` pass; `0`, a negative, 7 decimals and `10^14` are refused.
- `RateSource` reads back from its code; another code is refused.
- `trm::days`:
  - one period of one day;
  - the spike's span of four days, `2026-11-14` to `2026-11-17`;
  - a reversed period, one of 11 days and a value of 0, each left out with its code while the others are kept;
  - two periods that give one day the same value write it once; with different values, both are left out, `DAYS_IN_CONFLICT`.
- `cross::rates`:
  - the spike's figures, `3706.386535` for EUR and `3.677231` for VES on a TRM of `3459.43`;
  - a tie at the seventh decimal rounds away from zero;
  - a units per dollar of 0 and a negative one are `RATE_NOT_VALID`, and so is a cross that rounds to 0;
  - a currency absent is `PAIR_MISSING`.
- `in_force::pick`: the row of the day; the latest before a gap; none before the first row; each currency on its own.
- `StoreTrm`, with a `FixedClock` and the fake:
  - writes every valid day, the run's included, and answers what it left out;
  - with no period over the run's day it answers `TRM_NOT_PUBLISHED` and writes nothing; a period over that day left out is carried in the error;
- `trm::days`: the days 90 before the run's day and 10 after it are kept; a period that straddles either edge is `PERIOD_OUT_OF_RANGE`, and is in conflict with none.
  - the day is Bogotá's: at 04:30 UTC the run's day is the day before.
- `StoreCrossedRates`:
  - crosses with the USD row of its day and writes EUR and VES;
  - a document 36 hours old is taken, and one a second older is `PAIRS_STALE`;
  - a document dated 5 minutes ahead is taken, and one a second later is `PAIRS_DATED_AHEAD`;
  - no USD row of its day is `TRM_MISSING`, though an older one exists;
  - with every currency left out it writes nothing and succeeds.
- `CheckTrmOfTheDay`: the USD row of its Bogotá day is enough; without it, though other rows exist, `TRM_MISSING`.
- `GetRatesInForce`: a day asked twice is answered once; a currency without a row is absent.
- Every use case answers `INDICATORS_UNAVAILABLE` when each store call it makes fails (§6).

**Commit:** `feat(BAR-21): add the indicators module and its rates`.

### Task 4: the table and the repository

**Files:**
- `migrations/<timestamp>_create_fx_rates.sql` (S6).
- `crates/adapters/postgres/src/indicators/rate_repository.rs` (S7). `barras-indicators` enters `[workspace.dependencies]` with this first taker, then `just hakari`.
- `crates/adapters/postgres/tests/int_fx_rates.rs`.
- `.sqlx/`, by `just db-prepare`.
- `docs/schema/barras-schema.md:200-202`: the columns of `fx_rates`.

**Tests:**
- The mapper's round trip, both ways, each source.
- `upsert`: writing twice is harmless; a new value, source or `fetched_at` replaces the old on conflict.
- `rate_on`: the day's row, and none on another day.
- `in_force`: the latest row at or before each day, across a gap; nothing before the first row; each currency on its own; days given out of order.
- The table refuses `COP`, a currency not in `barras.currencies`, a value of 0 and an unknown source.
- A store whose database is down answers `INDICATORS_UNAVAILABLE`.

**Commit:** `feat(BAR-21): store the rates in fx_rates`.

### Task 5: the two providers

**Files:**
- `crates/adapters/providers/src/trm.rs` and `usd_pairs.rs` (S8), exported from `lib.rs`.
- `crates/adapters/providers/Cargo.toml`: `barras-kernel`, `rust_decimal`, `time` and serde_json's `raw_value`; then `just hakari`.
- `crates/adapters/providers/tests/fixtures/datos_gov_co/` and `open_er_api/`: the spike's captures, each recording with its `origin`, the source's URL and the date of the capture.
- `crates/adapters/providers/src/tests/trm.rs` and `usd_pairs.rs`.

**Tests**, the contract tests of §6, against `RecordedSource`:
- the TRM of a weekday, and a weekend's period of three days;
- the query as sent, `%24order=vigenciadesde+DESC&%24limit=30`;
- the pairs, EUR and VES read exactly, and a currency asked for that the document lacks, answered absent;
- a 5xx, then a success;
- 31 rows, `PROVIDER_UNEXPECTED_RESPONSE`;
- a body that is not the document: another `unidad`, a time of day in a date, a `valor` that is not a decimal, a `result` of `error`, a `base_code` other than `USD`, and a rate asked for given as a string, each `PROVIDER_UNEXPECTED_RESPONSE`;
- each provider's `Debug` names its host alone.

**Commit:** `feat(BAR-21): fetch the trm and the dollar's pairs`.

### Task 6: the jobs in barras-ingest

**Files:**
- `apps/ingest/src/rates.rs` (S9); `config.rs` (S10); `lib.rs`, the wiring, and the doc of `Dependencies::jobs`, which no longer holds "none in the binary" (`:60-79`).
- `apps/ingest/Cargo.toml`: `barras-adapter-providers` a normal dependency (`:37`), and `barras-indicators`; then `just hakari`.
- `.env.example` and `infra/staging/main.tf` (S10).
- `apps/ingest/tests/e2e_rates.rs`, the jobs in process (S12); `e2e_process.rs` (S11, S12).
- `CLAUDE.md`: the variables, with their rule; the jobs, `fx_trm` and `fx_pairs`, beside `prune_ingest_runs`; "the jobs and their frequencies are listed in ADR-0013" names ADR-0043 too (`CLAUDE.md:427`).

**Tests:**
- In process, against a Postgres container, the spike's recordings and a `FixedClock`:
  - `fx_trm` writes every day of the 30 rows;
  - `fx_pairs` writes EUR and VES of the day with the spike's figures;
  - `fx_pairs` without the day's USD row fails `TRM_MISSING`, writing nothing and asking its source for nothing;
  - with the document dated two days before, it fails `PAIRS_STALE`;
  - with VES absent, it writes EUR, keeps VES's earlier row, and logs `a rate was left out` with `PAIR_MISSING`;
  - `fx_trm` with no period over the clock's day fails `TRM_NOT_PUBLISHED`; with the period over that day left out, it logs it first;
  - each source answering 5xx fails its job with `PROVIDER_UNAVAILABLE`, writing nothing.
- The binary, against a Postgres container:
  - with recordings written for the day, it records a succeeded run of each job and holds the day's rates;
  - with both URLs at a closed port and yesterday's rows seeded, it records a failed run of each job, `fx_trm` with `PROVIDER_UNAVAILABLE` and `fx_pairs` with `TRM_MISSING`, and the rows are as they were.
- The configuration: each variable missing, `http` on a host that is not a loopback, and not a URL, each named; `.env.example` both ways, as the existing test checks (`e2e_process.rs:435-465`).

**Commit:** `feat(BAR-21): run the fx_trm and fx_pairs jobs`.

### Task 7: the gate

1. `just verify` and `just test-int`, green.
2. `just quality` on the paths of the change: a CRAP score under 10, no pair at 0.8 or above and no surviving mutant are the targets (ADR-0034). What misses a target is fixed, or named in the pull request's description with its reason.
3. A review and a security audit, each on a `git archive` copy of the branch in a scratch folder. Each finding is fixed in a commit of its own, or answered in the description.
4. A check by hand against the real sources: `just db-up`, `just db-reset` and `just dev-ingest`, then the rows of `barras.fx_rates` and `barras.ingest_runs` by `psql`.
5. The description, by the `pr` skill on the template, checked with `cargo xtask check-pr`. It names R2's relay of the BCV's rate and R3's time.
6. The branch pushed by its clone's own command, through the hooks; the card to `EN PRUEBA`.

## Carried to later cards

| Point | Where it is closed |
| --- | --- |
| `RATED` and `CROSSED` derive from the kernel's `CURRENCIES` (R10) | BAR-23, which moves them (§3.3) |
| Capital's `ExchangeRates` and its bridge to `GetRatesInForce` | BAR-26 (§3.6, `:121`) |
| The attributions where the rates are shown: the Superintendencia Financiera's, CC BY-SA 4.0, and "Rates By Exchange Rate API". A crossed rate has both sources behind it, so the bridge maps `open_er_api` to both | BAR-26 (§3.6, `:122`; §3.11) |
| open.er-api.com's terms: rates for information alone, never re-distributed as a feed of rates | BAR-26, in the dashboard's use of them, and any later route that shows a rate |
| The rates of the last 35 days in the seeds, for the dashboard's baselines (§3.20, `:326`) | The seed of the demo user's capital, which needs capital's tables (BAR-23 to BAR-25) |
| A rate's age shown on the screen | A later stage; until then, `ingest_job_last_success_timestamp_seconds` is the alert (§11) |

## Merge Danger

Each risk, and what holds it.

- **`barras-ingest` reads two new variables.** Without `INGEST_TRM_URL` and `INGEST_FX_PAIRS_URL` it refuses to start.
  - *Held by:* `infra/staging/main.tf` sets both. The owner applies `infra/` before the merge deploys; otherwise the deploy's rollout of `barras-ingest` fails, and the old revision keeps running.
- **One migration, only adding.** `barras.fx_rates`, which no code before it reads.
  - *Held by:* a rollback to the previous commit runs on the new schema.
- **Two outside sources, called daily from staging.** datos.gov.co asks nothing. open.er-api.com asks for its attribution, for one request a day, and that its rates serve information alone.
  - *Held by:* each job makes one request a day, more only on a retry; no route shows a rate until BAR-26, which carries the attribution and the terms.
- **VES rests on a relay.** open.er-api.com relays the BCV's rate today, and could stop relaying it.
  - *Held by:* VES's last rate stays in force, a warning is logged each day the rate is missing, and after its last row a person sees their bolívares unconverted (§9 Q8).
- **No new crate from outside.** `barras-indicators` joins the workspace; `Cargo.lock` gains no crate from crates.io.
