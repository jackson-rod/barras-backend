# BAR-32: Markets, news and indicators

Date: 2026-12-21. Status: approved by the owner on 2026-12-21, with every recommendation of §9.

Ticket: BAR-32 (T-01), <https://trello.com/c/bzshUJYg>. The spec of stage 5 of the [work plan](../backlog/work-plan.md), Trends. It governs the contract of BAR-33 (T-02), BAR-34 (T-03), BAR-36 (T-05), BAR-37 (T-06), BAR-38 (T-07) and BAR-39 (T-08), and of BAR-35 (T-04) should BAR-10 (F-10) end with a licence. BAR-40 to BAR-42, the app's screens, follow it once the stage's designs, D-15 to D-17, are ready. Design: [foundation design](2026-11-15-barras-foundation-design.md) §2, §3, §6.10, §6.11, §6.12 and §14; [schema](../schema/barras-schema.md); [BAR-22 spec](BAR-22-home.md); ADR-0003, ADR-0007, ADR-0010, ADR-0011, ADR-0013, ADR-0014, ADR-0020 to ADR-0022, ADR-0030, ADR-0033, ADR-0035, ADR-0043. It proposes ADR-0048 to ADR-0050 (§8).

**Call** marks a decision of this spec that the owner did not confirm one by one: approving the spec accepts them.

## 1. Intent

Stages 1 to 4 left a person with an account, a Home that values what they hold at the prices they typed, and a side menu. Tendencias, the second tab, has nothing to show: no instrument, price, headline or official figure reaches the app. The design's Tendencias (§2) and its table of plans wait for this stage, and so does the work plan's promise that Home gains market-driven change when Trends lands (work plan, line 97).

This spec settles:

- which sources feed Barras now, which wait, and how a source without a licence stays out of production (ADR-0051);
- the catalog of instruments, and how a symbol is written;
- how a live price travels from Bitstamp to the phone and to Postgres, and which bars are kept, and for how long;
- the routes of Mercados, favourites, news, trends and official figures, with the limits of Lite;
- how Home and the daily capital value an investment linked to an instrument (ADR-0049);
- how a trend is scored, the same for everyone, and never as advice (ADR-0022);
- what the providers' template gains: a websocket feed and an XML document (ADR-0048).

After this stage:

- A person opens Tendencias and sees crypto prices that move as they trade, each with its chart, its latest headlines and a star.
- They see what is trending, marked as informative only, the latest economy headlines, the TRM, inflation, unemployment and the CDT rates of their banks.
- An investment linked to an instrument is worth its quantity at the latest price, on Home and in the daily capital.
- Lite sees 8 trends, 8 headlines and 7 days of bars; Pro sees all of them.
- Each source whose terms are not cleared can be turned off without a release.

## 2. Scope

**In** (backend):

- The `markets` module: the catalog, the quotes, the bars, the favourites and the trends (BAR-33, BAR-34, BAR-36, BAR-38).
- The `news` module: El Espectador's headlines and their tags (BAR-37).
- The `indicators` module gains the official figures, the bank rates and their routes (BAR-39).
- The providers' template gains a websocket feed and an XML document (BAR-34, BAR-37; ADR-0048).
- Valuing a linked investment at its market price, on Home and in the capital snapshots (BAR-33, BAR-36; ADR-0049).
- `barras-ingest` gains Valkey, to publish the ticks and the latest quotes (BAR-34).

**Out:**

- The app's screens: BAR-40 to BAR-42.
- Colombian stock prices: BAR-35, only if BAR-10 ends with a licence. The stocks are in the catalog without a price (§3.3).
- Buda: still a source, its ingestion waits (§3.1, §9 Q2).
- Watchlists and price alerts: BAR-57 (S-05), a Pro feature. History older than a year and the trend history's routes: BAR-56 (S-04), which reads what this stage keeps (§3.6, §3.11).
- The chatbot: the assistant stage. A notification when a price moves: a later stage, on BAR-31's port.
- A limit on each person's requests: BAR-108.
- The legal review of the headlines and of the sources' terms: BAR-10 and the lawyer (design §3).

## 3. Decisions

### 3.1 The sources (ADR-0050, ADR-0051; §9 Q1 to Q4)

ADR-0020 named the sources before any was tried. This stage's spikes tried each one (Sources), and three things change. ADR-0050 supersedes ADR-0020 and restates what stays.

