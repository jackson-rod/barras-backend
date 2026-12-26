# indicators

The module `barras-indicators`. It has three parts: the currencies, the official figures and the
rates of the banks.

The currencies (ADR-0043; BAR-21 plan): the value in Colombian pesos of one unit of each currency a person may hold, one row per currency and
day. The dollar comes from the TRM that datos.gov.co publishes, each period expanded to its days;
the euro and the bolívar are crossed through the TRM of the day with the units a dollar buys, from
open.er-api.com.

The official figures (BAR-32 spec §3.13; BAR-39 plan): inflation and unemployment, a percent a
month, which DANE publishes and the OECD republishes.

The rates of the banks (the same): what each bank of the kernel's `Institution` reports to the
Superintendencia Financiera, an effective annual percent, on the day of each cut. A CDT's is by term.
The savings' is that of the active savings of natural persons: what the money already there earns,
not an offer to who opens an account. Either is what the bank reported, not what it will pay, and
Barras calls none the best (ADR-0022).

## Routes

The HTTP adapter serves them, and `openapi.json` holds their answers. Each is signed in: it names
`indicators:read` of the kernel's catalog, and sits behind the bearer guard, which answers 401
`UNAUTHENTICATED` or `TOKEN_EXPIRED` unless the token is accepted, then 403 `PERMISSION_DENIED`
unless the token's role grants the permission, then 429 `RATE_LIMITED` past what a person may ask of
the node (ADR-0062).

| Route | Access | Use case | Error codes besides the guard's |
| --- | --- | --- | --- |
| `GET /api/v1/indicators` | `indicators:read` | `GetIndicators` | `INDICATORS_UNAVAILABLE` |
| `GET /api/v1/indicators/observations` | `indicators:read` | `ListObservations` | `INDICATORS_UNAVAILABLE`, `PLAN_REQUIRED`, `VALIDATION_FAILED` |
| `GET /api/v1/bank-rates` | `indicators:read` | `ListBankRates` | `INDICATORS_UNAVAILABLE` |

`observations` takes `series`, the code of one, and `cursor`, the `nextCursor` of the page before, a
month `YYYY-MM`; either wrong is a field of `VALIDATION_FAILED`. A figure that is missing is `null`, and
every answer credits in `sources` whom what it shows is owed to. The currencies reach the app through
the screens that convert money, such as Home.

## Use cases

Each holds its ports as public fields and has one `execute`. Every failure of a store is
`INDICATORS_UNAVAILABLE`.

The currencies' use cases: the two that write and `CheckTrmOfTheDay` also hold the kernel's
`Clock` and read it once, for the run's Bogotá day and the `fetched_at` the writers hand the
store; the two that write write nothing when they fail.

- `StoreTrm`: takes the TRM's periods, writes the dollar's rate of every day the valid ones cover,
  judged from the run's day, in one `upsert`, and answers how many days it wrote, with the periods
  left out. Without a valid period over the run's day, `TRM_NOT_PUBLISHED`, which carries the
  periods left out, so that the job logs them before it fails.
- `StoreCrossedRates`: takes the pairs' document, the time it was updated and the units a dollar
  buys of each currency. A document more than `PAIRS_MAX_AGE`, 36 hours, before the run is
  `PAIRS_STALE`, and one more than `PAIRS_MAX_AHEAD`, 5 minutes, after it is
  `PAIRS_DATED_AHEAD`, both judged before the store is read; a run's day without its own dollar
  rate is `TRM_MISSING`, though an older one exists. It writes each currency of `CROSSED` that
  crosses, in one `upsert`, and answers those with the currencies left out; when every one is
  left out it calls no `upsert` and succeeds.
- `CheckTrmOfTheDay`: takes nothing, and answers whether the store holds the dollar's rate of the
  run's day, `TRM_MISSING` when not, though an older one exists. `fx_pairs` calls it before its
  fetch, so that a day without its TRM costs the pairs' source no request.
- `GetRatesInForce`: takes some days, counts each once, and answers the rate in force of each
  currency of `RATED` on each, in one call of the store; a currency with no rate at or before a
  day is absent for that day, so the caller leaves its money unconverted. Each rate carries its
  `RateSource`, which the caller maps to its attribution.

