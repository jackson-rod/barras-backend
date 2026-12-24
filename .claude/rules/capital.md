---
paths:
  - "crates/modules/capital/**"
  - "**/src/capital/**"
  - "apps/ingest/src/snapshots.rs"
  - "apps/ingest/src/day_closes.rs"
  - "**/tests/**/*capital*.rs"
  - "**/tests/**/*dashboard*.rs"
  - "apps/api/examples/load_dashboard.rs"
  - "**/src/capital.rs"
  - "apps/api/src/{exchange_rates,instrument_catalog,market_prices}.rs"
  - "**/tests/**/*snapshots*.rs"
---

# Capital

## Contract with the app

- Home and `GET /api/v1/investments` value an investment that follows an instrument with a quote in force, one less than 7 days old, at its quantity times the quote's price, and any other at its stored value. `valuedBy` says which, `market` or `entered`, and `quoteAt` the quote's time. Nothing is stored, and a write answers `entered`. The `sources` of both credit the source behind each market value, Home's after those of its rates (ADR-0012, ADR-0049; BAR-36 plan R5 to R7, R10).

## Jobs

They run under the runner of `jobs.md`.

- The capital snapshots' job, of `apps/ingest/src/snapshots.rs`: `capital_snapshots`, daily at 00:05, writes what each person holds, by class and currency, as the capital of the Bogotá day before the run's, whatever the hour it runs at. An investment that follows an instrument counts at what the instrument closed that day at, the close of its last 1-minute bar of the 7 days that end with it, and at its stored value without one; the closes are read once, before the first batch, through `apps/ingest/src/day_closes.rs`, and when they cannot be read the run fails with nothing written. A person's day is written once, and a day missed is never rebuilt. A person whose sum in a class and a currency reaches 10^18, which no amount holds, is left out whole that day: the run succeeds and logs how many at `warn`, never who. It reads its people `FOR KEY SHARE`, the lock a snapshot's foreign key takes, only earlier, so that no purge deletes a person between the read and the write: a purge that holds the person first makes the batch wait and pass over them, gone, and one that comes second passes over the person to its next run (ADR-0043, ADR-0049; BAR-25 plan R1, R2, S4; BAR-97 spec §3.11; BAR-112 plan R5).