2026-12-21: ADR-0051 supersedes ADR-0050 for crypto. This spec first wrote the feed, the bars and the variables for Binance. 2026-12-22: [BAR-34's plan](../plans/BAR-34-live-quotes-and-bars.md) rewrote them on Bitstamp's terms, after its spike: §1, §3.5 to §3.7, §3.14 to §3.16, §3.23, §4 to §6 and §8 to §11.

| Data | Source | How | Its terms, as read |
| --- | --- | --- | --- |
| Crypto prices, live | Bitstamp's websocket, `wss://ws.bitstamp.net`, its channels `live_trades_<pair>` | one websocket, no key | Bitstamp's API page: commercial use under a signed Data License Agreement; its terms of use did not load |
| Crypto bars | Bitstamp's REST API | GET of JSON, no key | the same |
| Headlines | El Espectador's economy feed, the one of design §3 | GET of RSS | written authorization required |
| TRM | datos.gov.co, `32sa-8pi3`, of the Superintendencia Financiera | unchanged (BAR-21) | CC BY-SA 4.0 (`crates/adapters/providers/src/trm.rs:28-32`) |
| Other currencies | open.er-api.com | unchanged (BAR-21) | unchanged |
| Inflation and unemployment | DANE's series, as the OECD's SDMX API republishes them, `https://sdmx.oecd.org/public/rest/data` | GET of SDMX-JSON, no key | not read: the page of terms did not load (§9 Q4) |
| CDT rates by bank | datos.gov.co, `axk9-g2nh`, of the Superintendencia Financiera | GET of JSON | CC BY-SA 4.0 (§9 Q6) |
| Colombian stocks | the vendor BAR-10 picks, if a licence is bought | end of day | none yet |

What changes:

- **Buda waits** (§9 Q2). Its peso books are thin: BTC-COP traded 0.076 BTC, about 12 million pesos, in the 24 hours before the spike. Its public API documents no bars, and its terms ask for written authorization. Its ingestion becomes a ticket of its own once BAR-10 answers; T-03's card named it.
- **Crypto is priced in dollars, from Bitstamp's dollar pairs** (**Call**; §9 Q3; ADR-0051). Bitstamp lists no pair in pesos, and 114 against the dollar. So an instrument has the currency USD, its pair's, and Home converts it as any dollar amount (ADR-0043). USDT is a crypto like any other, `USDT-USD`, priced from Bitstamp's USDT/USD pair.
- **DANE's figures come from the OECD** (**Call**; §9 Q4). The OECD republishes DANE's monthly series as SDMX-JSON. The spike matched October 2026: unemployment 8.39 against DANE's 8.3937, from the series not seasonally adjusted, which is the figure DANE leads with, and inflation 6.6171 against DANE's 6.62. One GET of JSON takes the place of a parser of XLSX files whose layout changes (design §14, risk 4). Should the OECD stop, an adapter of DANE's files becomes a ticket of its own. The figure is cited "Fuente: DANE, vía OCDE".

**A switch per source** (**Call**). `INGEST_SOURCES` names the sources `barras-ingest` reads, from a fixed set, `bitstamp`, `el_espectador` and `oecd`, or `none`. A source left out starts no feed and no job. Staging reads all three; production reads those whose terms BAR-10 clears, without a release. datos.gov.co and open.er-api.com have no switch: Home needs the rates, and their terms allow it. A route whose data has no source answers empty, never an error: no quote, no headline, no figure.

### 3.2 Two new modules, and how they meet

- `markets`, new (`just new-module markets`): the instruments, their aliases, the quotes, the bars, the favourites and the trends.
- `news`, new: the sources, the headlines and their tags.
- `indicators`, as it is (`crates/modules/indicators`): it gains the series of official figures and the bank rates.

No module depends on another (ADR-0003). Each need across modules is a port of the module that needs it, bridged by the composition root to the other's use case:

| Port, of | Bridged to | In | For |
| --- | --- | --- | --- |
| `HeadlineCounts`, markets | news' `CountTaggedHeadlines` | `apps/ingest` | the news part of a trend's score (§3.11) |
| `LatestHeadlines`, markets | news' `ListHeadlines` | `apps/api` | an instrument's 3 newest headlines (§3.8) |
| `InstrumentAliases`, news | markets' `ListAliases` | `apps/ingest` | tagging the headlines (§3.10) |
| `InstrumentCatalog`, capital | markets' `GetInstrument` | `apps/api` | linking an investment (§3.3) |
| `MarketPrices`, capital | markets' `GetPrices` | `apps/api`, `apps/ingest` | valuing a linked investment (§3.9) |

### 3.3 The catalog (BAR-33)

Curated by hand and written by migrations, never by a seed: every environment needs it (ADR-0030). It is small, so a route reads it whole or by page, and nothing caches it.

- **Crypto:** Bitstamp's dollar pairs, at most 50, so that the gateway's cap of 50 market channels lets an app follow the whole list (ADR-0033). The plan picks them by their volume in dollars over 30 days, leaving out the pairs of a fiat currency, those listed for less than 30 days and the tokens of a meme or of politics (BAR-33 plan R1), the five cryptos of onboarding among them: BTC, ETH, USDT, USDC and SOL (`migrations/20261216233547_create_financial_profiles.sql:20-28`).
- **Stocks:** the shares of the COLCAP, in the catalog without a price: a person records them, valued at the last price they typed (work plan, line 98). BAR-35 prices them, if a licence comes.
- Each instrument has its id, a UUID v7; its symbol (§3.4); its name; its class, `crypto` or `stocks`, the classes of an investment but the bank; its currency, from the currency list; its source and the symbol there, as `btcusd` on Bitstamp, or none for a stock; its onboarding code, one of the financial profile's crypto codes or none; and `delisted_at`. An instrument is never deleted: delisted, it leaves the lists and keeps its favourites and its links.
- **Aliases** match headlines to an instrument (§3.10): words such as `bitcoin` and `btc`, written in lower case without accents. A word that is also a common one, as `sol` or `éxito`, is left out or written as a longer phrase, as `grupo exito` (**Call**).
- **Routes:** `GET /api/v1/instruments` lists the catalog by name, with a cursor and at most 50 a page, filtered by class and by a text in the name or the symbol; `GET /api/v1/instruments/{instrumentId}` reads one. They feed the picker of capital's investment form. No ETag and no 304 (**Call**): the HTTP adapter drops the header today (`crates/adapters/http/src/tests/stack.rs:157`), and a page of the catalog weighs a few kilobytes.
- **Linking an investment.** BAR-33 adds `instrument_id`, nullable, to `barras.investments`, and capital's investment form takes an optional `instrumentId`. A linked investment's class and currency are its instrument's, or the write answers 422 `INSTRUMENT_NOT_LINKABLE`, which also answers an id that no listed instrument has. Capital asks through its port `InstrumentCatalog` (§3.2). A bank investment links to nothing. The BAR-22 spec named the column (`docs/specs/BAR-22-home.md:46`).

### 3.4 Symbols

A symbol names an instrument in a channel, `market:{symbol}`, and on the screen. It is 1 to 32 characters of `A-Z 0-9 . - _`, the gateway's rule (ADR-0033), and unique.

- A crypto: `<base>-<currency>`, as `BTC-USD`, `ETH-USD` and `USDT-USD`.
- A stock: its ticker on the Colombian exchange, as `PFCIBEST`.

### 3.5 Live quotes (BAR-34)

- **One feed.** `bitstamp_market`, a feed of the runner (ADR-0035), holds one websocket to Bitstamp, subscribed to the channel `live_trades_<pair>` of every listed crypto. Bitstamp's websocket has no channel of a ticker or of candles, so each trade moves its instrument's price, and the figures of 24 hours come from `GET /api/v2/ticker/`, which answers every pair at once: read at the start of a run, then every 30 seconds. A pair that trades nothing takes its quote from that ticker, so every listed crypto has one from the start (BAR-34 plan R1 to R3).
- **Each change of a quote** becomes a `MarketQuote` (§3.7), at most one every 250 ms for an instrument, the newest (BAR-34 plan R11). The feed publishes it as a tick (`crates/adapters/redis/src/client.rs:113`) and keeps it as the instrument's latest quote in Valkey for 7 days (`crates/adapters/redis/src/latest_values.rs:27`), so that a person who subscribes gets it first (ADR-0011).
- **Postgres keeps the latest quote too,** in `barras.quotes_latest`, written every 5 seconds in one statement for the instruments that changed. The routes and Home read Postgres, where the quote joins the catalog in one query (ADR-0007); Valkey serves the gateway alone.
- **A quote is in force** for 7 days after its time (**Call**). An older one still shows, with its time, but values nothing (§3.9).
- **The connection.** The feed sends Bitstamp's heartbeat every 10 seconds, which the server answers, since a connection of quiet pairs carries nothing else for minutes. A close, a request to reconnect, 30 seconds without a frame or an error makes the feed connect again within its run, after a wait from 1 second, doubling up to 30 (BAR-34 plan R8). The bars never depend on the connection: they come from REST (§3.6).
- **A source turned off** (§3.1) means no feed: the latest quotes age out of force, and the app shows them with their time.

### 3.6 Bars (BAR-34)

A bar is an interval's open, high, low and close, and the volume traded in it. Three intervals, each kept for the longest range that reads it (§3.8):

| Interval | From | Kept | Rows at 50 instruments |
| --- | --- | --- | --- |
| `1m` | REST, every minute, 10 seconds after it closes | 30 days | 50 × 1,440 × 30 = 2,160,000 |
| `1h` | REST, every hour | 2 years | 50 × 24 × 730 = 876,000 |
| `1d` | built every hour from REST's hours, the Bogotá day | always | 18,250 more a year |

- **One table,** `barras.market_bars`, keyed by instrument, interval and start, not partitioned (**Call**). The design partitioned it by month (design line 418), but a monthly partition is DDL, and `barras_ingest` owns no table and runs none (`infra/staging/sql/roles.sql`): a partition would need a migration a month or a role with more rights. The table holds about 3 million rows, some 400 MB with its key; a daily `DELETE` of the 72,000 rows of 1-minute bars that leave the window is small work for autovacuum. A partition becomes worth it above a hundred instruments or a longer window; then its own ADR.
- **Bogotá days.** Bitstamp's REST takes no time zone, and its bars of a day start at midnight UTC. So a `1d` bar is built from the hours of its Bogotá day, which starts at 05:00 UTC: the first open, the last close, the highest high, the lowest low and the sum of the volumes. The spike built Bitstamp's own bar of a UTC day so, exactly (BAR-34 plan R5).
- **Gaps.** Every minute the feed's run asks REST for the last 3 closed minutes of each pair, so that a request that failed is mended by the next. The hourly job `market_bars` writes the last 3 hours and the last 2 Bogotá days, reads back what is missing by pages of 1,000 with `end`, up to the window's 30 days for the minutes, and gives an instrument with fewer than 1,000 bars of an interval the ones before its oldest. The first fill of the catalog, some 1,080 requests for 40 pairs, is paced at 4 a second at most, of the 400 a second and 10,000 in 10 minutes that Bitstamp allows (BAR-34 plan R4, R6, S8).
- **Upserts by the key,** so a bar written twice, by the feed's run and by the job, is the same row (ADR-0013's idempotence).
- **Pruning.** `prune_market_bars`, daily at 03:30, deletes the 1-minute bars older than 30 days and the hourly ones older than two years.
- Quantities and prices are `numeric(38,18)` (ADR-0008).

### 3.7 The quote

What a person reads of an instrument's price, the same on a route, in a `tick` and in Valkey (**Call**):

| Field | What |
| --- | --- |
| `price` | the last price, a decimal string, in `currency` |
| `currency` | the instrument's |
| `change24h` | the change over 24 hours, in percent, a string with 2 decimals, rounded half away from zero |
| `high24h`, `low24h` | over 24 hours |
| `volume24h` | in the base, such as bitcoins |
| `quoteVolume24h` | in the currency: Bitstamp's volume times its average price weighted by volume, rounded once to 2 decimals |
| `at` | when the source gave it, RFC 3339 in UTC |

- Every number is a decimal string (ADR-0005, ADR-0008), as the source gave it or as computed from it, without trailing zeros.
- The OpenAPI schema is `MarketQuote`, of the HTTP routes. The `tick` event carries the producer's value as its `quote`, which its schema leaves free (`crates/adapters/realtime/src/events.rs:206-211`); this stage documents it as `MarketQuote`, handed to the realtime door with the gateway's schemas, so that the app reads one shape in both places (§3.22). The doc's example, `BTC-COP`, becomes `BTC-USD`.
- A quote out of force (§3.5) still travels, with its `at`; the app greys it.

### 3.8 The routes of Mercados (BAR-36)

Owner's decision: Mercados shows the trends (§3.11); Favoritos holds only what the person starred (§3.12); while that list is empty, the app shows «Las que manejas», the instruments of the person's onboarding cryptos, which it matches by `onboardingCode`, and «Populares», below. Nothing calls them recommended.

- **`GET /api/v1/markets`**: the listed instruments by name, a cursor and 50 a page, filtered by `class` and by `q` in the name or the symbol. Each item is the instrument, its quote or `null`, and its **sparkline**: the closes of its last 24 hourly bars, oldest first, as decimal strings, fewer when fewer exist. One query reads the page, its quotes and its sparklines (ADR-0007).
- **`GET /api/v1/markets/popular`**: the 10 cryptos of most quote volume over 24 hours, the same for everyone, in the shape of the list, with no cursor. A peso pair's volume counts at the TRM in force (ADR-0043).
- **`GET /api/v1/markets/{instrumentId}`**: the instrument, its quote, its trend or `null` (§3.11), `favorite`, whether the person starred it, and its 3 newest headlines (§3.10), through markets' port `LatestHeadlines`. A delisted instrument answers, with its `delistedAt`. Each source shown carries its attribution (ADR-0012).
- **`GET /api/v1/markets/{instrumentId}/bars?range=`**, the chart:

