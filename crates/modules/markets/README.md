# markets

The module `barras-markets`: the catalog of instruments a person may follow and link an investment
to (BAR-32 spec §3.3, §3.4; BAR-33 plan). Today, the cryptos of Bitstamp's dollar pairs and the
shares of the COLCAP, each with its symbol, its name, its class and its currency. Only the
migrations write the catalog. An instrument is never deleted: one that leaves its source is
delisted by a migration, and leaves every list but a person's own, and the catalog's reads,
with it; its page in Mercados stays (BAR-36 plan R3). It also keeps the instruments each person
starred, their favourites (BAR-32 spec §3.12), and, of whoever is on Pro, their lists of instruments
and their price alerts (BAR-53 spec §3.10, §3.11).

## Routes

The HTTP adapter serves them, the catalog's as the BAR-33 plan R5, R6 and R11 have them, and those
of Mercados, `/markets`, as the BAR-32 spec §3.8 and the BAR-36 plan R1 to R4 do, the favourites' as
§3.12 does, and the trends' as §3.11 and the BAR-38 plan do; `openapi.json` holds their bodies and
answers. Each handler calls one use case. Every route is signed in: each names `markets:read` of the
kernel's catalog, or `markets:write`, and sits behind the bearer guard, which answers 401
`UNAUTHENTICATED` or `TOKEN_EXPIRED` unless the token is accepted, then 403 `PERMISSION_DENIED`
unless the token's role grants the permission, then 429 `RATE_LIMITED` past what a person may ask of
the node (ADR-0062). The trend history needs a plan feature to be reached, `FULL_HISTORY`, and
the lists and the price alerts another, `STOCK_TRACKER`, without which the guard answers 403 `PLAN_REQUIRED`; the bars judge the plan by what is asked,
and the trends, with the `trend` of a page, show more or less of the ranking by it.