The others judge every day and month by the Bogotá day of the kernel's `Clock`, and hand the bound to
the port:

- `StoreObservations`: takes a series, reads it from its source, since January 2010 on every run, and
  writes the months it can read, so that a month DANE revised, or one an earlier answer lacked, is
  mended by the next run. The last month it takes is the one before the run's: none is official
  before it ends. It answers how many months were written, and those left out. Its caller runs it for
  each series, so that one that fails does not stop the other: that is the job `indicators_oecd`,
  daily at 08:00. A source of which no month is kept is `INDICATORS_FAILED`, whose cause counts what
  was left out by code.
- `GetIndicators`: takes nothing, and answers each series' newest month and the calendar month
  before it, the dollar's rate in force today with its own day, and whom the figures shown are owed
  to. A figure that is missing is none, and never hides the others.
- `ListObservations`: a series' months, the newest first, 50 a page with `FULL_HISTORY`. Without it,
  the 12 newest and no next page, and a `before` is `PLAN_REQUIRED`, decided before the store is
  read. `more` says for both whether older months exist.
- `StoreBankRates`: reads the cuts of the last 10 days and writes their rates, so that a run missed
  or a cut corrected is mended by the next. A rate of 0 means that nothing was taken: it is neither
  written nor told. It answers too the banks of the source's own list that had no row in those days,
  a row of 0 or one left out for its rate counting as one: they fail nothing, and the job names them.
  A source of which nothing is kept is `BANK_RATES_FAILED`, as above.
  The job `bank_rates` runs it, daily at 07:00.
- `ListBankRates`: the latest cut of each bank for its savings and for its CDTs, each of its own day
  and at most 30 days old, in the order of the kernel's list. A bank with neither is left out.
- `PruneBankRates`: deletes the cuts more than 400 days old, and answers how many rates they were. The
  job `prune_market_bars` runs it.

`testing`, behind the feature of that name, holds a fake of each port, in memory, whose stores keep
to their ports' contracts; and `Fakes`, which builds every use case on them and a `FixedClock`. A
store and the source of the bank rates fail every call while their `outage` is set, and the source of
the figures the reads of each series given to `fail`.

## Ports

- `RateStore`: `upsert`, the rates in one statement keyed by currency and day, a row held already
  taking the new value, source and `fetched_at`, so a run done twice is harmless; `rate_on`, a
  currency's row of that exact day, or none; `in_force`, the rate in force of each currency on
  each day, in one statement, as `in_force::pick` gives it.
- `ObservationStore`: `upsert`, a series' months in one step, one kept already taking its new value,
  since DANE revises; `latest`, the newest month of every series with the calendar month before it, at
  once; `newest`, a series' months before one, the newest first.
- `SeriesSource`: `months`, a series' months from one on, as published. The providers adapter's
  `OecdProvider` implements it on the OECD's SDMX service.
- `BankRateStore`: `upsert`, rates in one step, one kept already taking its new value; `latest`, the
  rates of the latest cut of each bank for its savings and for its CDTs, none before a day; `prune`.
- `BankRateSource`: `institutions`, the banks it reads; `rates`, those of the cuts from a day on,
  as published. The providers adapter's `BankRatesProvider` implements it on the dataset `axk9-g2nh`
  of datos.gov.co, and knows which entity is which bank.

## Domain

- `rate`: `CopPerUnit`, the pesos of one unit, above 0, below 10^14, with at most 6 decimals once
  its trailing zeros are dropped; `RateSource`, `datos_gov_co` or `open_er_api`, read back from its
  code; `Rate`, a currency's `CopPerUnit` on a day and its source; `RATED`, the currencies with a
  rate, each of the kernel's `CURRENCIES` but COP: USD, EUR and VES; `CROSSED`, those crossed
  through the TRM, each rated one but USD: EUR and VES. Both are taken from the lists before them,
  whose first entries the build checks are COP and USD.
- `trm`: `TrmPeriod`, a value and the days it covers; `days` expands the periods to one dollar rate
  per day, in day order, and leaves out a period that is reversed, covers more than `MAX_DAYS`, 10,
  has a day more than `MAX_DAYS_BACK`, 90, before the run's Bogotá day or more than `MAX_DAYS`
  after it, has a value that is not a `CopPerUnit`, or gives a day another value than a valid
  period does. A period outside that window counts in no conflict. Two periods that give a day the
  same value write it once.