| `range` | Interval | Points at most | Gzipped, measured | Plan |
| --- | --- | --- | --- | --- |
| `day` | 1 minute | 1,440 | 34.7 KB | Lite and Pro |
| `week` | 1 hour | 168 | 4.8 KB | Lite and Pro |
| `month` | 1 hour | 720 | 20.1 KB | Pro |
| `year` | 1 day | 366 | smaller | Pro |

  - Each point is `startsAt`, `open`, `high`, `low`, `close` and `volume`. The answer carries the instrument's currency and the interval.
  - **One answer, no cursor** (**Call**). ADR-0007 pages lists of records a person scrolls through, 50 at a time. A chart's series is one value, bounded by its range, and drawn whole: paged, the app would have to ask 29 times for one day. The largest answer stays under the 64 KB budget (ADR-0014), which a test of the plan holds at the catalog's busiest instrument.
  - **Lite's 7 days** (design §4: "Lite sees the last 7 days of bars") are the ranges `day` and `week`. `month` and `year` need the feature `FULL_HISTORY` (`crates/kernel/src/entitlements.rs:62`): without it the route answers 403 `PLAN_REQUIRED` (**Call**). The route is one, open to both plans, so its access names no feature; its own codes list `PLAN_REQUIRED`, and the use case decides with `Entitlements::allows` (`crates/kernel/src/entitlements.rs:103`) at its clock's time, from the principal the guard verified (`crates/kernel/src/auth.rs:62`). The code and the status are the bearer guard's (`crates/kernel/src/access.rs:68`), so the app's paywall answers it as it answers any route's.
- **No ETag** on these routes either (§3.3): a quote changes every second.

### 3.9 Valuing an investment at its market price (BAR-33, BAR-36; ADR-0049)

Until now an investment is worth what its movements stored: its value, `quantity × last price` rounded, kept so that the dashboard and the snapshots read one figure (BAR-22 spec §3.7, lines 141-142). That spec left this stage to revisit it once a market quote moves the value without a write. ADR-0049 does so:

- **On Home and in capital's routes,** a linked investment whose instrument has a quote in force (§3.5) is worth its quantity at the quote's price, in the instrument's currency, which is the investment's (§3.3); Home then converts it as any amount (ADR-0043), and the product is rounded once, with `round_money`, at the end. Without a quote in force it keeps its stored value. Each holding says which: `valuedBy`, `market` or `entered`, and `quoteAt` for a market one.
- **One more batch.** Capital's port `MarketPrices` takes the instruments of the holdings read and answers, in one query through markets' `GetPrices` (§3.2), each one's price in force and its closes on the baseline days. Home's capital read runs first, then this batch beside the rates' read: one request still, with one more explicit batch (ADR-0014; BAR-22 spec §3.11, line 228). The load test holds the budget with it (below).
- **Nothing is written.** The stored last price and value stay as the movements set them, the fallback; a market price never becomes a movement or a price update.
- **The change of a linked investment** (BAR-22 spec §3.10, line 175) compares the market price now with the instrument's close of the baseline day, from its hourly bars, kept two years (§3.6), or with its unit price there when the instrument has no close that day.
- **The capital of a day** (`capital_snapshots`, BAR-22 spec §3.9) values a linked investment at its instrument's close of that Bogotá day, from its 1-minute bars, or at its stored value when there is none. The close of a day is that of the last bar of the 7 days that end with it (ADR-0049; decided by the owner on 2026-12-22, BAR-36 plan R11). The job asks `MarketPrices` for the day's closes first, through a bridge in `apps/ingest`, and hands them to its batch statement as arrays, so each batch stays one statement. A day already written stays as it is.
- `just load-dashboard` links part of its people's investments to instruments with quotes and bars, so that the budget is held with the batch in it.

### 3.10 Headlines (BAR-37)

- **The job** `news_el_espectador`, every 5 minutes, reads the economy feed with one GET (design §3, line 68) and keeps each item's title, link, date and section, never its description or its text (ADR-0021). The section is the first segment of the link's path, as `economia`.
- **What it refuses:** a link that is not `https` on El Espectador's host, a title empty, over 300 characters once trimmed, or holding a control character, and a date that does not parse. Each is left out and counted in the run's log at `warn`, by code, never by text.
- **The XML** is read as a stream (ADR-0048): the parser skips the elements it does not keep, `content:encoded` among them, so the text of an article never enters memory as a value, and never a table.
- **One row per link,** unique: a headline seen again changes nothing.
- **Kept:** every headline, with no pruning (**Call**): some 50 a day, a few megabytes a year. Pro reads them all.
- **Tags.** A new headline is tagged with every instrument one of whose aliases (§3.3) its title holds as a whole word: compared in lower case, with the accents of Spanish folded by a fixed table, so the module takes no new crate. News reads the aliases through its port `InstrumentAliases` (§3.2). An alias added later tags only the headlines that come after it (**Call**).
- **`GET /api/v1/news?instrumentId=&cursor=`**: the newest first, of every source or of one instrument. Each item is its id, `title`, `link`, `publishedAt`, `section`, `source` and `instrumentIds`, the instruments it is tagged with, which the app shows as the assets it touches (§9 Q10); the answer carries each source's attribution: its name, "Fuente: El Espectador", and its link.
  - Lite gets the 8 newest and `more`, true when there are others, with no cursor; a Lite request that sends a cursor answers 403 `PLAN_REQUIRED`. Pro, with `ALL_NEWS`, gets pages of 50 with a cursor (design §4; ADR-0021).