| Route | Access | Use case | Error codes |
| --- | --- | --- | --- |
| `GET /api/v1/instruments` | `markets:read` | `ListInstruments` | `MARKETS_UNAVAILABLE`, `PERMISSION_DENIED`, `RATE_LIMITED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED`, `VALIDATION_FAILED` |
| `GET /api/v1/instruments/{instrumentId}` | `markets:read` | `GetInstrument` | `INSTRUMENT_NOT_FOUND`, `MARKETS_UNAVAILABLE`, `PERMISSION_DENIED`, `RATE_LIMITED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED` |
| `GET /api/v1/markets` | `markets:read` | `ListMarkets` | `MARKETS_UNAVAILABLE`, `PERMISSION_DENIED`, `RATE_LIMITED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED`, `VALIDATION_FAILED` |
| `GET /api/v1/markets/popular` | `markets:read` | `ListPopular` | `MARKETS_UNAVAILABLE`, `PERMISSION_DENIED`, `RATE_LIMITED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED` |
| `GET /api/v1/markets/{instrumentId}` | `markets:read` | `GetMarket` | `INSTRUMENT_NOT_FOUND`, `MARKETS_UNAVAILABLE`, `PERMISSION_DENIED`, `RATE_LIMITED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED` |
| `GET /api/v1/markets/{instrumentId}/bars` | `markets:read` | `GetBars` | `INSTRUMENT_NOT_FOUND`, `MARKETS_UNAVAILABLE`, `PERMISSION_DENIED`, `PLAN_REQUIRED`, `RATE_LIMITED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED`, `VALIDATION_FAILED` |
| `GET /api/v1/markets/{instrumentId}/trend-history` | `markets:read`, `FULL_HISTORY` | `GetTrendHistory` | `INSTRUMENT_NOT_FOUND`, `MARKETS_UNAVAILABLE`, `PERMISSION_DENIED`, `PLAN_REQUIRED`, `RATE_LIMITED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED`, `VALIDATION_FAILED` |
| `GET /api/v1/trends` | `markets:read` | `ListTrends` | `MARKETS_UNAVAILABLE`, `PERMISSION_DENIED`, `RATE_LIMITED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED` |
| `GET /api/v1/me/favorites` | `markets:read` | `ListFavorites` | `MARKETS_UNAVAILABLE`, `PERMISSION_DENIED`, `RATE_LIMITED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED` |
| `PUT /api/v1/me/favorites/{instrumentId}` | `markets:write` | `StarInstrument` | `FAVORITE_LIMIT_REACHED`, `INSTRUMENT_NOT_FOUND`, `MARKETS_UNAVAILABLE`, `PERMISSION_DENIED`, `RATE_LIMITED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED` |
| `DELETE /api/v1/me/favorites/{instrumentId}` | `markets:write` | `UnstarInstrument` | `MARKETS_UNAVAILABLE`, `PERMISSION_DENIED`, `RATE_LIMITED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED` |
| `GET /api/v1/watchlists` | `markets:read`, `STOCK_TRACKER` | `ListWatchlists` | `MARKETS_UNAVAILABLE`, `PERMISSION_DENIED`, `PLAN_REQUIRED`, `RATE_LIMITED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED` |
| `POST /api/v1/watchlists` | `markets:write`, `STOCK_TRACKER` | `CreateWatchlist` | `INSTRUMENT_NOT_FOUND`, `MARKETS_UNAVAILABLE`, `PERMISSION_DENIED`, `PLAN_REQUIRED`, `RATE_LIMITED`, `RECORD_DELETED`, `RECORD_ID_TAKEN`, `TOKEN_EXPIRED`, `UNAUTHENTICATED`, `VALIDATION_FAILED`, `WATCHLIST_LIMIT_REACHED` |
| `PUT /api/v1/watchlists/{watchlistId}` | `markets:write`, `STOCK_TRACKER` | `EditWatchlist` | `INSTRUMENT_NOT_FOUND`, `MARKETS_UNAVAILABLE`, `PERMISSION_DENIED`, `PLAN_REQUIRED`, `RATE_LIMITED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED`, `VALIDATION_FAILED`, `WATCHLIST_NOT_FOUND` |
| `DELETE /api/v1/watchlists/{watchlistId}` | `markets:write`, `STOCK_TRACKER` | `DeleteWatchlist` | `MARKETS_UNAVAILABLE`, `PERMISSION_DENIED`, `PLAN_REQUIRED`, `RATE_LIMITED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED`, `WATCHLIST_NOT_FOUND` |
| `GET /api/v1/price-alerts` | `markets:read`, `STOCK_TRACKER` | `ListPriceAlerts` | `MARKETS_UNAVAILABLE`, `PERMISSION_DENIED`, `PLAN_REQUIRED`, `RATE_LIMITED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED` |
| `POST /api/v1/price-alerts` | `markets:write`, `STOCK_TRACKER` | `CreatePriceAlert` | `ALERT_ALREADY_REACHED`, `ALERT_LIMIT_REACHED`, `ALERT_NOT_AVAILABLE`, `INSTRUMENT_NOT_FOUND`, `MARKETS_UNAVAILABLE`, `PERMISSION_DENIED`, `PLAN_REQUIRED`, `RATE_LIMITED`, `RECORD_DELETED`, `RECORD_ID_TAKEN`, `TOKEN_EXPIRED`, `UNAUTHENTICATED`, `VALIDATION_FAILED` |
| `PUT /api/v1/price-alerts/{alertId}` | `markets:write`, `STOCK_TRACKER` | `EditPriceAlert` | `ALERT_ALREADY_REACHED`, `ALERT_LIMIT_REACHED`, `ALERT_NOT_AVAILABLE`, `ALERT_NOT_FOUND`, `MARKETS_UNAVAILABLE`, `PERMISSION_DENIED`, `PLAN_REQUIRED`, `RATE_LIMITED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED`, `VALIDATION_FAILED` |
| `DELETE /api/v1/price-alerts/{alertId}` | `markets:write`, `STOCK_TRACKER` | `DeletePriceAlert` | `ALERT_NOT_FOUND`, `MARKETS_UNAVAILABLE`, `PERMISSION_DENIED`, `PLAN_REQUIRED`, `RATE_LIMITED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED` |

The list takes `class`, `crypto` or `stocks`; `q`, a `SearchText`; `limit`, 1 to 50, 20 by
default; and `after`, the cursor of the page before. A `q` or a `class` that breaks its rule, or an
`after` that is not a canonical UUID, is a field of `VALIDATION_FAILED` (R5, R6). An instrument
answers `{ id, symbol, name, class, currency, onboardingCode }` alone (R11): the last is the code of
onboarding's crypto that names it, by which the app finds the instruments of a person's cryptos, or
`null` (BAR-36 plan R9).