- `cross`: `rates` crosses each currency of `CROSSED`, `TRM ÷ units per dollar`, divided exactly
  and rounded once by `round_rate`, to 6 decimals, half away from zero; a currency the pairs lack,
  or whose cross is not a `CopPerUnit`, is left out.
- `in_force`: `pick` gives each currency's rate in force on each day asked, its latest row at or
  before the day; none before its first row.
- `left_out`: `LeftOut`, why a period or a currency was left out, each with a stable code:
  `PERIOD_REVERSED`, `PERIOD_TOO_LONG`, `PERIOD_OUT_OF_RANGE`, `RATE_NOT_VALID`,
  `DAYS_IN_CONFLICT` and `PAIR_MISSING`; for a month of a series, `PERIOD_NOT_A_MONTH`,
  `PERIOD_OUT_OF_RANGE`, `VALUE_MISSING` and `VALUE_OUT_OF_RANGE`; for a bank's rate,
  `CUT_OUT_OF_RANGE`, `VALUE_MISSING` and `RATE_NOT_VALID`. What is left out does not fail the run.
- `series`: `Series`, `inflation` and `unemployment`, by code, each in `percent`.
- `period`: `Period`, a calendar month, `2026-11`; `EARLIEST`, January 2010.
- `percent`: `Percent`, from -100 to 1,000, rounded by the kernel's `round_money` to the 2 decimals
  DANE publishes, and always written with both.
- `observation`: `Observation`, a series' value in a month, read from a `PublishedMonth`, which must
  be one of those asked for; `LatestFigures`, two of them.
- `bank_rate`: `BankProduct`, `savings`, or `cdt` with its `CdtTerm`; `CDT_TERMS`, the thirteen terms,
  each with the number and the label of its account in the source, its shortest day and its longest,
  none for the last. The source's account 40 is not among them: it carries the label of the 10, so
  its days are not known. `AnnualRate`, over 0 and at most 100, with 2 decimals; `BankRate`, read from
  a `PublishedRate`; `by_institution`, the rates of each bank together.
- `attribution`: `Attribution`, whom a figure is owed to, which the composition root hands over.

## Errors

`IndicatorsError`, every variant of kind `Unavailable` but `PLAN_REQUIRED`, which is `Forbidden`:

| Code | When |
| --- | --- |
| `PLAN_REQUIRED` | The plan does not include the months past the newest 12 |
| `INDICATORS_UNAVAILABLE` | A store failed; its source is kept |
| `TRM_NOT_PUBLISHED` | No valid TRM period covers the run's Bogotá day; it carries the periods left out, which its message never names |
| `TRM_MISSING` | The store holds no dollar rate of the pairs' day, though an older one may exist |
| `PAIRS_STALE` | The pairs' document is more than 36 hours old |
| `PAIRS_DATED_AHEAD` | The pairs' document is dated more than 5 minutes after the run |
| `INDICATORS_FAILED` | The source of a series failed, or none of what it answered is kept |
| `BANK_RATES_FAILED` | The source of the bank rates failed, or none of what it answered is kept |

## Tables

It owns four. `barras.fx_rates`: one row per currency and day, the pesos of one unit, its source and the
time it was fetched. The migration `create_fx_rates` makes it, and the Postgres adapter's
`RateRepository` implements `RateStore` on it: the writes and a day's row on the primary pool, the
rates in force on the read pool.

The migration `create_official_figures` makes the other three:

- `barras.indicator_series`: the two series, by code, with their unit and the provider they are read
  from. The migration writes its rows, which no role of the binaries changes.
- `barras.indicator_observations`: one row per series and month, its value and the time it was
  fetched. `ObservationRepository` implements `ObservationStore` on it: the writes on the primary
  pool, the rest on the read pool.
- `barras.bank_rates`: one row per bank, product, cut and shortest term, with the longest term and
  the rate; savings have 0 and none for their term. `BankRateRepository` implements `BankRateStore`
  on it: the writes on the primary pool, `latest` on the read pool.

Of the binaries, only `barras-ingest` writes any; in staging `barras_api` has no right to write the last two.