- 2026-12-23: [BAR-37's plan](../plans/BAR-37-news.md) refined this. A headline dated more than 5 minutes ahead is left out too (R4). A run whose every item is refused fails, `NEWS_FEED_FAILED` (R5). `CountTaggedHeadlines` and `HeadlineCounts` (§3.2) come with BAR-38, their one caller (R2).
- 2026-12-23: a run reads at most the first 200 items of the feed, and logs how many it left unread ([BAR-38 plan](../plans/BAR-38-trends.md) R14).
- **The app opens the link** in the browser: Barras never shows an article (ADR-0021).
### 3.11 Trends (BAR-38; ADR-0022)

What the plans call suggestions (design §4) are the trends: the instruments ranked by how much is happening to them, the same list for everyone, informative only. The design names the three signals, the move, the volume and the news (design §4, line 100); the weights and thresholds below are this spec's (**Call**; §9 Q5).

- **The job** `trend_scores`, every minute (ADR-0013), scores every instrument with a quote in force. Stocks without a price are not scored.
- **The signals,** each over the last 24 hours:
  - **move:** the absolute value of `change24h`;
  - **volume surge:** the quote volume of 24 hours against the average daily one of the 30 days before, from the `1d` bars (§3.6); 1 when there are fewer than 7 such days;
  - **news:** the headlines tagged with the instrument (§3.10), counted through markets' port `HeadlineCounts` (§3.2).
- **The score:** each signal becomes its percentile rank among the instruments scored, the share of the others whose value is lower, ties counting half, from 0 to 1; then `score = 100 × (0.4 × move + 0.4 × surge + 0.2 × news)`, rounded half away from zero to a whole number. A lone instrument scores 50. The order is the score, then the quote volume in dollars, then the symbol.
- **The reasons,** codes the app words: `PRICE_UP` or `PRICE_DOWN` when the move reaches 5%, `VOLUME_SURGE` when the surge reaches 2, `IN_THE_NEWS` with one headline or more.
- **A pure function** of markets' domain, `trend::score`, takes the signals and answers the ranked list; the job reads, calls it and writes. It reads no table of a person, so no trend can depend on who reads it (ADR-0022). A criterion benchmark holds it at the catalog's size and at ten times it.
- **Stored** in `barras.trends`, one row per instrument scored, replaced whole by each run in one transaction. The run of each hour's first minute also writes the hour's rank and score to `barras.trend_history`, keyed by instrument and hour, kept 400 days by `prune_market_bars` (§3.6), for Pro's trend history (BAR-56).
- **`GET /api/v1/trends`**: the ranked list, each item the instrument, its quote, its sparkline (§3.8), `score`, `rank` and `reasons`; the answer carries `computedAt` and `disclaimer`, the code `INFORMATIONAL_ONLY`, by which the app shows "informativo, no constituye asesoría" (design §3, line 67). Lite gets the top 8 and `more`; Pro, with `ALL_SUGGESTIONS`, every instrument scored, at most 50, the catalog's crypto cap, with no cursor. When BAR-35 scores stocks too, it revisits the 50.
- **The `trends` channel** (ADR-0011): when a run changes the top 8's order, the job publishes the new top 8, each `instrumentId`, `symbol`, `score` and `rank`, with `computedAt`, through Valkey (`crates/adapters/redis/src/client.rs:118`). The app refetches for more.
- Neither the list nor the chatbot ever says to buy or sell (ADR-0022). No reason is a call to act; each names what happened.
- 2026-12-23: [BAR-38's plan](../plans/BAR-38-trends.md) refined this. The surge compares volumes in the base, not the quote volume, since a bar keeps no other (R1). Its 30 days are the Bogotá days from 31 to 2 days before the run's (R2). The hour's ranking is that of the first run of the hour that ends well, not only of its first minute (R6).
- 2026-12-23: the review of BAR-38 changed two rules more ([plan](../plans/BAR-38-trends.md) R12). Only an instrument whose quote is less than 24 hours old is scored, not every one with a quote in force, since each signal is over the last 24 hours. And a ranking 24 hours old or older counts as none: the list is empty, with `computedAt` `null`, and a page's `trend` is `null`.
- 2026-12-23: the top 8 is also published by a process's first run, and again by the next run after a publish that failed, whether or not the order changed (R7).

### 3.12 Favourites (BAR-36)

- A person stars an instrument, and Favoritos lists the starred ones, newest first, in the shape of the markets list (§3.8). Both plans.
- **At most 50** (**Call**), as the active accounts and investments are (BAR-22 spec, lines 95 and 108), so the list has no cursor; the 51st answers 409 `FAVORITE_LIMIT_REACHED`. The count and the insert run in one transaction under a lock of the person's own, `pg_advisory_xact_lock` in a namespace of favourites, as capital's creates count theirs (`crates/adapters/postgres/src/person_lock.rs:31-46`), so two stars at once never pass 50.
- **`GET /api/v1/me/favorites`**, **`PUT /api/v1/me/favorites/{instrumentId}`** and **`DELETE /api/v1/me/favorites/{instrumentId}`**. `PUT` and `DELETE` answer 200 with `data: null` and are idempotent: starring a starred one or removing one not starred changes nothing and answers the same (ADR-0029). `PUT` of an id no listed instrument has answers 404 `INSTRUMENT_NOT_FOUND`. A delisted instrument stays in the list until removed.
- The rows go with the person's account, by cascade, as every row of a person does since BAR-112 (`migrations/20261221000911_cascade_a_person_s_rows.sql`).

### 3.13 Official figures and bank rates (BAR-39)

**Series** (**Call**): two, each monthly, in percent, from the OECD's republication of DANE (§3.1):

| Code | What | SDMX key |
| --- | --- | --- |
| `inflation` | the IPC's change over 12 months | `OECD.SDD.TPS,DSD_PRICES@DF_PRICES_ALL,1.0/COL.M.N.CPI.PA._T.N.GY` |
| `unemployment` | the national rate, not seasonally adjusted | `OECD.SDD.TPS,DSD_LFS@DF_IALFS_UNE_M,1.0/COL..._Z.N._T.Y_GE15..M` |

- The series are reference data, written by a migration with their code, unit and source, and their codes live in indicators' code (ADR-0030).
- **The job** `indicators_oecd`, daily at 08:00, reads each series' last 24 months as SDMX-JSON and upserts each month by series and period. A period that does not parse is left out and logged at `warn` by code, as the TRM's are (ADR-0043). A month already stored and published again with another value is updated: DANE revises.

**Bank rates** (**Call**): the CDT rates of the banks in the kernel's institutions (`crates/kernel/src/institution.rs`), from `axk9-g2nh`:

- **The job** `bank_rates`, daily at 07:00, reads the dataset's latest cut, the rows of CDT by term, and maps each entity, by its type and code, to an institution: Bancolombia is entity 7 of type 1, Davivienda 39 of type 1, Nu 128 of type 4, as the spike read them; the plan pins the rest. An entity outside the list is left out. Each rate is stored by institution, product, term and cut, as the dataset gives it, an effective annual percent.
- Savings rates join if the dataset carries them per entity (§10).
- Cuts are kept 400 days, by `prune_market_bars`.

**Routes:**

- **`GET /api/v1/indicators`**: each series' latest and previous month, the TRM in force with its day (indicators' `GetRatesInForce`, BAR-21), and each source's attribution: "Fuente: DANE, vía OCDE", and the TRM's as BAR-21 wrote it (`crates/adapters/providers/src/trm.rs:28-32`).
- **`GET /api/v1/indicators/observations?series=&cursor=`**: one series' months, newest first, 50 a page. `series` is one of the codes, else 422 `VALIDATION_FAILED`: a code is no id, so it is read from the query, not the path (CLAUDE.md, Contract with the app: a path's ids are UUIDs).
- **`GET /api/v1/bank-rates`**: the latest cut of each bank, by institution, each with its terms and rates and the cut's day, with the Superintendencia Financiera's attribution and its licence (§9 Q6). At most one entry per institution of the kernel's list, so no cursor.
- **What Lite reads** (**Call**; §9 Q7): the latest figures and each series' last 12 months; the observations route answers them with `more`, and a cursor needs `FULL_HISTORY`, else 403 `PLAN_REQUIRED`, since the owner's wireframe makes the full history of the figures Pro. The bank rates are the latest cut, for everyone.
- A series with no month stored is read back to January 2010 on its first run, so that the full history holds years (**Call**).
- 2026-12-23: [BAR-39's plan](../plans/BAR-39-official-figures.md) refined this section. A value is read from the number's text and rounded to 2 decimals (R2b). Savings rates join, those of the money already there, not an offer (R5). A CDT's term is read from its account's number, never its label, and the account 40, whose label is another's, is left out (R6). A term is stored as its shortest and its longest day (R7). The latest cut is each bank's own, for each product, one more than 30 days old is not shown, and a rate of 0 is left out (R10). The job `indicators_oecd` reads the whole history since January 2010 on every run, not the last 24 months (R3), and `bank_rates` the cuts of the last 10 days, not the latest alone (R9).

### 3.14 Valkey in barras-ingest (BAR-34)

- `barras-ingest` takes the Valkey adapter to publish ticks and trends and to keep the latest quotes, at `INGEST_VALKEY_URL`, by the rule and as a `Secret` like `API_VALKEY_URL` (ADR-0032, ADR-0036).
- Markets declares the port `QuotePublisher`: publish a tick, keep a latest quote, publish the trends. `apps/ingest` bridges it to the Valkey adapter, call for call (CLAUDE.md, Ports and wiring).
- Its internal `GET /health` gains an optional probe, `valkey`: without Valkey it answers `degraded`, and the jobs go on. A publish that fails loses that tick or that event, which only delays freshness (ADR-0011); the feed still writes Postgres, and logs the failure at `warn` at most once a minute, with its code.
- 2026-12-22: BAR-34 writes nothing of staging's infrastructure, since BAR-105 replaces it (ADR-0052). Of BAR-34 and BAR-105's code, the one that merges second adds the variables of §5 to the new files of staging.

### 3.15 The providers template gains a stream and XML (BAR-34, BAR-37; ADR-0048)

The template of `barras-adapter-providers` has one shape for a source, a GET of a JSON document (`crates/adapters/providers/src/client.rs:129`), and one for email. This stage adds two, under the same rules: a timeout, retries with backoff and jitter, typed errors, the source's attribution, and a contract test against a recording (ADR-0012, ADR-0035).

**A stream: `StreamClient`, for Bitstamp's websocket.**

- tokio-tungstenite's client over the template's TLS, rustls on `ring` with the system's roots (`crates/adapters/providers/src/client.rs:250-259`), without its own TLS features, so that no second TLS stack or crypto provider is built (ADR-0039). Only a `wss` URL, or `ws` on a loopback host, as a recorded stream's, is opened; any other is `PROVIDER_INSECURE_ORIGIN`, before a connection, and a provider refuses such a base URL when built.
- **TLS 1.2 joins.** `ws.bitstamp.net` answered TLS 1.2 alone in BAR-34's spike, and the root `Cargo.toml` does not ask for rustls's `tls12` feature: it is on only because sqlx, reqwest and lettre turn it on. ADR-0048 asks for it by name, for every rustls client, HTTP, Postgres and Valkey included: rustls's 1.2 offers only forward-secret AEAD suites, and every client still prefers 1.3.
- A connect timeout of 2 seconds and 10 for the handshake. A message or a frame over 64 KiB ends the connection, `PROVIDER_UNEXPECTED_RESPONSE`; the largest trade frame of the spike weighed 297 bytes. The stream answers the server's pings, and ends after 30 seconds without a frame, `PROVIDER_TIMEOUT`; the provider keeps a quiet connection alive with its source's heartbeat (§3.5).
- A connection that fails or ends is the feed's to make again (§3.5), after full jitter from 1 second, doubling to 30. Each attempt counts in `provider_requests_total`, by outcome, as a GET's does.
- `deny.toml` adds `barras-adapter-providers` to the wrappers of `tokio-tungstenite` (`deny.toml:146`), so that only it, the realtime adapter and the testkit open a websocket. tokio-tungstenite joins the third-party crates of `[traversal-excludes]` in `.config/hakari.toml`, as `axum` and `hyper` do, so that the generated crate never becomes one of its wrappers.
- **Its contract test** runs it against the testkit's new `RecordedStream`: a websocket server on `127.0.0.1` that plays a recording's frames in order, as `RecordedSource` plays exchanges, with its `origin`, and that can drop the connection or go silent where the recording says, so that the reconnection and the silence are tested. The recording is captured by hand and scrubbed.

**Bytes and XML, for the news feed.**

- `ProviderClient::get_bytes`: a GET whose body is handed over whole, under its provider's own cap, set through `ClientSettings`: 2 MiB for El Espectador, whose feed weighed about 240 KB in the spike.
- quick-xml 0.43 (MIT) reads it as a stream, in the news provider, so that an item's `content:encoded`, the article's text, is skipped without being kept (ADR-0021). A document that is not XML, or has no `channel`, is `PROVIDER_UNEXPECTED_RESPONSE`.
- 2026-12-23: there is no `get_bytes`. `ProviderClient::get` reads the body under the provider's cap with the provider's own decoder, so that a document refused counts as `PROVIDER_UNEXPECTED_RESPONSE` ([BAR-37 plan](../plans/BAR-37-news.md) R1).
- The OECD's SDMX-JSON and datos.gov.co's rates stay on `get_json`.
- 2026-12-23: neither provider of BAR-39 is on `get_json`. The OECD's figures and datos.gov.co's bank rates are each read with `ProviderClient::get` and a decoder of the provider's own, at most 1 MiB ([BAR-39 plan](../plans/BAR-39-official-figures.md) R13).

### 3.16 The jobs

Each in `barras-ingest`, under the runner (ADR-0013, ADR-0035), whose list grows by these:

| Job | Kind | When (Bogotá) | Source switch | What it does |
| --- | --- | --- | --- | --- |
| `bitstamp_market` | feed | always | `bitstamp` | the live quotes and the 1-minute bars (§3.5, §3.6) |
| `market_bars` | job | every hour | `bitstamp` | fills the bars' gaps from REST, and the hourly and daily bars (§3.6) |
| `prune_market_bars` | job | daily, 03:30 | none | deletes the bars, the trend history and the bank rates past their keeping (§3.6, §3.11, §3.13) |
| `trend_scores` | job | every minute | none | scores and ranks (§3.11); scores nothing without quotes in force |
| `news_el_espectador` | job | every 5 minutes | `el_espectador` | reads the headlines and tags them (§3.10) |
| `indicators_oecd` | job | daily, 08:00 | `oecd` | the official figures (§3.13) |
| `bank_rates` | job | daily, 07:00 | none, as the TRM's | the CDT rates (§3.13) |

- Every job retries by `RetryPolicy::STANDARD` and has `STANDARD_DEADLINE`, unless said here: `trend_scores` has a deadline of 50 seconds, inside its minute, and no retry, since the next minute is its retry; `news_el_espectador` has a deadline of 1 minute.
- Each writes with upserts by natural keys, so a run done twice is harmless (CLAUDE.md, Every outside system is a port).
- A job whose source is switched off is not registered, so it has no runs and no metrics (§3.1).

### 3.17 What Lite sees

The design's plans table (design §4, lines 111-123), as this spec reads it:

| Where | Lite | Pro, with its feature |
| --- | --- | --- |
| Trends (`GET /api/v1/trends`) | the top 8, and `more` | every instrument scored, `ALL_SUGGESTIONS` |
| Headlines (`GET /api/v1/news`) | the newest 8, and `more` | every page, `ALL_NEWS` |
| Bars (`GET …/bars`) | `day` and `week` | `month` and `year` too, `FULL_HISTORY` |
| The 3 headlines of an instrument | yes | yes |
| A series' months (`GET /api/v1/indicators/observations`) | the last 12, and `more` | every page, `FULL_HISTORY` |
| Markets, the catalog, favourites, the latest figures, bank rates | yes | yes |

- A limit is decided per route by the token's entitlements as the bearer guard read them, which the guard verified and `SignedIn` hands over (`crates/kernel/src/auth.rs:62`), judged with `Entitlements::allows` (`crates/kernel/src/entitlements.rs:103`) at the use case's clock. No route reads the database to decide a plan (ADR-0010).
- A route that cuts the list answers 200 with `more: true` and never names the plan; the app words the upsell. Only a request for what the plan lacks, a bar range, a news cursor or a series' cursor, answers 403 `PLAN_REQUIRED` (`crates/kernel/src/access.rs:68`), which those three routes list among their codes, since their access names no feature: Lite reaches the route.
- 2026-12-23: two limits this section did not say. The `trend` of an instrument's page follows the list's: on Lite it is `null` for one ranked past the 8 first ([BAR-38 plan](../plans/BAR-38-trends.md) R13). And `GET /api/v1/news` with `instrumentId` gives Lite the 8 newest headlines of that instrument, with `more`, as BAR-37 built it.

### 3.18 Permissions

Four new permissions in the kernel's catalog, each granted to `trader` by `Role::permissions`, with the migration of their rows, as settings' and capital's were (`migrations/20261216221029_grant_settings_permissions.sql`, `migrations/20261218060100_grant_capital_permissions.sql`), and `int_permissions` keeping the tables and the code equal:

| Permission | What it lets |
| --- | --- |
| `markets:read` | the catalog, Mercados, the bars, the trends, one's favourites |
| `markets:write` | starring and unstarring |
| `news:read` | the headlines |
| `indicators:read` | the official figures and the bank rates |

### 3.19 The routes

Each is added with `ApiRouter::route`, its access and its own codes, beside the nine common ones (CLAUDE.md, Contract with the app). Every one is signed in, so each also lists `UNAUTHENTICATED`, `TOKEN_EXPIRED` and `PERMISSION_DENIED`, which `route` adds.

| Route | Access | Answers | Its own codes |
| --- | --- | --- | --- |
| `GET /api/v1/instruments` | `markets:read` | a page of the catalog (§3.3) | `VALIDATION_FAILED`, `MARKETS_UNAVAILABLE` |
| `GET /api/v1/instruments/{instrumentId}` | `markets:read` | one instrument | `INSTRUMENT_NOT_FOUND`, `MARKETS_UNAVAILABLE` |
| `GET /api/v1/markets` | `markets:read` | a page of Mercados (§3.8) | `VALIDATION_FAILED`, `MARKETS_UNAVAILABLE` |
| `GET /api/v1/markets/popular` | `markets:read` | the 10 most traded | `MARKETS_UNAVAILABLE` |
| `GET /api/v1/markets/{instrumentId}` | `markets:read` | one instrument's page | `INSTRUMENT_NOT_FOUND`, `MARKETS_UNAVAILABLE` |
| `GET /api/v1/markets/{instrumentId}/bars` | `markets:read` | a chart's series | `VALIDATION_FAILED`, `INSTRUMENT_NOT_FOUND`, `PLAN_REQUIRED`, `MARKETS_UNAVAILABLE` |
| `GET /api/v1/trends` | `markets:read` | the ranked trends (§3.11) | `MARKETS_UNAVAILABLE` |
| `GET /api/v1/me/favorites` | `markets:read` | the person's favourites (§3.12) | `MARKETS_UNAVAILABLE` |
| `PUT /api/v1/me/favorites/{instrumentId}` | `markets:write` | `null` | `INSTRUMENT_NOT_FOUND`, `FAVORITE_LIMIT_REACHED`, `MARKETS_UNAVAILABLE` |
| `DELETE /api/v1/me/favorites/{instrumentId}` | `markets:write` | `null` | `MARKETS_UNAVAILABLE` |
| `GET /api/v1/news` | `news:read` | a page of headlines (§3.10) | `VALIDATION_FAILED`, `PLAN_REQUIRED`, `NEWS_UNAVAILABLE` |
| `GET /api/v1/indicators` | `indicators:read` | the figures (§3.13) | `INDICATORS_UNAVAILABLE` |
| `GET /api/v1/indicators/observations` | `indicators:read` | a page of one series | `VALIDATION_FAILED`, `PLAN_REQUIRED`, `INDICATORS_UNAVAILABLE` |
| `GET /api/v1/bank-rates` | `indicators:read` | the CDT rates by bank | `INDICATORS_UNAVAILABLE` |

- Capital's create and update of an investment take `instrumentId` and list `INSTRUMENT_NOT_LINKABLE` (§3.3); its holdings and the dashboard carry `valuedBy` and `quoteAt` (§3.9).
- `GET /api/v1/news` with `instrumentId` of no instrument answers an empty list, not a 404: a filter that matches nothing.
- Each `*_UNAVAILABLE` is a 503, documented on its route, since it is no common code at its status (CLAUDE.md, Contract with the app).

### 3.20 The error codes

| Code | Status | Module | When |
| --- | --- | --- | --- |
| `INSTRUMENT_NOT_FOUND` | 404 | markets | no listed instrument has the id |
| `FAVORITE_LIMIT_REACHED` | 409 | markets | a 51st favourite (§3.12) |
| `MARKETS_UNAVAILABLE` | 503 | markets | its store did not answer |
| `NEWS_UNAVAILABLE` | 503 | news | its store did not answer |
| `INDICATORS_UNAVAILABLE` | 503 | indicators | its store did not answer; the code exists (`crates/modules/indicators/src/domain/errors.rs`), and now reaches routes |
| `INSTRUMENT_NOT_LINKABLE` | 422 | capital | an investment's `instrumentId` of no instrument, or of one whose class or currency is not the investment's (§3.3) |
| `PLAN_REQUIRED` | 403 | the kernel's | a bar range, a news cursor or a series' cursor the plan lacks (§3.17) |

- Each new code joins its module's error enum with its `ErrorKind` (ADR-0006), and `docs/glossary.md` names none, since codes are not terms.
- The jobs' failures are `JobError` codes, not routes': `MARKET_FEED_FAILED`, `MARKET_BARS_FAILED`, `TREND_SCORES_FAILED`, `NEWS_FEED_FAILED`, `INDICATORS_FAILED` and `BANK_RATES_FAILED`, and the template's `ProviderError` codes in their logs.

### 3.21 The tables

All in the schema `barras`, by migrations (ADR-0007); markets', news' and indicators' rows are reference or ingested data, of no person, but `favorites`.

| Table | Owner | Columns | Key and indexes |
| --- | --- | --- | --- |
| `instruments` | markets | `id` uuid, `symbol` text, `name` text, `class` text (`crypto` or `stocks`, CHECK), `currency` text references `currencies`, `source` text, `source_symbol` text, `onboarding_code` text null, `listed_at`, `delisted_at` null | PK `id`; unique `symbol`; unique `(source, source_symbol)` |
| `instrument_aliases` | markets | `instrument_id`, `alias` text | PK `(instrument_id, alias)`; index `alias` |
| `quotes_latest` | markets | `instrument_id` PK, `price`, `change_24h`, `high_24h`, `low_24h`, `volume_24h`, `quote_volume_24h` numeric(38,18), `at` | PK `instrument_id` |
| `market_bars` | markets | `instrument_id`, `interval` text (`1m`, `1h`, `1d`, CHECK), `starts_at`, `open`, `high`, `low`, `close`, `volume` numeric(38,18) | PK `(instrument_id, interval, starts_at)` |
| `trends` | markets | `instrument_id` PK, `score` smallint, `rank` smallint, `reasons` text[], `computed_at` | PK `instrument_id`; unique `rank` |
| `trend_history` | markets | `instrument_id`, `hour` timestamptz, `score`, `rank` | PK `(instrument_id, hour)` |
| `favorites` | markets | `user_id` references `users` ON DELETE CASCADE, `instrument_id`, `created_at` | PK `(user_id, instrument_id)`; index `(user_id, created_at DESC)` |
| `headlines` | news | `id` uuid, `source` text, `title` text, `link` text, `section` text null, `published_at`, `fetched_at` | PK `id`; unique `link`; index `(published_at DESC, id DESC)` |
| `headline_instruments` | news | `headline_id`, `instrument_id` uuid, with no foreign key to markets' table | PK `(headline_id, instrument_id)`; index `(instrument_id, headline_id)` |
| `indicator_series` | indicators | `code` text PK, `unit` text, `source` text | PK `code` |
| `indicator_observations` | indicators | `series_code`, `period` date (the month's first day), `value` numeric(12,4), `fetched_at` | PK `(series_code, period)` |
| `bank_rates` | indicators | `institution` text, `product` text, `term_days` integer null, `term_label` text, `rate` numeric(8,4), `cut_date` date | PK `(institution, product, term_label, cut_date)` |
| `investments` | capital | gains `instrument_id` uuid null, with no foreign key | index `instrument_id` where not null |

- No table of one module has a foreign key to another's: a module owns its tables, and a key would tie two modules' migrations (ADR-0003). A link to an instrument that is delisted stays valid, since an instrument is never deleted (§3.3).
- `favorites` keys the person, so its rows go with them, by cascade, as every person's rows (BAR-112). `infra/staging/sql/roles.sql` takes from `barras_ingest` its rights on it, as on the refresh tokens and the passkeys (`infra/staging/sql/roles.sql:63-71`), since no job reads it.
- A percent is `numeric` too, never a float (ADR-0008).
- 2026-12-23: `bank_rates` has `min_days` smallint and `max_days` smallint null in place of `term_days` and `term_label`, and its key is `(institution, product, cut_date, min_days)`; savings have 0 and null ([BAR-39 plan](../plans/BAR-39-official-figures.md) R7).
- News' tables are `headlines` and `headline_instruments` (**Call**), where the design named `news_sources`, `news_articles` and `news_article_instruments` (design §8, line 419): Barras keeps a headline, never an article (ADR-0021), and one source needs no table; a second one adds it.

### 3.22 Realtime

- **Ticks** go on `market:{symbol}`, as the gateway has served them since BAR-5: `tick`'s data is `{ symbol, quote }`, and `quote`, free today (`crates/adapters/realtime/src/events.rs:206-211`), is documented as §3.7's `MarketQuote`. The gateway still passes the value as the producer wrote it: the feed writes that shape, and a test of the feed holds it against the schema. A symbol is §3.4's, which is the gateway's rule already.
- The gateway still answers `UNKNOWN_CHANNEL` to a symbol without a latest quote, and the feed keeps one for 7 days (§3.5), so an instrument whose source is off cannot be subscribed: the app shows its price from `GET /api/v1/markets/{instrumentId}`.
- **Trends** go on `trends`: `trend`'s data is the producer's value as given (`crates/adapters/realtime/src/events.rs:248-259`), which this stage fixes as §3.11's top 8, and documents with a schema of its own, `TrendsTop`.
- Nothing new is replayed: ticks and trends never are (ADR-0011, ADR-0033).

### 3.23 Performance

- Every route here is a read of at most two statements, or a write of one transaction, under the budgets of ADR-0014: p95 ≤ 150 ms for a read, ≤ 200 ms for a write. Each list is at most 50 items and its own query (ADR-0007). A sparkline is read in the list's statement, never per row.
- **The bars' answers** are under 35 KB gzipped at their largest (§3.8), under the 64 KB budget.
- **Home** gains one batch, §3.9's, which the nightly load test holds at its p95 ≤ 80 ms and p99 ≤ 200 ms.
- **The feed's writes**: one statement every 5 seconds for the quotes that changed, and one a minute for the bars, 150 rows at the catalog's cap of 50 cryptos. A criterion benchmark holds the parsing of a burst of 1,000 trade frames, the path every tick takes.
- **Ticks** keep ADR-0014's budget, source to phone p95 ≤ 1 s: the feed publishes each within 250 ms of its trade (§3.5), before it writes Postgres.

## 4. Changes by crate

| Crate | Change |
| --- | --- |
| `crates/kernel` | The four permissions of §3.18, granted to `trader` |
| `crates/modules/markets` | New, from `just new-module markets` (BAR-33). The instrument, the symbol, the alias, the quote, the bar and its intervals and ranges, the favourite, `trend::score`; the ports `InstrumentStore`, `QuoteStore`, `BarStore`, `TrendStore`, `FavoriteStore`, `MarketSource`, `QuotePublisher`, `HeadlineCounts` and `LatestHeadlines`; the use cases of §3.3 to §3.12; `MarketsError` |
| `crates/modules/news` | New, from `just new-module news` (BAR-37). The headline and its rules, the tagging; the ports `HeadlineStore`, `HeadlineSource` and `InstrumentAliases`; `RecordHeadlines`, `ListHeadlines`, `CountTaggedHeadlines`; `NewsError` |
| `crates/modules/indicators` | BAR-39: the series and their observations, the bank rates, their stores and sources, the use cases of §3.13; `IndicatorsError` gains what its routes answer |
| `crates/modules/capital` | BAR-33: an investment's `instrumentId` and `INSTRUMENT_NOT_LINKABLE`; the port `InstrumentCatalog`. BAR-36: the port `MarketPrices`, the valuing of §3.9 in `GetDashboard`, the holdings and `RecordSnapshots` |
| `crates/adapters/postgres` | The migrations of §3.21 and of the permissions; the repositories of markets, news and the new indicators' stores, and their mappers; capital's statements that read the instrument and the prices |
| `crates/adapters/providers` | `StreamClient` and `get_bytes` (§3.15); the providers `bitstamp_stream`, `bitstamp_rest`, `el_espectador`, `oecd` and `bank_rates`, each with its `Attribution` and its contract tests |
| `crates/adapters/redis` | Nothing new: `publish_tick`, `publish_trend` and `set_quote` exist (`crates/adapters/redis/src/client.rs:113-118`, `crates/adapters/redis/src/latest_values.rs:27`) |
| `crates/adapters/realtime` | The schemas `MarketQuote` and `TrendsTop` in `x-realtime` (§3.22) |
| `crates/adapters/http` | `crates/adapters/http/src/markets/`, `news/` and `indicators/`, with `routes.rs` and a DTO per action; capital's DTOs gain `instrumentId`, `valuedBy` and `quoteAt` |
| `crates/testkit` | `RecordedStream` (§3.15) |
| `apps/api` | The wiring of markets, news and indicators' new use cases, offline ones included; the bridges `LatestHeadlines`, `InstrumentCatalog` and `MarketPrices` (§3.2); the load test links investments (§3.9) |
| `apps/ingest` | The jobs of §3.16, gated by `INGEST_SOURCES`; Valkey and its probe (§3.14); the bridges `HeadlineCounts`, `InstrumentAliases`, `QuotePublisher` and `MarketPrices` |
| `Cargo.toml`, `deny.toml`, `.config/hakari.toml` | rustls's `tls12`, tokio-tungstenite in the providers adapter and quick-xml (§3.15) |
| `infra/staging/sql/roles.sql` | `favorites` revoked from `barras_ingest`; the writes on `quotes_latest` and `market_bars` revoked from `barras_api`. `barras-ingest`'s new variables reach staging as §3.14 says |
| `seeds/` | The demo user's investments linked, a few favourites, and a day of quotes, bars, headlines, figures and bank rates, so that every screen shows something after `just db-reset` without a source |
| `openapi.json`, `.sqlx/` | From `just openapi` and `just db-prepare` |

## 5. Configuration

Seven variables, read by `barras-ingest` alone, so each takes its prefix (CLAUDE.md, Logging, observability and configuration):

| Variable | What | `.env.example` |
| --- | --- | --- |
| `INGEST_VALKEY_URL` | Valkey, by `API_VALKEY_URL`'s rule, a `Secret` (§3.14) | `redis://127.0.0.1:6380` |
| `INGEST_SOURCES` | the sources read, comma-separated, from `bitstamp`, `el_espectador` and `oecd`, or `none` (§3.1); one named twice, unknown, or beside `none` is refused | `none` |
| `INGEST_BITSTAMP_STREAM_URL` | the stream's base, `wss` or `ws` on loopback | `wss://ws.bitstamp.net` |
| `INGEST_BITSTAMP_REST_URL` | the base of the ticker and the bars | `https://www.bitstamp.net` |
| `INGEST_EL_ESPECTADOR_URL` | the feed, design §3's | `https://www.elespectador.com/arc/outboundfeeds/discover/category/economia/` |
| `INGEST_OECD_URL` | the SDMX API's base | `https://sdmx.oecd.org/public/rest/data` |
| `INGEST_BANK_RATES_URL` | the dataset `axk9-g2nh` | `https://www.datos.gov.co/resource/axk9-g2nh.json` |

- Every variable is required, a source's URL even while its source is off, so that turning one on needs no other change (BAR-3 spec §8.1). Each URL follows `ProviderClient`'s rule, or `StreamClient`'s, with no query: the providers write their own, as BAR-21's do.
- `.env.example` reads no source, `none`, so `just dev-ingest` contacts no one unless a developer names a source; the seeds fill the screens (§4).
- The process tests hand `barras-ingest` a recorded source or stream for each URL, and a Valkey container (CLAUDE.md, Test tiers).

## 6. Tests

By layer (ADR-0017):

- **Domain.**
  - The symbol: 1 and 32 characters, each allowed character, a lower-case one and a 33rd refused.
  - The alias: folding, a whole word, a word inside another not matching, an accent folded.
  - The quote: every number a decimal string; `change24h`'s rounding, a tie both ways.
  - The bar ranges and their intervals; Lite's ranges and Pro's.
  - `trend::score`: a lone instrument scores 50; ties count half; the order's three keys; each reason at its threshold and just under it; no input of a person.
  - A headline's rules: each refusal of §3.10.
  - A series' period; a bank rate's term.
- **Use cases, with fake ports.**
  - Each list's limit by plan, `more` on and off, and `PLAN_REQUIRED` for a range and a cursor.
  - The 50 favourites, idempotent `PUT` and `DELETE`, an unknown instrument.
  - Linking an investment: each refusal of `INSTRUMENT_NOT_LINKABLE`.
  - The dashboard's valuing: a linked investment with a quote in force, one out of force, one unlinked, a bank product; the change against a bar of the baseline day and without one; the sum still equal to the total, to the cent.
  - The snapshot of a day: the day's last close, and the stored value without one.
  - The feed: a reconnection after a close, after silence, and after an error; each tick published before it is written; a publish that fails still writes.
  - Each store failing answers its module's `*_UNAVAILABLE`.
- **Mappers.** A round trip in both directions for each table, every `null` included.
- **The providers' contract tests**, against `RecordedSource` and `RecordedStream`: Bitstamp's trade frames, its ticker, a page of bars of each step, a dropped connection, silence, a frame over the cap; El Espectador's feed, an item with `content:encoded` whose text is nowhere in what the provider answers, an item of each refusal; the OECD's two series and a period that does not parse; `axk9-g2nh`'s latest cut and an entity outside the list; a 5xx then a success for each.
- **Criterion benchmarks:** `trend::score` at the catalog's size and ten times it; the parsing of 1,000 trade frames.
- **`int_` tests, against Postgres and Valkey containers:** each repository's writes and reads; the bars' upsert run twice; the prune; two `PUT`s at once never passing 50; `int_permissions` with the four new permissions; deleting a user deletes their favourites; the trends replaced whole; `QuotePublisher` against Valkey.
- **`e2e_` tests:**
  - through `TestClient`: every route of §3.19, its success, each of its codes, Lite and Pro on each limit, a path segment that is no UUID answering `ROUTE_NOT_FOUND`, every route listing its codes and documenting their statuses;
  - the gateway, on a real socket: a `tick` of the feed's shape on `market:{symbol}`, and a `trend` on `trends`;
  - `barras-ingest` as a process, with recorded sources and streams: each job writes its rows and records its run; `INGEST_SOURCES=none` registers none of the switched jobs; Valkey down leaves the feed writing Postgres and the probe `degraded`; `.env.example` holds the seven variables.
- `metadata_problems` and `just openapi-check` hold the document.

## 7. Done when

- With its sources on, `barras-ingest` keeps the catalog's quotes live, the bars filled, the headlines tagged, the trends scored every minute, the figures and the bank rates current, each run recorded in `ingest_runs`.
- A person signed in reads Mercados, an instrument's page and chart, the trends, the headlines, the figures and the bank rates, stars instruments, and links an investment, which Home then values at its market price.
- Lite sees what §3.17 says, and Pro the rest.
- A phone subscribed to an instrument gets its ticks within ADR-0014's second, and the ranking's changes.
- With `INGEST_SOURCES=none`, every route answers, empty where it has no data, and Home values every investment as before.
- No article's text is kept; no float holds a price; every route's answer is under 64 KB compressed.
- `openapi.json`, `docs/schema/barras-schema.md`, the glossary, the modules' `README.md` files and `CLAUDE.md` are current.
- `just verify` and `just test-int` are green, and the nightly load test of Home holds its budget.

## 8. Decisions to record

In this pull request, with the spec, each ADR `Proposed` until the owner accepts it:

- **ADR-0048, A stream and XML in the providers template**: §3.15. `StreamClient` on tokio-tungstenite over the template's TLS; rustls's `tls12`; the caps, the silence and the reconnection; `RecordedStream`; `get_bytes` and quick-xml; the `deny.toml` and hakari rows.
- **ADR-0049, An investment valued at its market price**: §3.9. A linked investment is worth its quantity at the quote in force when read, its stored value otherwise; nothing written; the change against the baseline day's bar; the snapshot at the day's last close. It refines ADR-0043's stored value, which stays the fallback.
- **ADR-0050, The market data sources, as tried**: §3.1. It supersedes ADR-0020 and restates what stays: Binance's market-data hosts for crypto, Buda waiting, USDT pairs priced in dollars, El Espectador's feed, the TRM and the other pairs as they are, DANE's figures through the OECD, `axk9-g2nh` for the bank rates, stocks at end of day once licensed, Yahoo never, each source a port, and the switch per source. ADR-0020's status becomes `Superseded by ADR-0050`, its Decision unchanged (ADR-0001).
- **ADR-0051, Bitstamp for crypto**: §3.1, §3.3, §3.4, added by BAR-33's plan on 2026-12-21. It supersedes ADR-0050 for crypto and restates what stays: Bitstamp's dollar pairs, USDT priced from USDT/USD, the catalog's 50 most traded pairs less the tokens of a meme or of politics, the switch `bitstamp`, production on once the Data License Agreement is signed, and Binance the alternative. ADR-0050's status becomes `Superseded by ADR-0051`, its Decision unchanged (ADR-0001).
- The ADR index gains the three rows.
- `docs/schema/barras-schema.md`: the markets, news and indicators sections as §3.21 has them; the watchlists stay as they are, for BAR-57.
- `docs/glossary.md`: instrument, quote, tick, bar, symbol, trend, indicator and headline, as §3 settles them; new terms: alias, bank rate, favourite, popular, quote in force, source switch, sparkline and suggestion.
- The foundation design, each line marked as changed by this spec:
  - line 70: Bitstamp's websocket and its REST (ADR-0051); Buda waits (§3.1);
  - line 154, under the diagram of §6.1: the sources it names (§3.1);
  - line 71: DANE's figures through the OECD's SDMX, not the XLSX files (§3.1);
  - lines 277 and 282 of §6.11: Bitstamp alone, and the OECD monthly, read daily (§3.16);
  - line 311: at most 50 of Bitstamp's dollar pairs, none of Buda's (§3.1, §3.3);
  - line 418: `market_bars` not partitioned (§3.6);
  - line 419: news' tables as §3.21 names them;
  - §14, risks 3 and 4: what §11 now says of them.
- `docs/standards/performance.md`: its catalog line, as line 311 of the design.
- `CLAUDE.md`, which restates ADR-0020 and so is fixed with it (ADR-0001): its diagram's sources, and its line on the sources, which now cites ADR-0051.

With BAR-33, BAR-34, BAR-36, BAR-37, BAR-38 and BAR-39, each its own part:

- `CLAUDE.md`: the `markets` and `news` modules, their routes and permissions, the jobs, the variables of §5, the stream of the providers template, `RecordedStream`, and `barras-ingest`'s Valkey.
- The `markets`, `news` and `indicators` `README.md` files, and capital's.

## 9. Questions for the owner

Product, money and licence choices only; the rest is decided above. Each has a recommendation, which the spec already follows.

1. **The licences, and what production shows without them** (BAR-10; work plan, line 98). Bitstamp allows commercial use under a signed Data License Agreement (ADR-0051, which took the place of Binance, whose terms allow non-commercial use alone); El Espectador's and Buda's ask for written authorization (Sources). Barras is a commercial app, so each needs the source's written yes, or a vendor's licence, before production reads it. The switch of §3.1 keeps a source out of production until then, with no release:
   - **Without Bitstamp:** no live price, chart, trend or market value. Mercados lists the catalog, a linked investment is worth the price the person typed, and Home is what BAR-22 shipped.
   - **Without El Espectador:** no headline; an instrument's page and the news screen are empty, and the trends score on move and volume, the news signal the same for all.
   - **With neither:** Tendencias shows the official figures, the bank rates and the catalog.

   A lawyer also reads article 33 of Ley 23 de 1982, which lets the press's current-affairs articles be reproduced unless expressly reserved: whether a headline and its link alone fall under it when the paper's terms reserve its content (design §3, line 67, asks for a lawyer before launch). Recommended: write to Bitstamp and El Espectador now for a written yes, and to a lawyer with that question; staging reads all three sources, production only those cleared.
2. **Buda waits.** Its peso books are thin, its public API documents no bars, and its terms ask for written authorization. Recommended: leave it out of this stage; its own ticket once BAR-10 answers.
3. **Crypto in dollars.** Bitstamp's pairs are against the dollar itself (ADR-0051). The app shows a crypto's price in dollars, as the source gives it, under its symbol, as `BTC-USD`; the wireframe draws «/COP». Converting to pesos at the TRM would show a price no exchange quoted. Recommended: dollars; Home already converts the value of what a person holds into their display currency (ADR-0043).
4. **DANE through the OECD.** One JSON source in place of DANE's spreadsheets, whose layout changes; the figures matched DANE's to the second decimal. The OECD's page of terms did not load in the spike, so they are not read yet. Recommended: the OECD, cited «Fuente: DANE, vía OCDE», its terms read before production reads it; an adapter of DANE's files only if the OECD stops.
5. **How a trend is weighed.** 40% the move, 40% the volume surge, 20% the news; the reasons at a 5% move, a doubled volume and one headline. Recommended: these, tuned once staging has a month of scores; each change is a line of the plan, never a person's data.
6. **CC BY-SA 4.0.** The TRM and the bank rates are published under it. Barras shows them as published, with the source, the licence and a link, which the licence asks. ShareAlike binds what adapts the data, and a holding's value at the TRM is no published dataset. Recommended: show them so, and add the question to the lawyer's of Q1.
7. **Lite's limits.** The top 8 trends and the 8 newest headlines (design §4); bars of a day and a week; the latest official figures and a year of each series, the full history Pro, as the wireframe says. The rest of Tendencias is the same for both plans. Recommended: these.
8. **Figures without a source this stage.** The wireframe's cards also show the BanRep rate, the UVR and the COLCAP. The first two are published by the Banco de la República, whose sources were not tried; the COLCAP is the stock exchange's, under BAR-10's licence. Recommended: TRM, inflation and unemployment now; a ticket of its own tries the Banco de la República's, and the COLCAP waits for BAR-10.
9. **Divisas and the dollar.** The wireframe's filter «Divisas» and the dollar among the trends need a live peso price, which no source of this stage gives: the TRM is a day's rate. Recommended: «Divisas» shows the TRM of the day, from `GET /api/v1/indicators`, and the dollar is not a trend; USDT, priced from its pair against the dollar, is a crypto.
10. **The news screen.** The wireframe's detail shows a «resumen»: ADR-0021 keeps no article's text, so the app shows the headline, the source, the time and the assets it touches, and opens the link. The filters «Cripto», «Bolsa», «Divisas» and «Economía» need more than the economy section of one paper, so `GET /api/v1/news` takes no filter but the instrument. Recommended: no summary; «Todo» alone now, the filters when a second source or section comes.
11. **Favourites.** At most 50, the same for Lite and Pro; the wireframe's own lists and alerts are Pro, BAR-57's. Recommended: 50 for everyone.

## 10. Left to the plan

- **Bitstamp from staging.** Whether Bitstamp answers a cloud's address is not known: the spike ran from a home connection. No AWS account stands, so the check runs from staging's machine once BAR-105 makes it, and no code of the feed waits for it (BAR-34 plan R9). If Bitstamp refuses, the owner decides where the feed runs.
- The catalog's members, by 30-day volume, and their aliases (§3.3).
- The mapping of each institution of the kernel to its type and code in `axk9-g2nh`, and whether the dataset carries savings rates per entity (§3.13).
- The pacing of the bars' back-fill under Bitstamp's limits, and the order of instruments (§3.6): BAR-34 plan R6, S8.
- The bounds of a price and a volume, so that each reads back into `rust_decimal`, and their products are exact to the cent, with a test of the extremes, as BAR-22's were (§3.7): BAR-34 plan R12.
- The cursors' encoding, and the SQL of Mercados' page with its sparklines in one statement (§3.8).
- The exact minutes of the jobs, so that no two heavy ones start together (§3.16): BAR-34 plan S7, for the bars'.
- How the feed's writes are batched, measured against Postgres's statement timeout and the feed's second (§3.5, §3.23): BAR-34 plan R11, S1.
- The words of the app for each reason and for `INFORMATIONAL_ONLY`, with the frontend.

## 11. Risks

- **A source says no.** Bitstamp, El Espectador or both may refuse, or ask for money: production then runs without them, as §9 Q1 says, and the owner decides whether to buy a vendor's feed. The switch makes that a configuration change, not a release.
- **Bitstamp blocks the region or the address.** The check of §10; a block found later stops the feed, which logs it, and the quotes age out of force, so Home falls back to the typed prices (§3.9).
- **A source changes its format.** The feed's frames, the RSS or the SDMX-JSON: each provider's contract test is a recording of the real answer, and an answer that no longer reads is `PROVIDER_UNEXPECTED_RESPONSE`, logged by code and counted, never a crash. The last data in force stays.
- **The OECD stops republishing DANE**, or lags: the figures stop moving, and an adapter of DANE's files becomes a ticket (design §14, risk 4).
- **USDT leaves the dollar.** Its own price shows it, since it is priced from its pair against the dollar, and no other crypto's price depends on it (ADR-0051).
- **The trends read as advice.** The disclaimer, the reasons that name facts, and one list for everyone keep them informative (ADR-0022); the lawyer of §9 Q1 reads the screen before launch (design §3, line 67).
- **The bars outgrow one table** past a hundred instruments: a partition then, by its own ADR (§3.6).

## Sources

Read on 2026-12-20 and 2026-12-21:

- Bitstamp's websocket and REST API, tried by BAR-34's spike on 2026-12-21: `wss://ws.bitstamp.net` and `https://www.bitstamp.net/api/v2/`; what it found is in [BAR-34's plan](../plans/BAR-34-live-quotes-and-bars.md).
- Binance's market-data streams and REST, tried from a developer machine: `wss://data-stream.binance.vision` and `https://data-api.binance.vision`; the streams' documentation, `https://github.com/binance/binance-spot-api-docs/blob/master/web-socket-streams.md`; Binance Vision's terms of use, `https://data.binance.vision/Binance_Vision-Terms_of_Use.pdf`.
- Buda's public API, `https://www.buda.com/api/v2/markets`, and its terms, `https://www.buda.com/terminos-y-condiciones`.
- El Espectador's economy feed, `https://www.elespectador.com/arc/outboundfeeds/discover/category/economia/`, and its terms, `https://www.elespectador.com/terminos/terminos-y-condiciones/`.
- The OECD's SDMX API, `https://sdmx.oecd.org/public/rest/data`, the two series of §3.13 compared with DANE's annexes of October 2026, and the OECD's terms, `https://www.oecd.org/en/about/terms-conditions.html`, which did not load.
- The Superintendencia Financiera's CDT rates on datos.gov.co, `https://www.datos.gov.co/resource/axk9-g2nh.json`, and the dataset's licence, `https://www.datos.gov.co/api/views/axk9-g2nh.json`.
- Ley 23 de 1982, article 33, `https://www.funcionpublica.gov.co/eva/gestornormativo/norma.php?i=3431`.
- quick-xml, `https://docs.rs/quick-xml`, and tokio-tungstenite, `https://docs.rs/tokio-tungstenite`.
