# BAR-38 plan: the trends

Ticket: BAR-38 (T-07), <https://trello.com/c/AMqQCgrU>. It carries out §3.11 of the [stage 5 spec](../specs/BAR-32-markets-news-and-indicators.md), with its parts of §3.2, §3.8, §3.16, §3.17 and §3.19 to §3.22.

## Goal

Every minute `barras-ingest` ranks the instruments by how much is happening to them. The app reads one list, the same for everyone, informative only, and hears on `trends` when the top 8 changes.

## What the code settled (R)

Refinements of the spec. None changes the contract the owner approved.

- **R1. The surge compares base with base.** The spec divides the quote volume of 24 hours by the average of the `1d` bars. A bar keeps its volume in the base alone (`barras.market_bars.volume`), so a ratio of the two would mix dollars with bitcoins. The surge is `volume24h`, in the base too, over the average `volume` of the days. The order's second key stays the quote volume.
- **R2. The 30 days are whole and before the 24 hours.** They are the Bogotá days from 31 to 2 days before the run's. Today's bar is partial, and yesterday's overlaps the 24 hours being compared. The average is over the days that have a bar; fewer than 7, or an average of zero, gives a surge of 1.
- **R3. The score is exact.** With `n` instruments, a signal's rank is counted in halves, `2 × lower + equal others`, out of `2 × (n − 1)`. The score is one division of whole numbers, rounded half up, so no float or decimal decides a tie. A lone instrument scores 50.
- **R4. Listed instruments with a quote of the last 24 hours are scored** (R12). All are dollar pairs (ADR-0051), so the quote volume needs no conversion; BAR-36's test fails the day one is not.
- **R5. The table is replaced by delete and insert** in one transaction. `rank` is unique, and Postgres checks a unique index row by row, so an update that swaps two ranks would fail. The same transaction reads the top 8 that was there, by which the run knows whether its order changed: memory would forget it at a restart.
- **R6. The hour is written by the first run of the hour that ends well,** not only by that of its first minute. The job has one try, so a run lost at :00 would lose the hour. The insert happens when the hour has no row. The key, by instrument first, answers that too: Postgres 18 skips from one instrument to the next, so neither this nor the prune reads all of its rows, some 400,000.
- **R7. A publish that fails is made again by the next run.** It logs a `warn` with its code, and the run succeeds: the ranking is stored, and the app reads the list when it opens the screen. But an app with the list open would keep an old top until the order next changed, which may take hours. So `ScoreTrends` keeps in memory whether the last top is untold, from before it keeps a ranking until it has published it, and publishes when the order changed or while one is untold. It is true at start, since nobody there knows, so a process that starts publishes once, an empty top too. The memory is of one process: with two, the next run of the one that failed tells it. (Changed 2026-12-23 by the review of the branch: a publish that failed was not made again.)
- **R8. `computedAt` is `null` when nothing is scored.** Every answer carries `disclaimer`, an empty one too.
- **R9. The benchmark lives in `apps/ingest/benches/`.** A module crate may take tokio, mockall and insta alone in its tests (`module-dev-allowlist`), and widening that check for one benchmark is not worth it.
- **R10. The job has no switch,** as the spec's table says. Without quotes of the last 24 hours it leaves the list empty, so the seeds bring quotes with the trends.
- **R11. A page's trend is read beside its quote,** by `MarketStore::one`, in the same statement, so an instrument's page costs no other read. A delisted instrument has none, though the last ranking may still hold it.
- **R12. What is 24 hours old counts for nothing.** Every signal is over the last 24 hours, so a quote as old is not ranked: one in force, up to 7 days old, would rank a frozen price as if it had just moved. For the same reason a ranking as old is none, for the list, which answers as an empty one, and for the page: a job that stopped would leave its last ranking served for ever. One constant of the domain, `trend::current_after`, decides both, and the headlines', by the use cases' clock. So the seeds show their trends for a day. Found by the review of the branch.
- **R13. A page tells no more of the ranking than the list.** Without `ALL_SUGGESTIONS`, the `trend` of an instrument ranked past the 8 first is `null`: else Lite would read the whole ranking, page by page, and ADR-0022 gives it the top 8. `null` does not say which of the two it is. `GetMarket` takes the entitlements, as `ListTrends` does.
- **R14. A run of the headlines reads at most the first 200 items of its feed.** The provider bounds the feed at 2 MiB alone, which holds thousands of short items, every 5 minutes, and each would be stored and counted as news. El Espectador's carries 20. The run goes on with the 200, and the job logs at `warn` how many it left unread. It belongs to BAR-37's job, and is mended here, where the security audit found it.

## Contract

`GET /api/v1/trends`, `markets:read`:

