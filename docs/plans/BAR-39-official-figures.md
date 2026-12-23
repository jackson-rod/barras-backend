# BAR-39 plan: the official figures and the bank rates

Ticket: BAR-39 (T-08), <https://trello.com/c/8ITmNQHp>. It carries out §3.13 of the [stage 5 spec](../specs/BAR-32-markets-news-and-indicators.md), with its parts of §3.1, §3.15 to §3.21 and §5.

## Goal

A person reads inflation, unemployment, the TRM and what their banks pay for savings and CDTs. Two daily jobs keep the figures, each with its source beside it.

## What the sources settled (R)

Both sources were read by hand on 2026-12-23.

**The OECD**

- **R1. The document is asked for with `format=jsondata`,** beside `accept: application/json`, which alone brings another, older layout. The template's GET sends `accept: */*`, so this provider's client asks for JSON itself: that is the request read by hand. The answer is SDMX-JSON 1.0: `data.structure.dimensions` names the dimensions of the series and the periods, and `data.dataSets[0].series` holds one series, whose `observations` are keyed by the period's index. The periods come in no order.
- **R2. The provider holds the document to what it asked.** One series, whose dimensions, read by their id, are Colombia, monthly, and the measure asked for; else `PROVIDER_UNEXPECTED_RESPONSE`, and the months stored stay. An index without a period, or one period twice, refuses the document too. A period that is no month, a `null` value, which SDMX allows, or one out of range leaves that month out, with a `warn` by code. The last month taken is the one before the run's, in Bogotá: no official month exists before it ends, so a figure of the running one is a mistake that would stand as the latest.
- **R2b. A value is read from the number's text,** as `usd_pairs` reads its own, never through a float, then rounded to 2 decimals by the kernel's `round_money`, the workspace's one rounding. DANE publishes 2 decimals: the OECD's 6.6171 for November is DANE's 6.62. A percent goes from -100 to 1,000; inflation may be negative.
- **R3. Every run reads the whole history.** `startPeriod` is always 2010-01. A run that read 24 months once a series had any would lose the older ones for good after a short first answer. The two whole histories weigh 35 KB each, once a day, and the upsert is idempotent, so reading less would save nothing worth a second case. A period without data answers 404, which fails the run, as it should.
- **R4. Each series is read and stored alone,** by a call of `StoreObservations` for each. The job goes on past one that fails and logs it with its code; the run then fails `INDICATORS_FAILED`, and its retry does both again, harmlessly.

**The bank rates**

- **R5. Savings rates join,** as the spec foresaw (§10): the dataset carries them for each entity, unit 7, account 10, the active savings of natural persons. The dataset names the account a balance, so its rate is that of the money already there, not an offer. The product is `savings`, with no term, and the README says what it measures. With it Nequi and RappiPay appear, which issue no CDT.
- **R6. A CDT's term is read from its account's number, never from its label.** The dataset labels two accounts «A 30 DIAS», 10 and 40, on every day since 2024. The second stands between 45 and 60 days, so it is likely 46 to 59, but the source does not say so: account 40 is left out rather than shown under a guess. The other thirteen are a fixed list in the domain, each with its shortest and longest day; the longest of «SUPERIORES A 360 DIAS» is none. An account whose label no longer matches the list refuses the document: a layout that moved must not relabel a rate.
- **R7. A term is stored as days,** `min_days` and `max_days`, in place of the spec's `term_days` and `term_label`: the app words a term in its own language, and Spanish text of the source would be one more thing to translate. The key is institution, product, `min_days` and cut; savings have 0.
- **R8. The entities.** Type and code: Bancolombia 1/7, Davivienda 1/39, Banco de Bogotá 1/1, BBVA 1/13, Scotiabank Colpatria 1/42, Lulo Bank 1/65, Nu 4/128, RappiPay 4/124, Nequi 4/130. Daviplata is a product of Davivienda and has no entity. The exchanges, the broker and `other` have none. The nine codes were checked against the dataset's own names on 2026-12-23. A code that stops reporting would be noticed only when its last cut is no longer shown, so a run names in one `warn`, `BANK_MISSING`, the banks it had no row of in its ten days, and fails nothing. A row of zero, or one left out for its rate, counts: that bank still reports. The list is the provider's `ENTITIES`, read through the port, so it is written once. Scotiabank Colpatria, silent since October (R10), is named every day until it reports again.
- **R9. A run reads the cuts of the last 10 days,** in one request, of these entities and accounts alone. The dataset has a cut each working day, so a run missed, or a cut corrected, is mended by the next. Read by hand without the account 40, the days from 13 to 23 December came as 436 rows, 69 KB; the same days with it, 71 KB, took 2.7 seconds, inside the template's 10. At most 14 rows an entity and a day: under 1,400, under the request's limit of 2,000; an answer that reaches the limit is refused. A query without the days takes over half a minute, so none is made. No row comes twice; one that did would refuse the document, since one statement cannot write a key twice. A row of an entity or an account not asked for is passed over, as the spec says, and never stored.
- **R10. The latest cut is each bank's own, for each product, and one older than 30 days is not shown.** BBVA does not sell every term every day, so a bank's last day is its own. Scotiabank Colpatria has reported nothing since October: a rate that old would look like today's beside the others, as a frozen price did in BAR-38 (R12 there). Each entry carries its `cutDate`. Rows of zero are left out: they mean that nothing was taken.
- **R14. A row without its rate leaves that rate out alone,** whether `tasa` is missing or `null`, with `VALUE_MISSING`: the source leaves out a member it has no value for, and one such row must not stop every bank. Every other member stays required, and a document in which every row lacks its rate keeps nothing, so the run fails.

