---
paths:
  - "crates/modules/markets/**"
  - "**/src/markets/**"
  - "apps/ingest/src/market_*.rs"
  - "apps/ingest/src/trend*.rs"
  - "**/src/bitstamp/**"
  - "**/tests/**/*markets*.rs"
  - "**/tests/**/*trends*.rs"
  - "**/src/markets.rs"
  - "apps/ingest/src/market_feed/**"
  - "apps/ingest/src/quote_publisher.rs"
  - "apps/ingest/src/pruning.rs"
  - "apps/api/src/{instrument_catalog,market_prices,latest_headlines}.rs"
  - "**/tests/**/*{favorites,market_data,quotes_and_bars}*.rs"
---

# Markets and trends

## Contract with the app

- Mercados is markets' signed-in routes, of `markets:read`: `GET /api/v1/markets`, the listed instruments by name, with a cursor, each with its quote and its sparkline; `GET /api/v1/markets/popular`, the 10 cryptos of most quote volume over 24 hours; `GET /api/v1/markets/{instrumentId}`, an instrument's page, a delisted one's too, with `favorite`, its `trend`, its 3 newest `headlines`, and whom its prices and its headlines are owed to in `sources`; and `GET /api/v1/markets/{instrumentId}/bars`, its chart, whose `range` is `day`, `week`, `month` or `year`, in one answer without a cursor. `month` and `year` need `FULL_HISTORY`: the use case `GetBars` decides it before it reads the store, and answers 403 `PLAN_REQUIRED`, whether or not the instrument exists. The page's headlines come through markets' port `LatestHeadlines`, bridged to news' `ListHeadlines`, and are the same for every plan; a read of them that fails answers `MARKETS_UNAVAILABLE`. The page's `trend` is `{ rank, score, reasons, computedAt }`, read in one statement with the quote, and `null` for an instrument the last ranking lacks or a delisted one, when that ranking is 24 hours old or older, and, without `ALL_SUGGESTIONS`, for one ranked past the 8 first, since a page tells no more of the ranking than the list (BAR-32 spec §3.8; BAR-36 plan R2 to R4; BAR-37 plan R7; BAR-38 plan R11 to R13).
- The trends are markets' signed-in route, of `markets:read`: `GET /api/v1/trends`, the listed instruments of the last ranking, the first first, the same list for everyone (ADR-0022). It takes no parameter and has no cursor. Each item is the `instrument`, `quote` and `sparkline` of Mercados' list with its `rank`, `score` and `reasons`, of `PRICE_UP`, `PRICE_DOWN`, `VOLUME_SURGE` and `IN_THE_NEWS`. Lite gets the 8 first; Pro, with `ALL_SUGGESTIONS`, at most 50; `more` says for both whether others were ranked. Neither is ever answered `PLAN_REQUIRED`. Every answer carries `disclaimer`, `INFORMATIONAL_ONLY`, an empty one too, whose `computedAt` is `null`. A ranking 24 hours old or older, as a job that stopped leaves, counts as none: `ListTrends` and `GetMarket` judge it by their clock. `sources` credits the prices shown (BAR-32 spec §3.11; BAR-38 plan R8, R12).
- The favourites are markets' too: `GET /api/v1/me/favorites`, of `markets:read`, the newest star first, delisted ones included; `PUT` and `DELETE /api/v1/me/favorites/{instrumentId}`, of `markets:write`, each the same when done twice. A person has at most 50: another star answers 409 `FAVORITE_LIMIT_REACHED`, counted under the person's lock, as capital's creates count theirs. The namespaces of every advisory lock are `Namespace`, of the Postgres adapter's `person_lock.rs`; `Namespace::Trends` is of no person, and `lock_whole` takes it for the replacement of the ranking (BAR-32 spec §3.12; BAR-36 plan R3; BAR-38 plan, task 3).

## Jobs

They run under the runner of `jobs.md`.