Mercados' list takes the same query, 50 a page by default. Each of its items, and of the popular
ones, is the `instrument`, its `delistedAt`, `null` while listed, its `quote` or `null`, and its
`sparkline`. A quote is the `MarketQuote` of the realtime gateway, field for field, and shows however
old it is, with its `at`. An instrument's page has no sparkline, but `favorite`, whether the
person starred it, `headlines`, its 3 newest, and `sources`: whom its prices and its headlines are
owed to, which the composition root takes from the providers. A headline is its `title`, `link`,
`publishedAt`, `section` or `null`, and `source`, the name `sources` gives it; the source is credited
only when the page shows one (BAR-37 plan R7). Its `trend` is `{ rank, score, reasons, computedAt }`,
or `null` when the last ranking lacks the instrument or is 24 hours old, it was delisted since, or
it is ranked past the 8 first and the plan lacks `ALL_SUGGESTIONS` (BAR-38 plan R11 to R13).

The bars take `range`, required: `day`, 1 minute each; `week` and `month`, 1 hour; `year`, 1 day;
and `all`, every day there is, 1 day each while they reach back 1,000 days at most, today among them,
and 1 week each past that. With `month` alone goes `before`, a day of Bogotá: the hours of the 30 days
that end where it starts, up to tomorrow and at most 2 years back. A `before` that breaks its rule, or
comes with another range, is a field of `VALIDATION_FAILED`.
They answer the `currency`, the `interval`, `1m`, `1h`, `1d` or `1w`, and every bar at once, with no
cursor. `year`, `all` and `before` need `FULL_HISTORY`, without which the answer is `PLAN_REQUIRED`,
whether or not the instrument exists (BAR-36 plan R4; BAR-56 plan R1 to R3).

The trend history takes `range`, required: `week` and `month`, a point an hour; `year`, one a day of
Bogotá. It answers the `interval`, `1h` or `1d`; the `points`, the oldest first, each with
`startsAt`, `rank` and `score`, a day's being its best rank and the highest score it had there; and
always `disclaimer`, `INFORMATIONAL_ONLY`. An hour or a day in which the instrument was not ranked has
no point (BAR-56 plan R7).

The trends answer `items`, each the `instrument`, its `quote` and its `sparkline` as Mercados' list has
them, with its `rank`, its `score` and its `reasons`; `more`; `computedAt`, `null` when nothing is
ranked or the last ranking is 24 hours old (BAR-38 plan R12); `sources`; and always `disclaimer`, `INFORMATIONAL_ONLY` (ADR-0022; BAR-38 plan R8). The realtime
gateway sends the top 8 on `trends` when their order changes.

The favourites answer `items` in the shape of Mercados' list, the newest star first, 50 at most and
so with no cursor. A star and its removal answer `data: null`, and done twice they change nothing. A
person deleted since their token was signed is answered `MARKETS_UNAVAILABLE` when they star, as
capital's creates answer them.

The lists answer `lists`, in the order they were made, each `{ id, name, instrumentIds }` with the ids
in the person's order; `instruments`, each instrument of the lists once, by name, in the shape of
Mercados' list; and `sources`. A person has at most 10, each of at most 50 instruments, delisted ones
included, and of a name of 1 to 40 characters, which two may share. A change sends the list whole. Ten
lists of the whole catalog, of 62 instruments, take about 17 KB compressed.

The price alerts answer `items`, the newest made first, 200 at most and so with no cursor: each
`{ id, instrument, price, direction, state, firedAt }`. `direction` is `above` or `below`, judged from
the quote when the alert is turned on; `state` is `waiting`, or `fired` with its `firedAt`. A change
takes a `price`, the same or another, is judged as a new alert and turns it on again from then. The
instrument must have a live price, or the answer is `ALERT_NOT_AVAILABLE`, and a quote of the last 15
minutes, or it is `MARKETS_UNAVAILABLE`; at the price already, it is `ALERT_ALREADY_REACHED`. At most
50 wait and 200 are kept, the fired ones included.

A list and an alert are made once under the `id` the app gives them (ADR-0056): 201 the first time, 200
on a repeat with the record as it is now, whatever would refuse a first try. Whoever loses Pro keeps
them, and reaches them again on coming back; `barras-ingest`'s job `check_price_alerts` fires those of
whoever is on Pro, each minute, and tells them (BAR-57 plan R6 to R10).

## Use cases

Each holds its ports as public fields, `ScoreTrends` aside, which `new` makes, and has one
`execute`. Every failure of a store or of the publisher is `MARKETS_UNAVAILABLE`, and every failure
of the source `MARKET_SOURCE_FAILED`.

