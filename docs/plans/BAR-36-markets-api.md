# BAR-36 plan: the markets API, favourites and market value

Spec: [BAR-32](../specs/BAR-32-markets-news-and-indicators.md) §3.7 to §3.9, §3.12, §3.17 to §3.23. Decision: [ADR-0049](../adr/0049-an-investment-valued-at-its-market-price.md), which the owner accepted on 2026-12-22. Ticket: BAR-36 (T-05), <https://trello.com/c/cIt2OWSs>, whose bullet "bars with a cursor" is older than the spec: a chart is one answer.

One pull request, one task at a time, test first. Every commit compiles and passes the hooks, with its `.sqlx/` and `openapi.json`. The docs move with the code they describe.

## Refinements of the spec

**R1. The trend and the headlines of an instrument's page come with their tickets.** Neither has a table or a module yet, so `GET /api/v1/markets/{instrumentId}` answers without `trend` and `headlines`, and BAR-38 and BAR-37 add them. A field added breaks no client; one that is always `null` would say something untrue. As BAR-33 plan R4 did with the alias.

**R2. Popular ranks by the quote volume as it stands.** The spec counts a peso pair at the TRM. Every listed crypto is priced in dollars (ADR-0051), so the conversion has no input. A test of the migrated catalog fails when a listed crypto has another currency, and the ticket that lists it brings the conversion. A crypto without a quote in force is left out.

**R3. A delisted instrument keeps its page and its chart.** `GET /api/v1/markets/{instrumentId}` and its `/bars` answer it, the page with `delistedAt`; an id no instrument ever had answers 404 `INSTRUMENT_NOT_FOUND`. The lists of Mercados and Popular hold listed ones alone. A favourite that is delisted stays in the list, with `delistedAt`; starring one answers 404. So the item of every list carries `delistedAt`, `null` while listed.

**R4. A range is a window back from now.** `day` is the bars that start within the last 24 hours, `week` 7 days, `month` 30, `year` 366, the start itself left out, so that no range passes its count of §3.8. The plan is judged before any read of the store, and a range the plan lacks answers 403 `PLAN_REQUIRED` whether or not the instrument exists.

**R5. Reading an investment values it; writing one does not.** `GET /api/v1/investments` and Home answer the market value, and both carry `valuedBy` and `quoteAt`. The answer of a create, an update, a movement recorded or deleted is what the movements give, `valuedBy` `entered`: prices read after the commit could fail a write that landed, and a person who sends a movement again stores it twice. The description of each route says so, and the app reads Home after a write, as it does today.

**R6. A market value that does not fit falls back.** The product is `holding::value`'s, exact in whole units of 10^-18 and rounded once. A price capital cannot hold, or a product of 10^18 or more, leaves the holding at its stored value, `entered`: a person can type any quantity, and one figure must not take their Home down. In the snapshots' SQL the same product falls back by the same bound, and a test holds the two roundings equal on a tie.

**R7. A quote is in force while its time is less than 7 days before the clock.** Markets alone knows the rule (`MarketQuote::in_force_at`), and hands capital only prices in force. No SQL reads `now()`.

**R8. Home reads its capital, then the prices of what it holds, beside the rates.** `both(stored then prices, rates)`. With no linked investment, no price is asked for.

**R9. An instrument's answer carries its `onboardingCode`.** BAR-33 plan R11 kept the code inside, since no route needed it yet; the spec (§3.8) has the app match «Las que manejas» by it, so every answer that holds an instrument now gives it, `null` when onboarding names none. Markets checks its form alone, as a symbol's: the codes are settings', and the table's CHECK holds them.

**R10. A market value credits its source.** Home and the list of investments now show values made of Bitstamp's quotes, and ADR-0012 asks a source shown to carry its attribution. The price in force that capital reads carries whom it is owed to, by the instrument's source, from the one mapping of the composition root that a market's page uses too. Home's `sources` holds the rates' attributions, then those behind each holding valued at `market`, each once; `GET /api/v1/investments` answers `sources` the same way, without rates. A price in force that values nothing (R6) credits nobody. The schema `RateAttribution` becomes `CapitalAttribution`, since it no longer speaks of rates alone.

