# BAR-34: live quotes and bars, implementation plan

Date: 2026-12-21. Spec: [BAR-32 spec](../specs/BAR-32-markets-news-and-indicators.md), approved by the owner on 2026-12-21 with every recommendation of §9.

The spec says what BAR-34 builds, the second ticket of stage 5:

- Markets' quotes and bars: their domain, the ports `QuoteStore`, `BarStore`, `MarketSource` and `QuotePublisher`, and the use cases that keep them (§3.5, §3.6, §3.7, §4).
- The tables `quotes_latest` and `market_bars` (§3.21).
- In `barras-ingest`, the feed of crypto prices and the jobs of its bars (§3.5, §3.6, §3.16), with Valkey and its probe (§3.14).
- The stream of the providers' template, the testkit's `RecordedStream` and TLS 1.2 (§3.15; ADR-0048).
- The tick's quote, documented as `MarketQuote` in `x-realtime` (§3.7, §3.22).
- The variables of §5 that these read, and the tests of §6 that touch them.

The spec wrote the feed for Binance. ADR-0051 put Bitstamp in its place, and the spec left the rewrite of those sections to this plan, after a spike. The spike ran on 2026-12-21, from a home connection in Bogotá, outside the repository, against Bitstamp's websocket and REST API, on the 50 pairs most traded there. Its findings are the refinements below, and task 1 rewrites the spec to follow them.

The catalog that merged lists 40 of those pairs, without the tokens of a meme or of politics (BAR-33 plan R1). So a figure the spike measured is of 50 pairs, and a load this plan computes is of 40. The code holds to the catalog's cap, 50.

Left to later tickets:

- The routes of Mercados, their reads and `GetPrices`, BAR-36.
- The value of an investment at its market price, BAR-36 (§3.9).
- Trends, BAR-38.
- Headlines, and the bytes and XML of ADR-0048, BAR-37.

The ADRs that bind it:

- ADR-0003: ports, and no module that depends on another.
- ADR-0007, ADR-0008 and ADR-0030: SQL, money, the migrations.
- ADR-0011, ADR-0032 and ADR-0033: the ticks, Valkey, the gateway.
- ADR-0012, ADR-0013 and ADR-0035: outside systems, jobs, the providers' template and the runner.
- ADR-0014: performance.
- ADR-0048: the stream and TLS 1.2.
- ADR-0051: Bitstamp.

It adds:

- two migrations, one feed and two jobs;
- one shape of the providers' template, the stream;
- `tokio-rustls` as a direct dependency of the providers adapter.

`tokio-rustls` 0.26.6, `tokio-tungstenite` 0.29.0 and `tungstenite` 0.29.0 are in `Cargo.lock` already. rustls's feature `tls12`, on already through sqlx, reqwest and lettre, is now named (R7). The one new crate is criterion, with its tree, for the benchmark (S12).

## How the work runs

