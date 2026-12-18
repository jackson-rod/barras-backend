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

The port and the use cases come in the next commit. Until then the generator's example stands, so
that `src/application/` and `src/ports/` hold a file:

- `GetExample`: the example; removed with the next commit.

## Ports

- `ExampleSource`: the example; removed with the next commit.

## Domain

- `rate`: `CopPerUnit`, the pesos of one unit, above 0, below 10^14, with at most 6 decimals once
  its trailing zeros are dropped; `RateSource`, `datos_gov_co` or `open_er_api`, read back from its
  code; `Rate`, a currency's `CopPerUnit` on a day and its source; `RATED`, the currencies with a
  rate, USD, EUR and VES; `CROSSED`, those crossed through the TRM, EUR and VES.
- `trm`: `TrmPeriod`, a value and the days it covers; `days` expands the periods to one dollar rate
  per day, in day order, and leaves out a period that is reversed, covers more than `MAX_DAYS`, 10,
  has a value that is not a `CopPerUnit`, or gives a day another value than a valid period does.
  Two periods that give a day the same value write it once.
- `cross`: `rates` crosses each currency of `CROSSED`, `TRM ÷ units per dollar`, divided exactly
  and rounded once by `round_rate`, to 6 decimals, half away from zero; a currency the pairs lack,
  or whose cross is not a `CopPerUnit`, is left out.
- `in_force`: `pick` gives each currency's rate in force on each day asked, its latest row at or
  before the day; none before its first row.
- `left_out`: `LeftOut`, why a period or a currency was left out, each with a stable code:
  `PERIOD_REVERSED`, `PERIOD_TOO_LONG`, `RATE_NOT_VALID`, `DAYS_IN_CONFLICT` and `PAIR_MISSING`. A
  period or a currency left out is not a failed run.

## Errors

`IndicatorsError`, every variant of kind `Unavailable`:

| Code | When |
| --- | --- |
| `INDICATORS_UNAVAILABLE` | The store of the rates failed; its source is kept |
| `TRM_NOT_PUBLISHED` | No valid TRM period covers the run's Bogotá day |
| `TRM_MISSING` | The store holds no dollar rate of the pairs' day, though an older one may exist |
| `PAIRS_STALE` | The pairs' document is more than 36 hours old |

## Tables

None yet: `barras.fx_rates`, which it will own, comes with the port's adapter.