- `ListInstruments`: a page of the listed instruments that pass the filter, by name then id, with
  the cursor of the next page when there is one.
- `GetInstrument`: the listed instrument with an id. A delisted one answers `INSTRUMENT_NOT_FOUND`,
  as an id no instrument has does.
- `ListMarkets`: the same page as `ListInstruments`, asked the same way, each instrument with its
  latest quote and its sparkline, the closes of its last 24 hourly bars.
- `ListPopular`: the 10 listed cryptos of most quote volume over 24 hours, of those with a quote in
  force. The volumes are compared as they stand, since every listed crypto is priced in dollars, which
  a test of the migrated catalog holds (BAR-36 plan R2).
- `GetMarket`: one instrument, listed or delisted, with its latest quote, its trend, none when the
  last ranking lacks it or is 24 hours old, it was delisted, or its rank is past
  what the plan shows, whether the person starred
  it, its newest headlines, and the attributions of what it shows. The headlines are read beside the
  rest, and a read of them that fails is `MARKETS_UNAVAILABLE`; an unknown id is not found all the same.
- `GetBars`: the bars of an instrument, listed or delisted, of a `Chart`, in its currency. It judges
  the plan, then the day a past month ends at, and both before it reads anything.
- `GetTrendHistory`: where an instrument, listed or delisted, was in the trends over a range back from
  now. Its route asks for the plan.
- `GetPrices`: of each instrument given, its source, its price in force, if any, and what it closed each day
  given at, in one read. No route calls it: capital values with it what a person holds (ADR-0049).
- `GetDayCloses`: what each instrument closed a day of Bogotá at, by its last minute bar of the 7 days that end with
  it.
  Capital's job records a day with it, just after it ends (ADR-0049).
- `ListFavorites`: the instruments the person starred, the newest star first, delisted ones included.
- `StarInstrument`: stars a listed instrument at the clock's time, 50 a person at most. One starred
  already stays as it is, at the limit and delisted too.
- `UnstarInstrument`: removes the star, if there is one.
- `ListWatchlists`: the person's lists, and each instrument they hold once, with the attributions.
- `CreateWatchlist`, `EditWatchlist`, `DeleteWatchlist`: a list made once, changed whole and deleted for
  good.
- `ListPriceAlerts`: the person's alerts, those that wait and those that fired.
- `CreatePriceAlert`: judges the price by the instrument's quote and makes the alert once. What refuses
  it goes to the store in the `Attempt`, so that a repeat is found first.
- `EditPriceAlert`: judges a price the same way and turns the alert on again.
- `DeletePriceAlert`: deletes an alert for good.
- `CheckPriceAlerts`: a run of `check_price_alerts`. It reads the alerts reached, leaves those of whoever
  is not on Pro waiting, and takes the others 100 at a time: it marks them as fired, then sends the
  notice of each that it marked. An alert is marked first, so that no failure tells anybody twice: a
  notice that fails is lost, and counted by its code. It begins no batch once its caller says to stop,
  nor after one of which no notice was sent and one failed: what is left still waits, and the next run
  finds it (BAR-57 plan R6, R8 to R10). A batch of which nothing was sent, and whose every failure is the
  push service refusing our credentials, is put back to wait: surely nobody was told.
- `ListTrends`: the trends, the same list for everyone: the 8 first of the last ranking, and with
  `ALL_SUGGESTIONS` 50 at most, each instrument with its quote, its sparkline, its rank, its score
  and its reasons. `more` says for both whether others were ranked. It answers when the ranking was
  computed, none when it is empty, and the attributions of the prices (BAR-32 spec §3.11). A ranking
  24 hours old or older counts as none (BAR-38 plan R12).

Those of the quotes and the bars (BAR-34 plan S4), `ListAliases` and `ScoreTrends` are for `barras-ingest`. They log nothing: each
answers what was left out, for its caller to log by its code.

- `ListSourcedInstruments`: the listed instruments a source prices, by symbol.
- `ListAliases`: every alias of every listed instrument, for the news feed to tag its headlines with
  (BAR-32 spec §3.2).
- `ReadTicker`: the entry of each instrument in the source's ticker, and the symbols of those
  missing from it, `MARKET_PAIR_MISSING`, and of those with a number refused,
  `MARKET_NUMBER_REFUSED`.