- **One pull request**, `feat/BAR-34-live-quotes-and-bars`, from `develop` with the catalog (#40) and BAR-105's spec (#41) in it. It needs no ADR of its own; the next free number is 0053.
- **One task at a time, test first** (`ub-mode`). Errors are asserted by `code`, never by message (ADR-0017).
- **Every commit compiles and passes the hooks.** A query's `.sqlx/` file is committed with it (`just db-prepare`), a change of the document with `openapi.json` (`just openapi`), and a change of dependencies or features with what `just hakari` writes.
- **Nothing waits for staging** (R9): no code depends on where the feed will run.
- **Docs move with the code**: the markets README with each port, and `CLAUDE.md`, the schema and the glossary with the change they describe.
- **The card** is in `EN PROCESO`. It goes to `EN PRUEBA` when the branch is pushed (ADR-0025). The card's text predates the spec: it names Binance, Buda, partitions and Redis. The spec and ADR-0051 are newer and win.

## Refinements of the spec

**R1. The feed reads trades, since Bitstamp has no ticker channel.**

- Bitstamp's websocket, `wss://ws.bitstamp.net`, has a `live_trades_<pair>` channel per pair. It has no channel for a ticker or a candle.
- The feed `bitstamp_market` opens one connection and subscribes to the `live_trades_<pair>` channel of each listed crypto. In the spike, one connection took all 50 subscriptions.
- Each trade moves its instrument's price. The feed reads `price_str`, `amount_str` and `microtimestamp`. The trade's other numbers are JSON numbers, which no decimal reads exactly.
- `amount_str` keeps its trailing zeros, which the reading drops (§3.7).
- A trade's `type` is never read: no document the spike could reach says which side it names.

**R2. The figures of 24 hours come from the REST ticker.**

- `GET /api/v2/ticker/` answers every pair in one document: in the spike, 278 pairs, 81.6 KB, in about 0.8 seconds. It gives `last`, `open_24`, `high`, `low`, `volume` and `vwap`, over the last 24 hours.
- The feed's run reads it once at start, then every 30 seconds: 20 requests in 10 minutes.
- A quote takes each figure as follows:
  - `price`: the last trade received on the current connection. A pair with no trade on it takes the ticker's `last`, so a trade missed while the feed reconnected is mended at the next read. A trade of an earlier connection still gives the price while it is later than the ticker's read, so that no price steps back.
  - `at`: the time the source last vouched for the figures, the trade's `microtimestamp` or the ticker's `timestamp`. On 2026-12-21 the ticker's `timestamp` was the time of the answer, not of the last trade: a quiet pair's moved 3 seconds in 3 seconds, while its last trade was 1.7 hours old. So the ticker never gives a price over a trade of the same connection.
  - `change24h`: (price − `open_24`) / `open_24` × 100, to 2 places, a tie away from zero (§3.7), with checked arithmetic. An `open_24` that is not above zero is refused (R12).
  - `high24h` and `low24h`: the ticker's, widened by the trades since its read. At most 64 trades are kept for each, those that may still be the extreme after the next read. Past them the oldest takes the time of the next, whose place it takes.
- An event dated more than 5 minutes ahead of the feed's clock, or more than 7 days behind it, is refused like a number (R12): one absurd time would win over every true quote after it, in memory, in Postgres and in Valkey. A quiet pair's last trade can be days old, and 7 days is how long Valkey keeps a quote. So a clock of ours more than 5 minutes slow refuses every event, and logs it.
  - `volume24h`: the ticker's `volume`, in the base asset.
  - `quoteVolume24h`: `volume` × `vwap`, rounded with `round_money`. Bitstamp gives no quote volume. The two together are what the 24 hours traded in dollars, so §3.7's field keeps its meaning, and `GET /api/v1/markets/popular` ranks by it (§3.8).
- A subscription to a name that trades nothing is acknowledged like any other (spike), so the ticker is the check. A listed pair missing from it logs a `warn` with the code `MARKET_PAIR_MISSING`, and keeps the quote it had.
- A figure that changes only its `at` is no change. A quiet pair's quote is published again only once a minute, as it was (S5).

**R3. A quiet pair has a quote from the start.**

- In 4 minutes of the spike, 21 of the 50 pairs traded nothing.
- The gateway answers `UNKNOWN_CHANNEL` for a symbol without a latest quote (§3.22).
- So the ticker's first read gives every pair its quote, and each later read refreshes it.
- What the app sees: a quiet pair ticks when it trades, when the ticker moves one of its figures, at most every 30 seconds, and once a minute with the quote it had (S5).

**R4. The bars of a minute come from REST, not from the trades.**

- Bitstamp has no channel of candles.
- In the spike, the trades summed per minute equalled REST's bar of that minute in 15 minutes out of 15. That held for whole minutes only.
- Bars of the feed's own would need three rules that REST already keeps:
  - a minute seen in part: at the connection's start, or across a reconnection;
  - a minute with no trade, which REST writes as a flat bar of volume 0;
  - a trade that arrives after its minute has closed.
- So every minute, 10 seconds after a minute closes, the feed's run asks REST for each pair's last 3 closed minutes: `step=60&limit=3&exclude_current_candle=true`. In the spike, a closed minute was missing 1.5 seconds after its close, and present from 4 seconds after it.
- That is 40 requests a minute. Bitstamp allows 400 a second and 10,000 in 10 minutes.
- Each bar has one writer, and one shape. The 3 minutes heal a request that failed.
- The pairs are asked one after another and written in one statement, which takes about 20 seconds for 40 pairs. So the chart's newest minute is at most about 90 seconds old. The live price is the tick.

**R5. The hour and the Bogotá day come from REST's hours.**

- Bitstamp's REST takes no time zone. Its `86400` bars start at midnight UTC, five hours before Bogotá's midnight.
- Each run of the job `market_bars` reads each pair's last 50 hours, the current hour included: `step=3600&limit=50`. That is 40 requests.
- It writes the last 3 hours of each pair. So an hour read just as it closed is written again, whole, by the next run.
- It builds each pair's last 2 Bogotá days from those hours:
  - the open of the first hour, and the close of the last;
  - the highest high, and the lowest low;
  - the sum of the volumes.
- The spike found that the 24 hours of a UTC day make its `86400` bar exactly, so this rule is the source's own.
- Today's day holds its hours so far.

**R6. Gaps and the first fill.** The job `market_bars` also mends what is missing, each pair and interval at a time:

- **Forward.** The job reads from the newest stored bar up to now, by pages of 1,000 with `end`, the oldest page first, so that a run cut by its deadline leaves a gap the next one still sees. It never reads past what an interval keeps: 30 days back for the minutes (spec line 134). In the spike, a `start` far back answered an empty list, so the job pages with `end` alone.
- **Holes.** After an outage the feed writes the last 3 minutes before the job runs, so the newest bar alone would hide the gap. So the job starts from the last bar before the oldest recent hole, when there is one.
  - A hole is two neighbouring bars more than one interval apart. REST writes a flat bar for a minute with no trade (R4), so a quiet pair has none.
  - It is recent when the bar that ends it started within the last 2 days, or 7 for the bars of a day. The job has that long to mend it. A hole the source has too is then left alone, rather than read again every hour for ever.
- **Backward.** An instrument with fewer than 1,000 bars of an interval gets the bars before its oldest, by the same pages, up to 1,000 bars, or until a page is empty, which means the pair was not yet listed.
- **Days.** Days are read as hours, by pages of 960 hours, 40 Bogotá days, each page ending on the last hour of a Bogotá day. So no day is split between two pages, and only the days are written. A day is built from the hours the source has for it: the day of a pair's listing has fewer.
- **A pair the source no longer knows** answers 404. It logs a `warn` with `MARKET_PAIR_MISSING`, and the job goes on: one delisted pair never fails the run.
- **The first fill of the 40 pairs** is about 1,080 requests:
  - per pair, 1 page of minutes, 1 page of hours, and 25 pages of hours for 1,000 days;
  - first every pair's minutes and hours, 80 requests, so that every chart has its day and its week; then the days;
  - the job paces them at 4 a second at most. With Bitstamp's answer of about half a second, the fill takes about 10 minutes, which is the deadline;
  - so the first run may end `JOB_TIMED_OUT`. It then keeps what it wrote, and its retry goes on from there (ADR-0035).
- One query reads, for every instrument and interval, how many bars there are, counted up to 1,000 since no decision needs more, the oldest, and the newest before a recent hole. It runs before the run writes anything, so that what the run writes hides no gap.

**R7. TLS 1.2, as ADR-0048 says.**

- `ws.bitstamp.net` refuses TLS 1.3 and speaks 1.2 alone, with ECDHE and AES-128-GCM (spike). Bitstamp's REST host speaks both.
- ADR-0048 has every rustls client of the workspace speak 1.2 too. rustls's `tls12` feature was on before this branch, through sqlx, reqwest and lettre; naming it makes it deliberate. It cannot be held to fewer clients:
  - cargo unifies a crate's features across the workspace;
  - sqlx builds its own client configuration from the versions rustls is built with (`sqlx-core` 0.9.1, `src/net/tls/tls_rustls.rs:126`);
  - redis-rs does too (`redis` 1.8.3, `src/connection.rs:1227`).
- So the decision stands as written, with no new ADR. Each client prefers 1.3, and over 1.2 rustls offers only suites that are forward-secret and AEAD.
- The template's client keeps `with_safe_default_protocol_versions` (`crates/adapters/providers/src/client.rs:254`).
- The stream opens TLS with `tokio-rustls`, on the template's configuration, without tokio-tungstenite's own TLS features (spec line 263). It offers ALPN `http/1.1`, as the spike did, since a websocket's upgrade is a request of HTTP/1.1.

**R8. The stream sends Bitstamp's heartbeat.**

- In the spike:
  - the server pinged every 54 seconds;
  - a connection subscribed to quiet pairs carried nothing else for 330 seconds;
  - the server never closed it.
- So ADR-0048's rule, 30 seconds without a frame ends the connection with `PROVIDER_TIMEOUT`, would end a healthy connection.
- The provider sends `{"event":"bts:heartbeat"}` every 10 seconds. The server answers each, and the 30 seconds stay the rule.
- Sending a source's own frames is the provider's part. `StreamClient` opens the connection, reads, writes, answers pings and keeps the limits, so ADR-0048's decision holds as written.
- These end the connection like any failure, and the run connects again after its backoff:
  - a `bts:request_reconnect` event, which the spike never saw;
  - a close by the server.
- A `bts:error` logs a `warn` with the code `MARKET_STREAM_ERROR`, once a connection, and the connection stays. In the spike it answered a channel name in upper case, with an empty channel, so it does not say which subscription failed. Ending the connection would make one bad name a loop of reconnections for every pair. The ticker still moves every quote (R2). The provider subscribes only to pairs of lower-case letters and digits, the form of every pair the catalog lists (`migrations/20261221081033_list_bitstamp_cryptos.sql`), and leaves out any other with `MARKET_PAIR_MISSING`.
- A unit test of the frames and a recording that closes hold this rule. Bitstamp's websocket documentation could not be read: its page is closed to automated reading.

**R9. The check of the source from staging comes with staging** (§10, line 533).

- The spec asked for a check from AWS before any code of the feed, since Binance refuses some regions. There is no AWS account, and staging moves to one machine (ADR-0052).
- Nothing known says that Bitstamp refuses a region. It answered from a home connection, which says nothing about a cloud's address.
- So the check runs from staging's machine once it exists, as one of the checks of BAR-105's spec. No task of this plan waits for it.
- Should Bitstamp refuse that address, `INGEST_SOURCES` leaves it out there, and the owner decides where the feed runs. The code stays as it is.

**R10. The variables.**

- `INGEST_BITSTAMP_STREAM_URL` (`wss://ws.bitstamp.net`) and `INGEST_BITSTAMP_REST_URL` (`https://www.bitstamp.net`) take the place of the `INGEST_BINANCE_*` variables of §5.
- BAR-34 adds four variables: those two, `INGEST_VALKEY_URL` and `INGEST_SOURCES`. Each of the other three of §5 comes with its source's ticket, since the e2e test of `.env.example` fails a variable that no binary reads.
- `INGEST_SOURCES` already takes the whole set of §3.1 (line 77): `bitstamp`, `el_espectador` and `oecd`, or `none`.
  - A name has no effect until its ticket gives it a feed or a job.
  - `.env.example` holds `none`.
  - What staging holds is set with its files (S16).

**R11. At most 4 ticks a second per instrument** (§10, line 540).

- Each change of a quote publishes its tick and keeps the latest quote in Valkey, for 7 days (spec line 116). Each instrument does so at most once every 250 ms:
  - the first change after 250 quiet ms goes at once;
  - in a burst, only the newest goes, at the end of its window.
- So a burst of trades costs Valkey at most 160 publishes a second for the 40 pairs. It adds at most 250 ms to the second the tick has from source to phone (ADR-0014).
- The gateway sends each connection one tick a second at most anyway (ADR-0033).
- Postgres gets one statement every 5 seconds for the quotes that changed (line 117), and one a minute for the bars (R4). The job writes one statement per page.
- The tick is published before the Postgres write (line 399).

**R12. The bounds of a number** (§10, line 537).

- A price, a volume and a figure of 24 hours hold to the rule of capital's quantity (`crates/modules/capital/src/domain/quantity.rs:2`, `:59`): what rust_decimal and `numeric(38,18)` both hold exactly.
  - It is under 10^18, with at most 18 places and at most 28 significant digits.
  - A price is above zero. A volume is zero or more.
- Markets cannot take capital's type (ADR-0003), so it has its own, `MarketNumber`. If dryer pairs the two at 0.8 or above, the rule moves to the kernel.
- A number outside the bounds is refused when it is read. Its trade, bar or quote is left out, and a `warn` is logged with `MARKET_NUMBER_REFUSED`, a code of the log alone. So is a line of the ticker or a bar that cannot be read, each alone, and a bar that starts between two of its interval's. A bar whose start cannot be read refuses its page.
- The product `volume` × `vwap` is checked. One that rust_decimal cannot hold leaves that pair's quote as it was, and logs the same code.
- Tests:
  - an `int_` test reads the extremes back from Postgres;
  - a unit test holds the product at its limit.

**R13. The benchmark parses trades** (§3.23, line 398). There is no ticker of 100 symbols to parse. A criterion benchmark holds the parsing of a burst of 1,000 trade frames, each of the size of the spike's largest, 297 bytes.

**R14. The feed and the jobs** (§3.16):

| Name | Kind | When | Switch |
| --- | --- | --- | --- |
| `bitstamp_market` | feed | always | `bitstamp` |
| `market_bars` | job | every hour | `bitstamp` |
| `prune_market_bars` | job | daily at 03:30 | none |

- `prune_market_bars` deletes the minutes older than 30 days and the hours older than 2 years.
- The days stay.
- A source switched off registers neither its feed nor its job.
- The two jobs fail with `MARKET_BARS_FAILED`, and the feed with `MARKET_FEED_FAILED` (line 359).

**R15. The tick's quote in the document** (§3.7, §3.22).

- The tick's `quote` is free JSON today (`crates/adapters/realtime/src/events.rs:206-211`). It becomes the schema `MarketQuote` of the realtime adapter.
- The doc's example, `BTC-COP`, becomes `BTC-USD`.
- Two tests hold the bridge and the document to the same fields:
  - a test of the bridge in `apps/ingest` pins the JSON of a sample quote;
  - a test in the realtime adapter pins the schema's properties to the same list.
- BAR-36's routes take the schema under the same name, so the document holds one shape.

## Settled points

**S1. The two tables** (§3.21, lines 369-370). One migration per table, each with its repository.

- `barras.quotes_latest`: one row per instrument.
  - Its key is `instrument_id`, which references `barras.instruments`.
  - `price` is above zero. `change_24h`, `high_24h`, `low_24h`, `volume_24h` and `quote_volume_24h` are `numeric(38,18)`.
  - `at` is the quote's time.
- `barras.market_bars`: its key is (`instrument_id`, `interval`, `starts_at`), with `interval` checked to `1m`, `1h` or `1d`.
  - `open`, `high`, `low`, `close` and `volume` are `numeric(38,18)`.
  - A check holds `low` ≤ `open`, `close` ≤ `high`, and `volume` ≥ 0.
- One table, not partitioned (line 132). The key serves every read, which is one instrument's bars of one interval in a range of time, so there is no second index.
- Each write is one statement, from arrays of values with `UNNEST` (§10, line 540):
  - The quotes that changed: at most a row per instrument, every 5 seconds. A conflict updates the row only when its `at` is not newer than the one written. So a write that lands late never moves a quote back.
  - The bars: 120 rows a minute (R4), and at most 1,000 a page in the job (R6). A conflict updates every value.
  - An `int_` test writes 1,000 bars and 50 quotes, each in one statement. A statement has 5 seconds (ADR-0030), and these take milliseconds.
- `infra/staging/sql/roles.sql` takes from `barras_api` its writes on both tables, as BAR-33 did for the catalog: only `barras-ingest` writes them. `int_roles` holds it.

**S2. The domain** (§3.7).

- `MarketNumber`, the bounds of R12.
- `MarketQuote`: the instrument, its price, the change, the high, the low, the two volumes and its time. Its currency is its instrument's.
- `Bar`: its interval, `BarInterval` (`1m`, `1h`, `1d`), its start, and its five numbers, with the invariant of S1.
- `Trade` and `TickerEntry`: what the source says, read into the domain.
- `QuoteBook`, which holds each instrument's quote between a run's events:
  - It takes a trade or a ticker's entry, and answers the quote when it changed (R2).
  - It computes `change24h` with checked arithmetic and `round_dp_with_strategy(2, MidpointAwayFromZero)`, as indicators rounds a rate (`crates/modules/indicators/src/domain/cross.rs:14`). A percent is not money, so `round_money` is not its rounding.
  - It keeps each pair's last trade with its time and the connection it came on (R2).
  - It is given the time an event comes at, and refuses one whose own time cannot be (R2).
- `ExtremePrice`: the highest or the lowest of the trades that may still widen the ticker's figures (R2).
- `MarketChange`: the signed percent, 2 places, its magnitude under 10^18 (R12).
- `Throttle`: R11's rule.
  - It is offered a quote at an instant, and answers whether it goes now or when it is due.
  - A pure type: the feed's loop owns the clock.
- `bogota_days`: R5's rule, from a pair's hours to its Bogotá days.
- `BarCoverage`: R6's decision.
  - From an instrument's count, oldest and newest bar of an interval, and the time, it answers which pages to read.
  - It says whether the stored bars end before the ones each run writes again (S6).
- Each type has its tests. The module's coverage stays at 95%.

**S3. The ports** (§4, line 406).

- `InstrumentStore` gains `sourced(source)`: the listed instruments of one source, each with its id, its symbol and its `source_symbol`, such as `btcusd` (`migrations/20261221081031_create_instruments.sql:41`).
  - The feed reads it at the start of each run.
  - Only a migration changes the catalog, and the deploy that brings a migration restarts `barras-ingest`.
- `QuoteStore`: `save(quotes)`, one call for the quotes that changed. BAR-36 adds its reads.
- `BarStore` has four calls:
  - `save(bars)`;
  - `coverage(instruments, now)`, of each instrument and interval, the count up to 1,000, the oldest, and the newest before a recent hole (R6), in one query;
  - `prune(instrument, interval, before)`;
  - `instruments()`, every instrument that has bars, so that the prune reaches a delisted one too.
- `MarketSource`, the source's REST API and its stream:
  - `ticker()`, every pair;
  - `bars(pair, interval, end, limit)`;
  - `connect(pairs)`, which answers a connection whose `next()` gives the next trade, or ends.
  - The port knows no websocket. The bridge of `apps/ingest` maps the providers' types to the domain's.
- `QuotePublisher`: `publish(quote)`, the tick and the latest value in one call.
- Every port that can fail answers `MarketsError`. It gains `SourceFailed`, `MARKET_SOURCE_FAILED`, of kind `Unavailable`, which carries the provider's error as its source. No route returns it yet.

**S4. The use cases.** Each is one struct with one `execute` (module anatomy):

- `ListSourcedInstruments`.
- `ReadTicker`. It names the listed pairs missing from the ticker (R2).
- `SaveQuotes`.
- `PublishQuote`.
- `RecordMinuteBars` (R4).
- `KeepBars` (R5, R6).
- `PruneBars`.

Each is tested with fake ports.

**S5. The feed's run** lives in `apps/ingest/src/market_feed.rs`, as the rates' jobs live in `rates.rs`.

- A module cannot hold tokio's timers, so the run owns the timers and the tasks. Every decision is the domain's or a use case's (S2, S4).
- No step waits on another's network. One request to Bitstamp can take up to 30 seconds (three attempts of 10), and a Valkey that is down makes each publish wait 1 second. So the run is six tasks, each with its own job:
  - **the stream**: it owns the connection, reads the trades, and sends them to the book. It sends the heartbeat every 10 seconds (R8). It connects again after a close, a silence or a drop, after full jitter from 1 second doubling to 30 (line 119), and its backoff starts over after a connection that lived 60 seconds.
  - **the ticker**: a read every 30 seconds, whose entries go to the book.
  - **the minutes**: at 10 seconds past each minute, `RecordMinuteBars` for every pair (R4).
  - **the book**: one `tokio::select!` over the channels of the stream and the ticker, the throttle's next due quote, and the run's cancellation. It does only work in memory, `QuoteBook` and `Throttle`, and hands each quote that is due to the publisher and to the writer.
  - **the publisher and the writer**: each holds at most the newest quote of each instrument, waiting. The publisher sends each through `PublishQuote` as it comes. The writer saves those that changed every 5 seconds through `SaveQuotes`. A slow Valkey or Postgres delays its own work alone, and never holds more than one quote per instrument.
- Every quote is published again each minute, unless a newer one waits: Valkey keeps nothing on disk, so one that restarted would lack every pair that has not moved since.
- Every channel is bounded. A trade never waits on a publish, a write or a request.
- Each run lists its instruments, reads the ticker, hands each pair's quote to the publisher (R3), then starts the stream.
- The run fails with `MARKET_FEED_FAILED` only when its start cannot read the instruments, or when one of its tasks ends unexpectedly, as a panic. The runner then starts it again (ADR-0035).
- Other failures keep the run going:
  - A ticker that fails logs a `warn` with its code, and the quotes keep their figures.
  - A Postgres write that fails logs a `warn`, and its quotes wait for the next write, the newest of each kept.
  - A publish that fails logs `a quote was not published` at `warn` with its code, at most once a minute (§3.14, line 254). Its quote waits again, unless a newer one came, and the next try is a second later.
  - A minute's bars that fail log a `warn`. The next minute reads the last 3 again (R4).
- On cancellation each task stops, and the writer saves what it holds within the runner's grace. A task that panics then fails the run only after that write.
- A source switched off registers no feed (line 120).
- No log line names a price.

**S6. The job `market_bars`**: `Every(1h)`, with `RetryPolicy::STANDARD` and `STANDARD_DEADLINE` (§3.16, line 290).

- A run that starts on the hour waits until 10 seconds past it, as the minutes do. Measured on 2026-12-22: for some 3 seconds after a bar closes, Bitstamp gives the bar that starts without the one that closed, so the pairs read first lacked an hour until the next run.
- Each run reads the coverage first (R6), then does three things:
  1. It writes the last 3 hours and the last 2 Bogotá days of each pair (R5), but for an interval whose stored bars end before them. Its last bar may be partial, and with these next to it no later run would see that, so step 2 brings them in order.
  2. It mends the gaps (R6): first the minutes and the hours of every pair, in the order of their symbols, then the days of every pair.
  3. A run that its deadline cuts keeps what it wrote, and the next one goes on.
- Its first run is at the first whole hour after the deploy: a job on `Every` has no catch-up at start (ADR-0035).
- It fails with `MARKET_BARS_FAILED` when a pair's bars could not be read or written. The other pairs still run. A pair the source no longer knows is a `warn`, not a failure (R6).

**S7. The job `prune_market_bars`**: daily at 03:30, as line 284 says, with no switch (R14).

- 03:30 is half an hour after `prune_ingest_runs`, at 03:00 (§10, line 539). The purge also runs at 03:30, and both are light.
- It deletes each instrument's minutes and hours apart. Each `DELETE` reads a range of the key: one statement per instrument and interval, 80 a day.
- It fails with `MARKET_BARS_FAILED`.
- `market_bars` runs on the hour, with the purge. Both are light once the first fill is done, and they share nothing but the pool. So no job of the plan needs a minute of its own.

**S8. The pace** (§10, line 536).

- Each `BitstampRest` makes at most 4 requests a second: it waits between two requests, under the template's retries.
- The feed and the job each hold one, so together they make at most 8 a second, 4,800 in 10 minutes. Bitstamp allows 400 a second and 10,000 in 10 minutes (spike).
- In the spike, Bitstamp sent no headers of its limits, so the pace is the only guard. A 429 is the template's to retry (ADR-0035).

**S9. The stream of the template** (§3.15; ADR-0048).

- `StreamClient` of `barras-adapter-providers` is built from `StreamSettings`, the provider's name and `ProviderMetrics`.
- `connect(url)` checks the URL first: `wss`, or `ws` on a loopback host, by the rule of `source_url.rs`. Any other URL is `PROVIDER_INSECURE_ORIGIN`, before a socket.
- It then opens TCP within 2 seconds, and TLS and the upgrade within 10. TLS is `tokio-rustls` on the template's configuration (`client.rs:252`).
- It answers a `StreamConnection`:
  - `send(text)` sends a text frame.
  - `next()` answers the next text message, or `Closed`. A binary message is `PROVIDER_UNEXPECTED_RESPONSE`.
  - tungstenite answers each ping.
  - It keeps at most 64 KiB for writing. A text past that is `PROVIDER_UNAVAILABLE`.
  - A message or frame over 64 KiB is `PROVIDER_UNEXPECTED_RESPONSE`. 30 seconds without a frame is `PROVIDER_TIMEOUT`.
- Each connection attempt counts once in `provider_requests_total`, with its outcome, and in `provider_request_seconds` for its time to the upgrade.
- Its `Debug` names the host alone.
- Its sentences quote no frame, header or URL.
- Reconnecting is the caller's (S5).

**S10. The testkit's `RecordedStream`** (§3.15, line 268): a websocket server on `127.0.0.1`.

- It plays a recording's frames in order, after the client's frames that the recording expects.
- It fails the test on a client frame the recording does not expect.
- It then ends as the recording says: it closes, goes silent, or drops the socket.
- A recording names its `origin`, the source's URL and the date of its capture, or is refused, as `RecordedSource`'s are.
- `start_tls(&certificate)` serves it over TLS 1.2 alone, with a `TestAuthority`'s certificate.
  - The stream's test joins it through a constructor of the `testing` feature that trusts the authority's root.
  - So a test holds R7: the template joins a server of TLS 1.2.
- The testkit takes `tokio-rustls` for its server, as it takes `rcgen`.

**S11. Bitstamp's providers** (§4, line 411). Each declares its attribution: Bitstamp, with a link to its site.

- `bitstamp_rest`, `BitstampRest` on `ProviderClient`, at `INGEST_BITSTAMP_REST_URL`:
  - `ticker()` reads `/api/v2/ticker/`.
  - `bars(pair, step, end, limit)` reads `/api/v2/ohlc/{pair}/`. It writes its own query, with `exclude_current_candle=true` for the minutes.
  - It reads every number from its string, and paces itself (S8).
  - A pair that is not lower-case letters and digits is refused before a request.
  - Its contract tests replay recordings of the real answers:
    - the ticker;
    - a page of each step;
    - a page before a pair's listing, which is empty;
    - a pair unknown to the source, which answers 404.
- `bitstamp_stream`, `BitstampStream` on `StreamClient`, at `INGEST_BITSTAMP_STREAM_URL`:
  - It subscribes to each pair's `live_trades_<pair>`.
  - Its connection sends the heartbeat every 10 seconds, from the stream's task, which owns the socket (R8, S5).
  - It reads each `trade` event's `price_str`, `amount_str` and `microtimestamp`, and names its pair from the channel.
  - The connection ends on `bts:request_reconnect` or a close. A `bts:error` is logged and passed over (R8), and so is any other event.
  - Its contract tests replay a recording captured from `ws.bitstamp.net`, never written by hand: the subscriptions' acknowledgements, trades, and the answer to a heartbeat. `RecordedStream` closes, goes silent or drops at its end.
  - A unit test of the frame reader holds the events that end a connection.
- The recordings live in `tests/fixtures/bitstamp_rest/` and `tests/fixtures/bitstamp_stream/`. Public trades hold no secret.

**S12. The benchmark** (R13).

- It lives in `crates/adapters/providers/benches/trade_frames.rs`. criterion 0.8.2 is a dev-dependency of the providers adapter, with `default-features = false` and `cargo_bench_support`: no `rayon` and no `plotters`.
- It joins `third-party` under `[traversal-excludes]` in `.config/hakari.toml`, so that its features never reach a release build.
- `just deny` checks its tree's licences.
- `benches/` is not measured (ADR-0027).

**S13. The dependencies** (ADR-0048).

- `rustls` names `tls12` (R7) in `[workspace.dependencies]` (`Cargo.toml:115`).
- `tokio-rustls` 0.26.6 joins it with `default-features = false`.
- The providers adapter takes `tokio-tungstenite` with `handshake` alone.
- In `deny.toml`, `barras-adapter-providers` joins `tokio-tungstenite`'s wrappers (`deny.toml:146`).
- In `.config/hakari.toml`, `tokio-tungstenite` joins `third-party` under `[traversal-excludes]` (`.config/hakari.toml:60`).
- Then `just hakari`, `just hakari-check` and `just deny` run.

**S14. Valkey in `barras-ingest`** (§3.14).

- `INGEST_VALKEY_URL` is a `Secret`, by the rule of `API_VALKEY_URL`. `Valkey::new` builds the client from it without connecting.
- The bridge `apps/ingest/src/quote_publisher.rs` is markets' `QuotePublisher` over the Valkey adapter:
  - `publish_tick` (`crates/adapters/redis/src/client.rs:113`);
  - then `set_quote` with 7 days to live (`crates/adapters/redis/src/latest_values.rs:27`);
  - the tick's symbol is the instrument's, as `BTC-USD`, and its data is `MarketQuote`'s JSON (R15).
- The internal `/health` gains the probe `valkey`, optional, beside `postgres`. Valkey down makes `barras-ingest` `degraded`, and its jobs still run.

**S15. The configuration** (R10).

- `apps/ingest/src/config.rs` reads the four variables, each required.
- `INGEST_SOURCES` is `none`, or one or more of `bitstamp`, `el_espectador` and `oecd`, separated by commas, with no name twice. `none` stands alone.
- The two URLs follow the rule of `ProviderClient` and `StreamClient`, with no query.
- `.env.example` holds `INGEST_VALKEY_URL=redis://127.0.0.1:6380`, `INGEST_SOURCES=none`, and Bitstamp's two URLs.
- A developer's `.env` needs the four lines too, or `just dev-ingest` refuses to start, naming each.

**S16. Staging** (§3.14, line 255).

- This plan writes nothing of staging's infrastructure. BAR-105 deletes the OpenTofu of `infra/` and puts one machine in its place (ADR-0052).
- Of this pull request and BAR-105's code, the one that merges second gives staging's `barras-ingest` the four variables: `INGEST_VALKEY_URL`, `INGEST_SOURCES=bitstamp` and Bitstamp's two URLs.
- `infra/staging/sql/roles.sql` stays under BAR-105, so its change of S1 stands, with `int_roles`.
- **Merge danger:**
  - `barras-ingest` refuses to start without the new variables, so no deploy may follow the merge until staging's files hold them. None does today: `deploy-staging` runs only while `STAGING_DEPLOY` is `on`.
  - Production keeps `bitstamp` off until the Data License Agreement is signed (ADR-0051).

**S17. The codes.**

- Of the jobs: `MARKET_FEED_FAILED` and `MARKET_BARS_FAILED` (line 359).
- Of the module: `MARKET_SOURCE_FAILED`.
- Of the log alone: `MARKET_PAIR_MISSING`, `MARKET_NUMBER_REFUSED` and `MARKET_STREAM_ERROR`.
- The providers answer the template's codes.

## Tasks

### Task 1: the spec and this plan

- The spec's mentions of Binance take Bitstamp's terms, by R1 to R15. That covers §1, §2, §3.5, §3.6, §3.7, §3.9, §3.15, §3.16, §3.23, §4, §5, §6, §8 and §9 to §11, among them `INGEST_BINANCE_*`, the mini ticker, `timeZone` and the weight.
- The dated note of line 58 says so, and names this plan.
- ADR-0051 becomes `Accepted`, by the owner on 2026-12-21, with its row of the index, `CLAUDE.md` and the glossary.
- What Barras is, by the owner on 2026-12-21: an app to organize personal finances, where investing is one part. The first lines of `CLAUDE.md`, the two `README.md` files and the design's Intent say so.
- §9's answers keep what the owner approved: the source's name changes, and ADR-0051 is cited.
- §10's lines 533, 536, 537, 539 and 540 point to R9, S8, R12, S7, and R11 with S1.
- Commit: `docs(BAR-34): …`.

### Task 2: markets' domain, ports and use cases

- S2, S3, S4 and S17, test first, with fake ports.
- The markets README names the new ports, use cases and tables.
- Commit: `feat(BAR-34): …`.

### Task 3: the tables and their repositories

- S1: the two migrations, and the Postgres adapter's `QuoteStore`, `BarStore` and `sourced`, each with its mapper both ways.
- `int_` tests:
  - R12's extremes;
  - the late write;
  - the batch of 1,000;
  - the coverage query;
  - the prune.
- `roles.sql` and `int_roles`. Then `just db-prepare`.

### Task 4: the stream and TLS 1.2

- S9, S10 and S13.
- Tests against `RecordedStream`:
  - the URL's rule;
  - the limits;
  - the silence;
  - the close;
  - the drop;
  - TLS 1.2 alone.
- Then `just hakari` and `just deny`.

### Task 5: Bitstamp's providers

- S11 and S12. The recordings are captured from the real source first, each named with its origin and date.

### Task 6: Valkey, the configuration and the tick's quote

- S14, S15 and R15.
- The four variables, `.env.example`, the Valkey adapter in `barras-ingest` and its probe, the bridge `QuotePublisher`, and `MarketQuote` in the realtime adapter.
- Then `just openapi`.
- The process tests hand the binary its new variables.

### Task 7: the feed and the jobs

- S5, S6, S7 and R14, in `apps/ingest`: the feed `bitstamp_market`, the jobs `market_bars` and `prune_market_bars`, the bridge `MarketSource`, and the switch.
- An `e2e_` test runs the feed in process against containers of Postgres and Valkey, a `RecordedStream` and a `RecordedSource`. Line 459's tests are among them. It checks:
  - the ticker's seed;
  - a trade's tick, before its write;
  - the minutes;
  - a reconnection after a close, a silence and a drop.
- The jobs' tests call `run` once, with a `FixedClock` and a recorded source (BAR-21 plan S12).

### Task 8: the close

- `CLAUDE.md`:
  - the sources;
  - Valkey in `barras-ingest`;
  - the jobs;
  - the providers;
  - the variables;
  - the realtime tick.
- The schema and the glossary: quote, bar, trade, pair, and the Bogotá day.
- `just quality` on the change's paths.
- One review and one security audit.
- `just verify` and `just test-int`.
- Then the push, the pull request, and the card to `EN PRUEBA`.