**Both**

- **R13. Each provider reads at most 1 MiB,** not the template's 8, through a decoder of its own handed to `ProviderClient::get`, as the news feed's is. A whole history weighs 35 KB, and 2,000 rows of the banks some 320 KB, so a longer body is another document.

**The API**

- **R11. The TRM is that of the Bogotá day,** the rate in force as `GetRatesInForce` reads it, from the same `RateStore`, with its own day. A TRM not stored is `null`, and so is a series without months: a figure that is missing never hides the others. `previous` is the calendar month before the latest, `null` when it is not stored, so that the two always compare a month with the one before.
- **R12. The bank rates are pruned by the job that prunes the rest,** `prune_market_bars`, through a use case of indicators. A failure of one deletion does not stop the others.

## Contract

`GET /api/v1/indicators`, `indicators:read`:

```json
{
  "series": [
    {
      "code": "inflation", "unit": "percent",
      "latest": { "period": "2026-11", "value": "6.62" },
      "previous": { "period": "2026-10", "value": "6.30" }
    }
  ],
  "trm": { "value": "4012.35", "currency": "COP", "date": "2026-12-23" },
  "sources": [{ "source": "DANE", "text": "Fuente: DANE, vía OCDE", "link": "https://data-explorer.oecd.org/" }]
}
```

`GET /api/v1/indicators/observations?series=&cursor=`:

- `{ "series", "unit", "items": [{ "period", "value" }], "nextCursor", "more", "sources" }`, newest first.
- Lite gets the 12 newest and `nextCursor` always `null`. Pro, with `FULL_HISTORY`, gets 50 a page. A cursor without it answers 403 `PLAN_REQUIRED` before any read. The cursor is the last period, `YYYY-MM`.

`GET /api/v1/bank-rates`:

- `{ "items": [{ "institution", "name", "savings": { "rate", "cutDate" }, "cdt": { "cutDate", "terms": [{ "minDays", "maxDays", "rate" }] } }], "sources" }`, in the order of the kernel's list. `savings` or `cdt` is `null` when the bank has none; a bank with neither is left out.
- `sources` names the Superintendencia Financiera, the licence CC BY-SA 4.0 and the dataset's link.
- Rates are effective annual percents, strings.

## Tasks

1. **The domain and the use cases,** in indicators: `Series`, `Period`, `Observation`, `BankProduct`, `CdtTerm`, `BankRate`; the ports `ObservationStore`, `SeriesSource`, `BankRateStore`, `BankRateSource`; `StoreObservations`, `StoreBankRates`, `GetIndicators`, `ListObservations`, `ListBankRates`, `PruneBankRates`. Fakes and tests.
2. **Postgres.** Migration `create_official_figures`: `indicator_series` with its two rows, `indicator_observations`, `bank_rates`. The repositories; `roles.sql` and `int_roles`: no role writes `indicator_series`, and `barras_api` writes none of the three; the table lists of `int_reset` and `e2e_database_commands`. `int_` tests: a run twice, a month revised, the latest cut of each bank and product, at 30 days and past them, paging without a gap, the prune.
3. **The providers** `oecd` and `bank_rates`, each with its attribution and its contract tests on recordings captured by hand, trimmed: a changed layout, an account relabelled, a row of an entity we do not read, an answer at the limit, no data.
4. **The jobs** `indicators_oecd`, daily at 08:00 while `INGEST_SOURCES` names `oecd`, and `bank_rates`, daily at 07:00, with no switch; the prune; the variables `INGEST_OECD_URL` and `INGEST_BANK_RATES_URL`, in the configuration, `.env.example`, staging's Compose file and the process tests' environments; staging's Compose file reads `oecd` too, as spec §3.1 says.
5. **The API.** The three routes, `IndicatorsPorts::wire` and `offline`, `openapi.json`, `e2e_` tests with every code and both plans.
6. **Seeds and docs.** Two years of months and one cut of each bank, invented and round, but Scotiabank Colpatria, of which the source gives nothing to take the invented rate's place; CLAUDE.md, the glossary, the schema, the READMEs, dated notes in the spec for R5 to R7, `docs/schema` as built.
7. **Close.** One code review and one security audit of the whole branch, `just quality` on what changed, the push through the hooks, the pull request.

## Risks

- **The migration is one-way.** It adds three tables.
- **The OECD's terms are not read yet** (spec §9 Q4), so production keeps `oecd` out of `INGEST_SOURCES` until BAR-10 clears them.
- **Two variables more:** a local `.env` without them stops `barras-ingest` at start.
- **The figures are the OECD's copy of DANE's,** a day or more behind DANE's own publication.
- **A rate is what the bank reported, not what it will offer.** The names of the fields and the README say so; no text of Barras calls one the best (ADR-0022).
- **A cut corrected to zero keeps its old rate.** A row of zero is left out (R10), so nothing overwrites the rate stored before, which is shown until a newer cut or its 30 days. Accepted: a cut corrected so is not known to have happened.