- `SaveQuotes`: the quotes that changed, in one write; none make no write.
- `PublishQuote`: one quote, with the instrument that gives its symbol and its currency.
- `RecordMinuteBars`: each pair's last 3 closed minutes, read one pair after the other and written
  at once (R4).
- `KeepBars`: reads what is stored before it writes anything; writes the last 3 hours and the last
  2 Bogotá days of each pair; then brings what is missing after the bars of each pair; then goes on
  with the first fill, the old minutes, hours and days, a page of each pair in turn, `OLD_PAGES` a run
  at most and none in the last 10 minutes of the hour (R5, R6; BAR-56 plan R4, R5). An interval whose stored bars end before those newest ones gets them
  from the mending alone, in order, since its last bar may be partial. A page that fails ends its
  interval for the run, never skipped, so a run cut anywhere leaves what the next one goes on from.
- `PruneBars`: deletes the bars too old to be kept, a delisted instrument's too, then the hours of the
  trends past 400 days, and answers how many of each there were. A failure of either stops not the
  other, and the run then fails.
- `ScoreTrends`: a run of the trends. It ranks every listed instrument quoted in the last 24 hours, by its
  move, its volume and its news of 24 hours, keeps the ranking in place of the last one, and
  publishes the top 8 when the instruments there, or their order, changed, on its first run, and while
  the last top is untold. A read that fails leaves the last ranking whole. A publish that fails does
  not fail the run: the answer says so, with the error, and the next run tells the top (BAR-38 plan R7). The job `trend_scores` runs it every minute.

The two that read bars answer a `BarsReport`: the pairs the source no longer knows, which fail
nothing; those of which a bar was left out, a number of it being refused, or its start between two
of the interval's; and those whose bars could not be read or written, each with its error, which
stop no other. A day that misses an hour because it was refused is left out too, since it would pass
for whole.

## Ports

- `InstrumentStore`: `page`, `listed`, `sourced` and `aliases`, each in one query, which answer listed
  instruments alone. `page` orders them by name, under Postgres's collation, then by id. Its text is found in the name
  or the symbol in any case, as a plain substring, with no accent folded. Its `after` is an
  instrument's id, listed or delisted, found before the filter: the page starts after that
  instrument's `(name, id)`, so that a list goes on after an instrument delisted since its last page,
  and an id of no instrument answers an empty page. It reads one instrument past the limit, which
  `instrument::page_of` turns into the kernel's `Page`, its cursor the last instrument's id.
  `listed` answers none for an id of no instrument or of a delisted one. `sourced` answers those a
  source prices, by symbol, each a `SourcedInstrument`; `aliases`, every alias, by its instrument's id
  and then by its text.
- `QuoteStore`: `save`, the latest quotes in one step; one older than the quote kept changes
  nothing. `prices`, for each instrument asked for, its quote's price when it is of after a time,
  and its close of each day of Bogotá asked for, that of its last hourly bar of the 7 days that end with it: one query,
  on the read pool, which steps back from the end of each day through the bars' key.
- `MarketStore`: Mercados' reads, each in one query over the catalog, the quotes and the bars: `page`;
  `popular`, given the time a quote must be after; and `one`, listed or delisted, with its trend.
- `FavoriteStore`: `list`, `is_starred`, `star`, which decides with `favorite::star` in one step that
  no other star of the person's crosses, and `unstar`. The adapter reads and writes on the primary,
  and holds the person's advisory lock while it counts.
- `LatestHeadlines`: `of`, the `LATEST_HEADLINES` newest headlines of an instrument, 3, none for an id
  of none. News keeps them, and the composition root bridges the two (BAR-32 spec §3.2).
- `HeadlineCounts`: `since`, how many headlines published after a time name each instrument. News
  keeps them, and the composition root bridges the two (BAR-32 spec §3.2).
- `WatchlistStore`: `list`, the lists and the instruments they hold in two queries; `create`, which
  decides with `watchlist::may_add`, and `edit` and `delete`.
- `PriceAlertStore`: `list`, `find`, `create`, which decides with `price_alert::may_add`, `turn_on`, which
  decides with `price_alert::may_wait`, and `delete`. Both count under one lock of the person's.
- `ReachedAlertStore`: `reached`, the waiting alerts that a minute bar reached since they were turned on,
  in one query; `fire`, which marks those that still wait since the same moment and answers which, in
  one step that waits for no other; `put_back`, which makes those marked at a time wait again.
