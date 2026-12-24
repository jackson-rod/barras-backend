---
paths:
  - "crates/modules/indicators/**"
  - "**/src/indicators/**"
  - "**/src/indicators.rs"
  - "apps/ingest/src/rates.rs"
  - "**/tests/**/*indicators*.rs"
  - "**/{oecd,bank_rates,trm,usd_pairs}.rs"
  - "apps/api/src/exchange_rates.rs"
  - "**/tests/**/*{rates,official_figures}*.rs"
---

# Official figures, bank rates and exchange rates

## Contract with the app

- The official figures and the banks' rates are indicators' signed-in routes, of `indicators:read` (BAR-32 spec §3.13; BAR-39 plan, Contract). `sources` credits whom the figures shown are owed to, and is empty when there are none.
  - `GET /api/v1/indicators` answers `series`, `inflation` then `unemployment`, each with its `latest` month and `previous`, the calendar month before it, and `trm`, the dollar's rate in force on the Bogotá day, with its own `date`. A figure that is missing is `null` and hides no other. It is the same for every plan (BAR-39 plan R11).
  - `GET /api/v1/indicators/observations` answers the months of one `series`, the newest first. Lite gets the 12 newest, and `nextCursor` is always `null`; Pro, with `FULL_HISTORY`, gets 50 a page. `more` says for both whether older ones exist. The `cursor` is a month, `YYYY-MM`; without `FULL_HISTORY` it answers 403 `PLAN_REQUIRED`, which the use case `ListObservations` decides before it reads the store.
  - `GET /api/v1/bank-rates` answers each bank's `savings` and `cdt`, by term in days, in effective annual percents, in the order of the kernel's institutions. Each is of the bank's latest cut for that product, with its `cutDate`, and `null` without one of the last 30 days; a bank with neither is left out. A rate is what the bank reported, not an offer, and no text calls one the best (ADR-0022). It is the same for every plan (BAR-39 plan R5, R10).

## Outside systems

- `OecdProvider`, the provider `oecd`, indicators' `SeriesSource`, reads one of DANE's series a request from the OECD's SDMX API, as SDMX-JSON, of at most 1 MiB (BAR-39 plan R1 to R3, R13):
  - `INGEST_OECD_URL` is the API's base; the provider writes the path of the series and the query.
  - A document that is not the one series asked for, by the ids of its dimensions, or in which a value names no period or two name one, is refused whole, `PROVIDER_UNEXPECTED_RESPONSE`. A period without data is the source's 404, `PROVIDER_REJECTED`.
  - A value is read from the number's text, never through a float. Indicators rounds it to 2 decimals with `round_money`, and leaves out a period that is no month, one that has not ended in Bogotá, a value missing or one out of range.
- `BankRatesProvider`, the provider `bank_rates`, indicators' `BankRateSource`, reads the dataset `axk9-g2nh` of datos.gov.co, in which the Superintendencia Financiera publishes what each bank reports (BAR-39 plan R5 to R9):
  - It asks for the days, the nine entities and the accounts it keeps, in one request of at most 2,000 rows and 1 MiB (R13). A row of another entity or account is passed over.
  - Which entity is which bank is its own list, `ENTITIES`, whose banks the port's `institutions` answers; which account is which term is indicators' `CDT_TERMS`, by the account's number. The account 40 is left out, since the source gives it the label of the 10.
  - An answer of 2,000 rows, an account under another label or a rate given twice refuses the document, `PROVIDER_UNEXPECTED_RESPONSE`. So does a row that lacks a member, but for its rate: one without `tasa`, or with `null`, is handed over without a rate, and indicators leaves it out alone, `VALUE_MISSING` (BAR-39 plan R14).

## Jobs

They run under the runner of `jobs.md`.

- The rates' jobs, of `apps/ingest/src/rates.rs`: `fx_trm`, daily at 06:00, reads the TRM's latest periods from datos.gov.co, at most 30, and stores each of their days from 90 days before its Bogotá day to 10 after it; `fx_pairs`, daily at 06:30, after `fx_trm`'s retries, fails `TRM_MISSING` without the day's TRM before it asks open.er-api.com for anything, then reads the dollar's pairs from it and stores each currency of `CROSSED` crossed through the day's TRM, VES among them, the BCV's rate relayed. A period or a currency left out logs at `warn` with its code, a failed `fx_trm` included, and the rate in force stays the earlier one (ADR-0043; BAR-21 plan R2, R3, R7).
- The jobs of the official figures and of the banks' rates, of `apps/ingest/src/indicators.rs`, each with `RetryPolicy::STANDARD` and `STANDARD_DEADLINE` (BAR-39 plan, task 4). No line of theirs names a figure or a rate.
  - `indicators_oecd`, daily at 08:00 while `INGEST_SOURCES` names `oecd`, runs indicators' `StoreObservations` for each series alone. Every run reads the whole history since January 2010, since DANE revises, and a month an earlier answer lacked is mended by the next. A series that fails stops not the other, and the run then fails `INDICATORS_FAILED` (BAR-39 plan R3, R4).
  - It logs for each series `an official figure was stored` at `info`, with how many `months`; `months of an official figure were left out` at `warn` for each reason, with its code and its count; and `an official figure was not stored` at `warn`, with its code and its error.
  - `bank_rates`, daily at 07:00, with no switch, runs `StoreBankRates`: it reads the cuts of the last 10 days, so a run missed or a cut corrected is mended by the next. A rate of 0 means that nothing was taken, and is neither stored nor told (BAR-39 plan R9, R10).
  - It logs `the bank rates were stored` at `info`, with how many, and `bank rates were left out` at `warn` for each reason, with its code, its count and the banks; and `banks had no row in the cuts read` at `warn`, with `BANK_MISSING` and the codes of the banks of `ENTITIES` that had no row in those days, which fails nothing (BAR-39 plan R8). A run that fails, or keeps nothing, is `BANK_RATES_FAILED`.
