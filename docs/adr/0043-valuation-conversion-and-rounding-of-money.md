# ADR-0043: Valuation, conversion and rounding of money

Status: Proposed
Date: 2026-12-17

## Context

- Home shows a person's capital in any offered currency, by class and by holding, and its change over one, seven and thirty days (BAR-22 spec). Capital's monthly view, the budgets, the goals and the trends will value, convert and compare money too.
- ADR-0008 says money is a `Decimal` with its currency, `numeric(20,2)` for fiat. It does not say how an amount in one currency becomes another, how a figure is rounded, or what a person had on a past day.
- The official rate in Colombia is the TRM, pesos per dollar (ADR-0020). Every other rate Barras can get is against the dollar.
- `rust_decimal`'s `round_dp` sends a tie to the even digit; Postgres's `round(numeric, 2)` sends it away from zero. Two roundings, or the same one done twice, make figures that should be equal differ by a cent.
- A balance keeps no history: what a person had on a past day is known only if it was recorded that day.

## Decision

- **Every amount is stored in its own currency.** A balance, an investment's value and a snapshot's amount are never stored converted. Conversion happens when a figure is read, in the use case that shows it.
- **Rates go through the peso.** A rate is `cop_per_unit`: the pesos one unit of a currency is worth on a Bogotá day, with up to 6 decimals; COP is 1 and has no rate. The dollar's is the TRM. Every other currency is crossed through it: the TRM times the dollars one unit is worth that day, from a source of rates against the dollar. The rate in force on a day is the latest at or before it.
- **The rates belong to the `indicators` module.** A module that needs them declares its own port, which the composition root bridges to indicators' use case (ADR-0003). No other module reads `barras.fx_rates`.
- **One conversion.** An amount `a` in currency F, shown in T on day D, is `a × cop_per_unit(F, D) ÷ cop_per_unit(T, D)`, rounded once, at the end.
- **One rounding.** Half away from zero, to 2 decimals, as Postgres's `round(numeric, 2)`: the kernel's `round_money`. clippy disallows `Decimal::round_dp` and `Decimal::round`, so that no other rounding enters. A figure made of parts is the sum of its parts, each rounded, so every figure adds up to the one above it, to the cent.
- **A currency without a rate in force is unconverted.** Its amounts stay out of every converted figure and are shown apart, in their own currency. They are never converted at a guessed rate.
- **A past day is a snapshot.** A daily job records each person's capital at the end of each Bogotá day, one row per class and currency, in their own currency. A missed day is never rebuilt, and no read writes a snapshot.
- **A change is measured against a snapshot.** The change over n days compares the figures of now with the snapshot of the day n days before today, each converted at the rate in force on its own day.
- **An investment's value is stored.** It is its quantity times its last price, rounded, recomputed from its movements in the same transaction as each movement, until a market quote values it (T-02).
- **ADR-0013's jobs grow by three**, each daily in Bogotá time under the runner of ADR-0035: `fx_trm`, the TRM; `fx_pairs`, the rates against the dollar; `capital_snapshots`, the snapshots of the day before.

## Consequences

- The dashboard, the snapshots and later stages agree to the cent: one conversion and one rounding, in Rust, in one place.
- A currency's move against the one shown counts as change, since each day is converted at its own rate.
- A rate stored later never rewrites a stored figure.
- Every currency but the peso and the dollar depends on the TRM: a TRM that fails to arrive keeps the earlier one in force for all of them.
- A day the snapshot job misses leaves the changes that compare with it `null`; the job's metric `ingest_job_last_success_timestamp_seconds` is the alert.
- The snapshots are kept, for capital's monthly view: about 15 million rows a year at 10,000 people.
- A new currency needs a source of its rate against the dollar, or it stays unconverted.