- `TrackerPlans`: whose plan has the alerts, in one query, and `AlertNotices`, which sends the notices.
  Billing and settings know; `apps/ingest/src/price_alerts.rs` bridges them.
- `TrendStore`: `activity`, what a score is made from but the news, of each listed instrument whose
  quote is of after a time, in one query; `replace`, the ranking in place of the last one, and as its
  hour's when that has none, in one step that no other replacement crosses, answering the last top;
  `list`, the first of the ranking, without those delisted since; `history`, an instrument's place in
  each hour or day of a span, in one query (BAR-56 plan R7); and `prune_history`, the hours before a
  time (BAR-38 plan R4 to R6).
- `TrendPublisher`: `publish`, the top, to everyone who subscribes to the trends. `barras-ingest`
  sends it through Valkey, as the realtime gateway's `TrendsTop`.
- `BarStore`: `save`, many bars in one step, each in place of the one of its key; `coverage`, of
  each instrument and interval the oldest, and the newest before a recent
  hole (R6), in one query; `series`, an instrument's bars of an interval in a span, with its
  currency, or none when no instrument has the id; `whole_series`, every day of it, by weeks once the
  oldest is too far back, in one query; `closes`, the
  close of each instrument's last bar of an interval within a day of Bogotá, in one query on the
  primary; `instruments`, those that have a bar; and `prune`, an instrument's bars
  of an interval before a time.
- `MarketSource`: `ticker`, every pair of the source; `bars`, a page of a pair's, or that the
  source has no such pair, which is an answer and no failure; and `connect`, a `TradeStream` whose
  `next` gives the next trade, or none once the source closed it. What it left out because a number
  was refused, it names.
- `QuotePublisher`: `publish`, the tick and the latest value in one call.

The fakes, in memory and able to fail, are in `src/testing.rs` and `src/testing/`, behind the
`testing` feature. `FakeQuotes`, `FakeBars`, `FakeSource` and `FakeQuotePublisher` are those of the
quotes and the bars, with `sample_quote` and `sample_bar`. The catalog's is `FakeInstruments`,
which keeps listed and delisted instruments and pages them as the adapter does, by Rust's order of
bytes where Postgres orders by its collation, so a test that pages by name gives names on which the
two agree; with `sample`, an instrument under a new id, `alias`, a name of one, and `sourced`, the same as its source prices
it. `FakeMarkets` is
Mercados over the fakes of the catalog, the quotes and the bars, and `FakeFavorites` each person's
stars over it, `FakeWatchlists` each person's lists. `FakePriceAlerts` holds the alerts, and its
`fire` marks one as the job does. `FakeReachedAlerts`, `FakeTrackerPlans` and `FakeAlertNotices` are those of the job, with `reached_alert`. `FakeLatestHeadlines` holds the headlines a test gives each instrument, as
`sample_headline` makes them. `FakeMarkets` is the `TrendStore` too, over what it holds, with
`FakeHeadlineCounts` and `FakeTrendPublisher` for a run. Each has an `Outage`, `FakeMarkets` that of its catalog.

## Domain

- `Instrument`: its id, the kernel's `InstrumentId`, its symbol, its name, its class, its
  currency, the kernel's `Currency`, and its `OnboardingCode`, when it has one. Its fields are public: each holds its own rule, and no rule
  binds two of them.
- `SourcedInstrument`: a listed instrument as its source's feed needs it: its id, symbol and
  currency, and its pair, the source's name of it, such as `btcusd`.
- `Symbol`: 1 to 32 characters of `A-Z 0-9 . - _`, as `BTC-USD` or `PFCIBEST`, read as it is,
  neither trimmed nor put in upper case (BAR-32 spec §3.4).
- `Alias`: 1 to 64 characters of `a-z 0-9`, words joined by one space, as `grupo exito`; and
  `InstrumentAlias`, one with the id of the instrument it names. An alias may name two.
- `OnboardingCode`: 1 to 32 characters of `a-z 0-9`, as `btc`. Settings holds which codes there are,
  and a CHECK of the table the same but `other` (BAR-36 plan R9).
- `InstrumentClass`, a catalog of the kernel's `FixedCode` (ADR-0042): `crypto` and `stocks`, held
  to its codes by the kernel's `assert_catalog`.
- `SearchText`: what a person types to find an instrument, trimmed, 1 to 64 characters, none of
  them a control character (R6).