```json
{
  "items": [
    {
      "instrument": {}, "quote": {}, "sparkline": [],
      "rank": 1, "score": 87, "reasons": ["PRICE_UP", "VOLUME_SURGE"]
    }
  ],
  "more": true,
  "computedAt": "2026-12-23T20:05:00.000Z",
  "disclaimer": "INFORMATIONAL_ONLY",
  "sources": []
}
```

- `instrument`, `quote` and `sparkline` take the shape and the names of the items of `GET /api/v1/markets`; `sources` credits the prices, as there.
- Lite gets the 8 first. Pro, with `ALL_SUGGESTIONS`, gets at most 50. `more` says whether others were scored. No parameter, no cursor.
- An instrument delisted since the last run is left out.
- `MARKETS_UNAVAILABLE` is the route's one code of its own.
- `GET /api/v1/markets/{instrumentId}` gains `trend`: `{ rank, score, reasons, computedAt }`, or `null`, when it is unranked or ranked past what the plan shows.
- `trend`'s data on the channel `trends` is `TrendsTop`: `{ computedAt, items: [{ instrumentId, symbol, score, rank }] }`, at most 8.

## Tasks

1. **The score,** in markets' domain, `trend.rs`: the signals, `trend::score`, the reasons `PRICE_UP`, `PRICE_DOWN`, `VOLUME_SURGE`, `IN_THE_NEWS`, the order (score, quote volume, symbol) and `TrendsTop`'s domain form. Tests: a lone instrument, ties, each key of the order, each reason at its threshold and just under it, the input's order making no difference. The benchmark at 50 and 500 instruments.
2. **The ports and use cases.** Markets: `HeadlineCounts`, `TrendStore`, `TrendPublisher`; `ScoreTrends`, `ListTrends`. News: `CountTaggedHeadlines` and its store method, one read for every instrument, by `publishedAt` within the last 24 hours. Fakes and tests.
3. **Postgres.** Migration `create_trends`: `barras.trends` and `barras.trend_history`, with their comments and checks. `MarketsTrendRepository`: the signals in one statement, the replacement (R5, R6) under an advisory lock, so that two runs at once go one after the other, the list with quotes and sparklines, the prune. `PruneBars` also deletes the trend history past 400 days, here since `prune_market_bars` needs the repository. `MarketStore::one` gains the trend (R11). `roles.sql` takes the writes on both from `barras_api`. The lists of tables in `int_reset` and `e2e_database_commands`. `int_` tests: ranks 1 and 2 swapped, an instrument that drops out, a failure that leaves the old list whole, two runs of one hour, the same run twice, the plans of the reads at a full catalog, and the pages read of the history's index, since a scan of all of it is no `seq_scan`, and `idx_tup_read` does not count the entries it passes over.
4. **The job.** `trend_scores` in `apps/ingest/src/trends.rs`, every minute, a deadline of 50 seconds, one try, `TREND_SCORES_FAILED`; the bridge of `HeadlineCounts`; the publisher on Valkey. `prune_market_bars` prunes the history. Tests in process, with a `FixedClock`, Postgres and Valkey: scored, published once at start and when the order changes, and not when it does not, Valkey down.
5. **The API.** The route, the page's `trend`, `MarketsPorts::wire` and `offline`, the gateway's schema `TrendsTop`, pinned by a test on each side as the quote is, `openapi.json`. `e2e_` tests: Lite at 8 with `more`, Pro at every one, the empty list with its disclaimer, two people who hold different things reading the same list, a `trend` on a real socket.
6. **Seeds and docs.** Invented quotes, 24 hours of hourly bars and the trends that `trend::score` gives for them, so that Mercados and Tendencias show something after `just db-reset`. CLAUDE.md, the glossary (trend, suggestion, surge), the schema, the READMEs of markets and news, dated notes in the spec for R1, R2 and R6.
7. **Close.** One code review and one security audit of the whole branch; `just quality` on what changed, again after any refactor; the push through the hooks; the pull request.

Each task runs the tests it touches. The whole suite runs once, in the pre-push hook.

## Risks

- **The migration is one-way.** It only adds two tables.
- **A run a minute** adds 1,440 rows a day to `barras.ingest_runs`, kept 90 days: some 130,000 rows, which `prune_ingest_runs` already deletes by date.
- **Few headlines** make most instruments tie on that signal. Ties count half, so they all get the same 10 points and the order comes from the price and the volume. With El Espectador off, that is every instrument.
- **The first weeks** have fewer than 7 whole days for a pair only until `market_bars` fills its days, on the first run.
- **Nothing here is advice** (ADR-0022): no person's table is read, and the reasons name what happened.
