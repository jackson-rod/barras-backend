# BAR-56: the plan

Ticket: BAR-56 (S-04), <https://trello.com/c/MrkbTmXq>. Spec: [BAR-53](../specs/BAR-53-pro.md), §3.9, §3.17 and §9 Q5.

What is there: `GetBars` and its four ranges, `KeepBars`, which fills 1,000 bars of each interval, the hours kept for 2 years, and `barras.trend_history`, written every hour and kept 400 days, which no route reads.

## Checked first

Read from Bitstamp's public API on 2026-12-27, 1,000 hours a page:

| Pair | Its first hour (UTC) | Pages of 40 days to it |
| --- | --- | --- |
| BTC/USD | 2011-08-18 12:00 | 141 |
| XRP/USD | 2016-12-16 13:00 | 92 |
| ETH/USD | 2017-08-16 16:00 | 86 |
| SOL/USD | 2022-08-18 12:00 | 40 |

Before that hour the answer is empty. In the 1,000 hours of BTC/USD that end on 2012-06-01 none is missing: the 532 without a trade have the last price and a volume of zero. Bitstamp lists 139 pairs against the dollar; a pair's 2 years of hours are 18 pages.

## Rules

- **R1. What each plan sees.** `day`, `week` and `month` are everyone's. `year`, `all` and `before` need `FULL_HISTORY`, judged before anything is read, else `PLAN_REQUIRED`.
- **R2. `all` is one bar a day** while the instrument's oldest day is at most 1,000 days back, and one a week past that. The answer's `interval` says which. A week starts on Monday in Bogotá and is made of its days on reading, in one statement: the open of the first, the close of the last, the highest, the lowest, the sum of the volumes. The week is an interval of the answer alone: `BarInterval`, which the table, the fill and the pruning use, does not learn it. The week under way is partial, as the day under way is.
- **R3. `before` goes with `month` alone**, a date of Bogotá, `YYYY-MM-DD`: the hours of the 30 days that end where that day starts. With another range, a date after tomorrow or one more than 2 years back it is `VALIDATION_FAILED` on its field; the two that need the clock are judged by the use case. Dates near the 2 years answer the hours that are kept.
- **R4. The fill has a goal for each interval, a date and no longer a count:** the 1,000th minute back, as today; the 2 years of hours that `prune_market_bars` keeps; every day since 2011-08-01, before Bitstamp's first. An empty page ends a pair's fill for that run, and nothing remembers it, so that one wrong empty answer costs an hour and not the history. A pair younger than its goal costs one empty page for each interval in each run.
- **R5. The first fill never delays what is new, and no pair starves another.** The newest bars and the gaps of every pair go first; then the old hours of every pair, then the old days. Pages are written one by one, the newest first, so a run that is cut goes on in the next. A run writes at most a fixed number of old pages. An empty one does not count, so the pairs already whole never use up the limit of the rest. The number comes from the pace of our client and Bitstamp's own limit, and keeps the run well inside its deadline; this plan then says how long the first fill takes.
- **R5b. While the first fill lasts,** `all` answers the days there are, and grows from one run to the next. It may go from days to weeks between two requests; `interval` tells.
- **R6. The days are built from hours,** 40 days a page, as today, since a day is one of Bogotá.
- **R7. `GET /markets/{instrumentId}/trend-history`** takes `range`: `week` or `month`, one point an hour with `rank` and `score`; `year`, one a Bogotá day with its best rank and the score it had then, the highest of them when several hours had that rank. The route declares `FULL_HISTORY`. A missing hour is missing, never invented. It answers a delisted instrument too, and 404 for one that does not exist. It carries `disclaimer`, `INFORMATIONAL_ONLY`, as the trends do (ADR-0022).
- **R8. The reads stay in budget:** each is one statement on an index that is there, at most 1,000 bars or 744 points, under 64 KB compressed. `all` over 15 years of days is measured.

## Tasks

1. The domain: `BarRange` with `all`, the window of `before`, the weeks, the goals of `BarCoverage`, and the limit of R5, measured against the listed pairs.
2. The use cases `GetBars`, `KeepBars` and `GetTrendHistory`, with their ports and fakes.
3. Postgres: the series by week, the coverage, the trend's history; the bound of coverage's count.
4. The routes, `just openapi`, the e2e tests: Lite and Pro on each range, hours of 2 years ago, the two sides of 1,000 days.
5. The job against recorded answers: a fill cut and gone on with, a young pair, the newest bars before the old ones.
6. The documents: markets' README, `markets.md`, the schema, the glossary.
7. One code review and one security audit; `just quality`; the pull request.