- `InstrumentFilter`: an optional class and an optional text; the default keeps every instrument.
- `QuotedInstrument`: an instrument, when it was delisted, its source's code and its latest quote;
  `MarketListing`: the same with its sparkline, an item of the lists of Mercados; and `Attribution`:
  whom a source's prices are owed to, which `SourceAttributions` finds by the source's code.
- `MarketHeadline`: a headline as an instrument's page shows it, with its `Attribution`;
  `market_headline::credit` adds each source shown to those credited, once.
- `favorite::star`: whether a star is new, kept already or refused, from what the store holds:
  `FAVORITE_LIMIT` is 50, and only a listed instrument takes a new star.
- `instrument::page_of`: the page that a store's read makes, with the cursor of the next when one
  instrument more was read.

The quotes and the bars (BAR-34 plan S2), all pure, none of them reading a clock:

- `MarketNumber`: a volume or a figure of 24 hours, 0 or more, under 10^18, with at most 18
  decimals and 28 significant digits; and `MarketPrice`, the same over 0 (R12).
- `MarketChange`: a signed percent, always at 2 places, a tie rounded away from zero (R2).
- `MarketQuote`: an instrument's price, its change, high, low and two volumes over 24 hours, and
  its time. It names its instrument by id alone. `MarketQuote::quote_volume` is the volume times its
  average price, through the kernel's `round_money`. It is in force
  while its time is less than 7 days before now: `in_force_at`, and `in_force_after`, the time a store
  compares with (BAR-36 plan R7).
- `InstrumentPrices`: an instrument's source, its `PriceInForce`, if any, and its `DayClose`s, one for each day
  asked for that closed by its hourly bars.
- `Trade` and `TickerEntry`: what the source says, read from its texts.
- `QuoteBook`: a feed run's quotes. It takes a trade or a ticker's entry, and answers the quote only
  when a figure other than its time changed. The price is the last trade of the current connection,
  or of an earlier one when it is later than the ticker's read, else the ticker's; the trades since
  the ticker's read widen its high and low, at most 64 kept for each (R2, R3). It refuses an event
  dated more than 5 minutes ahead of now, which it is given, or more than 7 days behind it.
- `Throttle`: at most one quote of an instrument every 250 ms, the newest (R11).
- `BarInterval`: `1m`, `1h` and `1d`, with how long each is kept; and `Bar`, whose open and close
  are between its low and its high; `InstrumentBar` is one with its instrument's id. `BarSeries` is
  what a chart draws: many `SeriesBar`s of one `SeriesInterval`, a `BarInterval` or the week, `1w`,
  which no bar is kept for, with their currency.
- `BarRange`: `day`, `week`, `month`, `year` and `all`, each with the feature it needs, if any.
- `Chart`: a range, or the month before a day; at a given time, the interval and the span of its bars,
  or that it is of every day (BAR-56 plan R1 to R3).
- `bogota_days`: the bars of Bogotá's days, built from hours (R5); and `closing_span_of`, the instants
  among which the last bar closes one.
- `BarCoverage`: from the oldest and the newest of the stored bars, the pages of the source that bring
  the missing ones (R6), back to `BarInterval::filled_from`: the 1,000th minute, the 2 years of hours
  that are kept, and every day since 2011-08-01 (BAR-56 plan R4).

The trends (BAR-32 spec §3.11; BAR-38 plan R1 to R4), pure too, and of no person:

- `trend::score`: from each instrument's `TrendSignals`, its `TrendActivity` and its headlines of 24
  hours, the `TrendRanking`: a score of 0 to 100, 40 points for the move, 40 for the surge and 20 for
  the news, each by the share of the other instruments with less, ties counting half; then the quote
  volume; then the symbol. The surge is the volume of 24 hours over that of an average day, both in
  the base, and 1 with fewer than 7 days. `trend_scores`, in the benches of `barras-ingest`, times it.
- `TrendReason`: `PRICE_UP` and `PRICE_DOWN` from a move of 5% on, `VOLUME_SURGE` from a surge of 2,
  `IN_THE_NEWS` from one headline. Each names what happened, never what to do (ADR-0022).
- `trend::surge_days`: the 30 days of Bogotá of the average, from 31 to 2 days before now (R2).
- `TrendsTop`: the 8 first of a ranking, which the channel `trends` tells.
- `Trend`: an instrument's rank, score and reasons as the last run left them, with its time; and
  `TrendListing`, a `MarketListing` with its trend, an item of the list; and `TrendingInstrument`, a
  `QuotedInstrument` with its trend, if any, as its page shows it.