**R11. A day without a bar closes at the last one before it, up to 7 days back.** The review found that a day the source or the feed was down would be recorded at the entered values while Home still showed the market's, and the days after would show a gain that never happened. The owner decided on 2026-12-22 to use the last close within the 7 days that end with the day, as long as a quote is in force. Both statements take their bounds from one function, `bogota_days::closing_span_of`.

## Shapes

- **markets, domain:** `MarketListing` (instrument, `delisted_at`, quote or none, sparkline of at most 24 closes); `BarRange` (`day`, `week`, `month`, `year`; its interval, its window, whether every plan has it); `FAVORITE_LIMIT` 50; `Attribution` (source, text, link); `InstrumentPrices` (instrument, its source, the price in force with its time or none, the closes asked for).
- **markets, ports:** `MarketStore`: `page`, `popular`, `one`. `BarStore` gains `series(instrument, interval, after)`, `None` when no instrument has the id, and `closes(day)`. `QuoteStore` gains `prices(instruments, days)`, one statement. `FavoriteStore`: `list`, `is_starred`, `star`, `unstar`.
- **markets, use cases:** `ListMarkets`, `ListPopular`, `GetMarket`, `GetBars`, `ListFavorites`, `StarInstrument`, `UnstarInstrument`, `GetPrices`, `GetDayCloses`.
- **markets, errors:** `FavoriteLimitReached`, 409 `FAVORITE_LIMIT_REACHED`; `PlanRequired`, 403, whose code is the kernel's `AccessError::PLAN_REQUIRED`.
- **capital, port** `MarketPrices`: `in_force(instruments, baselines)` for Home and the investments, `closes_of(day)` for the snapshots. `apps/api` and `apps/ingest` each bridge it, and each side wires only what it calls.
- **capital, domain:** `Valuation` (`Entered`, or `Market { value, quote_at }`), worked out by one pure function that Home and the list share.

The reads go to the read pool, except the favourites, which a person reads right after starring: the primary.

`MarketQuote` is in the document already, from the realtime adapter, and no adapter depends on another. The HTTP adapter declares the same schema, field for field, and `build` refuses the app when the two differ (ADR-0033).

## Tasks

1. **The quote and the list.** `MarketStore`, `ListMarkets`, `ListPopular`, `GetMarket`; the statement of a page with its quotes and sparklines, `LEFT JOIN LATERAL` on the bars' key; the three routes; the attribution of Bitstamp on the page, from the provider through the composition root.
2. **The chart.** `BarRange`, `GetBars`, the route, its 403 documented for both `PERMISSION_DENIED` and `PLAN_REQUIRED`. A test holds the `day` answer of the busiest shape under 64 KB compressed.
3. **Favourites.** The migration; the store, whose `star` locks the person, answers a starred one before it counts, and counts before it inserts; the namespaces of the person's locks in one place, shared with capital; the three routes; `barras_ingest` loses its rights on the table in `roles.sql`, with `int_roles`; deleting a person deletes theirs.
4. **Prices for capital.** `GetPrices` and `GetDayCloses`; the port `MarketPrices`; the valuation; `ListInvestments` and `GetDashboard`; the DTOs; the bridge of `apps/api`.
5. **The snapshots.** The day's closes read once, before the batches, and handed to each as arrays; the bridge of `apps/ingest`.
6. **Home's load test** links part of its people's investments to instruments with quotes and bars. It runs only at night in CI, so it runs here before the push, and its p95 and p99 go in the pull request.
7. **What is left of the docs:** ADR-0049 Accepted, and its row; `CLAUDE.md`, the markets and capital READMEs, the schema, the glossary (favourite, popular, sparkline, quote in force).

Then the review, `just quality` on the change, and `just verify` in the pre-push.

## Risks

- **A one-time jump.** The snapshots written before this change hold entered values, so the capital's change over 1, 7 and 30 days of a person with a linked investment compares a market value with an entered one until those days pass. The change of a holding does not: it compares prices.
- **An outage across midnight.** A run of `capital_snapshots` that catches up before the hourly job mends the minutes records the last close it finds, some hours old at most in a short outage, and the day stays so. Waiting for the mend would need one job to know of another, for a difference of hours of price.
- **The list's sparklines** read 24 rows per instrument through the bars' primary key, 1,200 for a page. Task 1 reads the plan of the statement on a filled table.
