# indicators

The module `barras-indicators`. This first part is its currencies (ADR-0043; BAR-21 plan): the
value in Colombian pesos of one unit of each currency a person may hold, one row per currency and
day. The dollar comes from the TRM that datos.gov.co publishes, each period expanded to its days;
the euro and the bolívar are crossed through the TRM of the day with the units a dollar buys, from
open.er-api.com. Every other part of the module, such as the economic indicators of DANE, comes in
its own stage.

## Routes

None: the rates reach the app through the screens that convert money, such as Home.

## Use cases

Each holds its ports as public fields and has one `execute`. Every failure of the store is
`INDICATORS_UNAVAILABLE`. The two that write and `CheckTrmOfTheDay` also hold the kernel's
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

`testing`, behind the feature of that name, holds `FakeRateStore`, the store in memory, which
answers `in_force` with `in_force::pick`, records each `upsert`, and fails every call while its
`outage` is set; and `Fakes`, which builds the four use cases on it and a `FixedClock`.

## Ports

- `RateStore`: `upsert`, the rates in one statement keyed by currency and day, a row held already
  taking the new value, source and `fetched_at`, so a run done twice is harmless; `rate_on`, a
  currency's row of that exact day, or none; `in_force`, the rate in force of each currency on
  each day, in one statement, as `in_force::pick` gives it.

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
  `DAYS_IN_CONFLICT` and `PAIR_MISSING`. A period or a currency left out is not a failed run.

## Errors

`IndicatorsError`, every variant of kind `Unavailable`:

| Code | When |
| --- | --- |
| `INDICATORS_UNAVAILABLE` | The store of the rates failed; its source is kept |
| `TRM_NOT_PUBLISHED` | No valid TRM period covers the run's Bogotá day; it carries the periods left out, which its message never names |
| `TRM_MISSING` | The store holds no dollar rate of the pairs' day, though an older one may exist |
| `PAIRS_STALE` | The pairs' document is more than 36 hours old |
| `PAIRS_DATED_AHEAD` | The pairs' document is dated more than 5 minutes after the run |

## Tables

It owns `barras.fx_rates`: one row per currency and day, the pesos of one unit, its source and the
time it was fetched. The migration `create_fx_rates` makes it, and the Postgres adapter's
`RateRepository` implements `RateStore` on it: the writes and a day's row on the primary pool, the
rates in force on the read pool.