- The feed of the live quotes, of `apps/ingest/src/market_feed.rs`: `bitstamp_market`, which runs while `INGEST_SOURCES` names `bitstamp`. A run lists the instruments Bitstamp prices and reads the ticker, so that every pair has a quote, then keeps a task for each thing that waits, so that none waits on another's network, and a trade on nothing (BAR-34 plan R1 to R4, S5):
  - the stream, which connects again inside the run by the jobs adapter's `backoff`, full jitter from 1 second doubling up to 30, started over after a connection that lived 60 seconds; the ticker, every 30 seconds; and the bars of the last 3 minutes, 10 seconds past each minute, a minute that comes due during a read let go;
  - the desk, which holds the `QuoteBook` and the `Throttle`, in memory alone;
  - the publisher, which sends each quote to Valkey through `ValkeyQuotePublisher`, a tick and then the latest quote; and the writer, which writes the quotes that changed to `barras.quotes_latest` every 5 seconds. Each holds at most the newest quote of each instrument.
  - A failure of Bitstamp, Valkey or Postgres once the run started is a `warn` with its code, and the run goes on: a write or a publish that failed keeps its quotes unless a newer one came, and the publish is tried again a second later and said at most once a minute. Every quote is published again each minute, since a Valkey that restarted has none. The run fails `MARKET_FEED_FAILED` only when the instruments cannot be read or a task ends or panics, and takes the other tasks with it. Cancelled, it writes what it holds. So its row of `barras.ingest_runs` is a run, over many connections to Bitstamp, and `ingest_feed_connected` says that the run is alive, not the stream.
  - A pair missing from the source, `MARKET_PAIR_MISSING`, or with a number refused, `MARKET_NUMBER_REFUSED`, an event dated more than 5 minutes ahead or 7 days behind and an element of an answer that cannot be read included, logs `a pair was left out` once, and again only after it came back, at most once a minute. No line names a price.
- The bars' jobs, of `apps/ingest/src/market_bars.rs`: `market_bars`, every hour while `INGEST_SOURCES` names `bitstamp`, from 10 seconds past it, since Bitstamp gives the hour that closed only some seconds later, writes the last 3 hours and the last 2 Bogotá days of each pair and mends the gaps; it fails `MARKET_BARS_FAILED` when a pair's bars could not be read or written, once the others ran, and a pair the source no longer knows is a `warn`. `prune_market_bars`, daily at 03:30, with no switch, deletes the minutes older than 30 days, the hours older than 2 years, and the rankings of `barras.trend_history` and the cuts of `barras.bank_rates` older than 400 days (BAR-38 plan, task 3; BAR-39 plan R12). The bars, the rankings and the cuts are deleted whichever of the three fails; the run then fails `MARKET_BARS_FAILED`. The feed and `market_bars` hold a `BitstampRest` each, so that a first fill holds up no minute (BAR-34 plan R5, R6, R14, S6 to S8).
- The trends' job, of `apps/ingest/src/trends.rs`: `trend_scores`, every minute, with a deadline of 50 seconds, one try, since the next minute's run is its retry, and no switch, runs markets' `ScoreTrends` (BAR-38 plan R10, task 4).
  - It ranks every listed instrument whose quote is less than 24 hours old with the domain's `trend::score`: 40 points for the move over 24 hours, 40 for the volume's surge and 20 for the headlines of 24 hours, each by the share of the other instruments with less, ties counting half; then by quote volume, then by symbol (BAR-32 spec §3.11; BAR-38 plan R3, R4, R12).
  - The surge is the volume of 24 hours over the average of the day bars from 31 to 2 Bogotá days before, both in the base, and 1 with fewer than 7 days or an average of zero (BAR-38 plan R1, R2).
  - One transaction, under an advisory lock, deletes the last ranking and inserts the new one in `barras.trends`, and keeps it in `barras.trend_history` when its hour has none, so the first run of an hour that ends well writes the hour (BAR-38 plan R5, R6).
  - When the instruments of the top 8, or their order, changed from the ranking it deleted, it publishes the top to Valkey; so does a process's first run, and the run after one that did not publish the top it changed. A publish that fails fails no run: it logs `the top of the trends was not published` at `warn` with its code and its error (BAR-38 plan R7).
  - It logs `the trends were scored` at `info`, with `scored`, how many, and `published`. A read or a write that fails leaves the last ranking whole and fails the run, `TREND_SCORES_FAILED`.