- `trend::current_after`: 24 hours before now, after which a quote, a headline or a ranking counts
  (R12).
- `TrendRange`: `week`, `month` and `year`, each with its interval and the span of its points; and
  `TrendHistory`, many `TrendPoint`s, a start with a rank and a score (BAR-56 plan R7).
- `trend::oldest_hour_kept`: the hour 400 days before now, before which the history is pruned.

- `Watchlist`: a `WatchlistName` and `WatchedInstruments`, each instrument once and in order, whose
  `content` tells a repeat. `WATCHLIST_LIMIT` is 10 and `WATCHLIST_INSTRUMENT_LIMIT` 50.
- `PriceAlert`: its instrument, its `AlertLevel`, a price and an `AlertDirection`, and when it fired, which
  gives its `AlertState`. `price_alert::judge` says the direction from a `QuotedInstrument`.
  `WAITING_ALERT_LIMIT` is 50 and `ALERT_LIMIT` 200.
- `ReachedAlert`, an alert reached and what its notice says, and `AlertNotice`, that notice in Spanish and
  in English: the instrument's name, the alert's price and its currency, the number as each language
  writes it. `LOOKED_BACK_MINUTES`, 1,000, is how far back a run reads the minute bars.
- `claim`: the kernel's, with `may_be_new`, for the records the app names (ADR-0056).

## Errors

`MarketsError`, in `src/domain/errors.rs`: `INSTRUMENT_NOT_FOUND`; `PLAN_REQUIRED`, the kernel's
code, of a chart the plan lacks; `VALIDATION_FAILED`, of the day a past month ends at, whose field the
HTTP adapter names; `FAVORITE_LIMIT_REACHED`, 409, of the 51st star;
`WATCHLIST_NOT_FOUND` and `WATCHLIST_LIMIT_REACHED`, 404 and 409; `ALERT_NOT_FOUND`, 404, and
`ALERT_LIMIT_REACHED`, `ALERT_ALREADY_REACHED` and `ALERT_NOT_AVAILABLE`, 409; those of a record sent
under an id, `VALIDATION_FAILED`, `RECORD_ID_TAKEN` and `RECORD_DELETED`; the store's,
`MARKETS_UNAVAILABLE`; and the source's, `MARKET_SOURCE_FAILED`, which no route returns.

A domain type's constructor returns its own error, with no code, naming the rule broken and never
the input: `Symbol`'s is `SymbolError`, `Alias`'s `AliasError`, `OnboardingCode`'s `OnboardingCodeError`, `SearchText`'s `SearchTextError`, a number's
`MarketNumberError`, `QuoteBook`'s `QuoteRefused`, `Bar`'s `BarError`, `BarInterval`'s `BarIntervalError` and `TrendReason`'s `TrendReasonError`.

## Tables

It owns ten, and reads no other module's. The first two are the catalog, which the migrations
alone write and the Postgres adapter reads on the read pool; the next four, `barras-ingest` alone
writes, on the primary (BAR-34 plan S1), and Mercados, the charts, capital's prices and the trends read on the read pool; the last
four are the people's, which `barras-api` reads and writes, on the primary, and of which `barras-ingest` may only read the
alerts and mark them as fired:

- `barras.instruments`: one row per instrument, delisted ones included: its symbol, name, class and
  currency; the source that prices it and its symbol there, for a crypto alone (R3); its code in
  onboarding, for the five onboarding offers; and `delisted_at` once it leaves its source.
- `barras.instrument_aliases`: the names by which a headline may mention an instrument, which
  `ListAliases` answers (BAR-37).
- `barras.quotes_latest`: one row per instrument: its price, its change, high, low and two volumes
  over 24 hours, and the time the source gave them.
- `barras.market_bars`: one row per instrument, interval and start: the four prices and the volume.
- `barras.trends`: the last ranking, one row per instrument ranked: its rank, its score, the codes of
  its reasons and the run's time, replaced whole by each run.
- `barras.trend_history`: the score and the rank of each instrument in the first ranking of each
  hour, kept 400 days.
- `barras.favorites`: one row per person and instrument starred, with the time of the star. Its rows go
  with the person, by cascade (BAR-112).
- `barras.watchlists` and `barras.watchlist_items`: a person's lists, and the instruments of each in
  order.
- `barras.price_alerts`: what each person asked to be told of: the price, the direction, the state, when
  the alert was last turned on, before which no price fires it, and when it fired.
