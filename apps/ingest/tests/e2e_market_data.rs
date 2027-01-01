//! The feed `bitstamp_market` and the jobs of the bars, in process, against containers of Postgres
//! and Valkey of each test's own and Bitstamp recorded (BAR-34 plan S5 to S7, Task 7): the ticker's
//! first quotes, a trade's tick before its write, the minutes, a connection again after a close, a
//! drop and a silence, a Valkey that is down, and each job's one run. The rules that take time, such
//! as the waits and the warnings, are the unit tests' of `market_feed`, on a paused clock.
//!
//! The recordings are written by the tests, in the shapes of the ones captured for the providers.
//! Their catalog lists Bitcoin and Ether alone, so that a recording names two pairs. The clock is
//! fixed, so that the requests for bars are known; the timers are the runtime's.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // integration test crate: every item is test code

mod support;

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::Duration;

use barras_adapter_http::Metrics;
use barras_adapter_http::bind;
use barras_adapter_http::testing::fetch;
use barras_adapter_jobs::{Feed, Job, JobError};
use barras_adapter_postgres::{
    BankRateRepository, DatabaseUrl, MarketsBarRepository, MarketsInstrumentRepository,
    MarketsQuoteRepository, MarketsTrendRepository, Pools, migrate,
};
use barras_adapter_providers::{
    BitstampRest, BitstampStream, ClientSettings, ProviderMetrics, SourceUrl, StreamSettings,
    StreamUrl, UserAgent,
};
use barras_adapter_redis::{Fanout, FanoutEvent, Tick, Valkey, ValkeyUrl};
use barras_ingest::market_bars::{KeepMarketBars, PruneMarketBars};
use barras_ingest::market_feed::{BitstampMarket, FeedPorts, FeedSettings};
use barras_ingest::market_source::BitstampSource;
use barras_ingest::quote_publisher::ValkeyQuotePublisher;
use barras_ingest::{Dependencies, build_app, serve};
use barras_kernel::FixedClock;
use barras_testkit::{
    PostgresContainer, RecordedSource, RecordedStream, SeedFolder, ValkeyContainer, closed_port,
};
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::macros::datetime;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep, timeout};
use tokio_util::sync::CancellationToken;

/// How long a test waits for what must come: far longer than any takes, on a busy machine.
const PATIENCE: Duration = Duration::from_secs(30);

/// A free port of the loopback interface, which the system picks.
const ANY_PORT: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);

/// A test's time, 10:07 in Bogotá.
const NOW: OffsetDateTime = datetime!(2026-12-21 15:07:30 UTC);

/// Longer than any test, for a timer that must not ring in one.
const NEVER: Duration = Duration::from_secs(60 * 60);

const BITCOIN: &str = "01a295e5-e000-7000-8000-0000000a0001";

/// The catalog's prices, from Postgres.
const PRICES: &str = "SELECT symbol, trim_scale(price) FROM barras.quotes_latest \
                      JOIN barras.instruments ON id = instrument_id ORDER BY symbol";

/// The times of a feed that a test need not wait for: it reads the ticker once, connects again at
/// once, reads no minute and writes nothing before it is cancelled.
fn settings() -> FeedSettings {
    FeedSettings {
        between_ticker_reads: NEVER,
        after_each_minute: NEVER,
        between_writes: NEVER,
        first_reconnection: Duration::from_millis(10),
        longest_reconnection: Duration::from_millis(50),
        ..FeedSettings::default()
    }
}

/// A migrated database whose catalog lists Bitcoin and Ether.
async fn database() -> (PostgresContainer, Pools) {
    let container = PostgresContainer::start().await;
    let url = DatabaseUrl::parse(container.url()).unwrap();
    migrate(&url).await.unwrap();
    container.psql(
        "UPDATE barras.instruments SET delisted_at = listed_at + interval '1 day' \
         WHERE symbol NOT IN ('BTC-USD', 'ETH-USD')",
    );
    let pools = Pools::new("barras-ingest", &url, &url, NonZeroU32::new(4).unwrap());
    (container, pools)
}

fn valkey_at(url: &str) -> Valkey {
    Valkey::new(&ValkeyUrl::parse(url).unwrap()).unwrap()
}

fn subscription(pair: &str) -> Value {
    json!({ "expect": {
        "event": "bts:subscribe",
        "data": { "channel": format!("live_trades_{pair}") }
    } })
}

/// A connection that takes the two subscriptions, then brings a trade of Bitcoin at `price`, if
/// there is one, and ends as `end` says.
fn connection(price: Option<&str>, end: &str) -> Value {
    let trade = price.map(|price| {
        let frame = json!({
            "event": "trade",
            "channel": "live_trades_btcusd",
            "data": {
                "id": 1, "type": 0,
                "price_str": price, "amount_str": "0.50000000",
                "microtimestamp": "1797865651250000"
            }
        });
        json!({ "send": frame.to_string() })
    });
    let steps: Vec<Value> = [subscription("btcusd"), subscription("ethusd")]
        .into_iter()
        .chain(trade)
        .collect();
    json!({ "steps": steps, "end": end })
}

/// A stream that plays `connections`, then quiet ones for as long as a test lasts.
async fn stream(name: &str, mut connections: Vec<Value>) -> RecordedStream {
    connections.extend(vec![connection(None, "silence"); 100]);
    let recording = json!({
        "origin": "Written by the test, in the shape of the recordings of wss://ws.bitstamp.net.",
        "connections": connections
    });
    let folder = SeedFolder::new(env!("CARGO_TARGET_TMPDIR"), name)
        .with("recording.json", recording.to_string());
    RecordedStream::start(folder.path().join("recording.json")).await
}

/// Bitstamp's API, which answers each of `exchanges`, a path with its query and a body, once. An
/// exchange without a body is a 404, and one whose body is `null` a 500.
async fn api(name: &str, exchanges: Vec<(String, Option<Value>)>) -> RecordedSource {
    let mut folder = SeedFolder::new(env!("CARGO_TARGET_TMPDIR"), name);
    let mut recorded = Vec::new();
    for (number, (target, body)) in exchanges.into_iter().enumerate() {
        let mut request = json!({ "method": "GET" });
        match target.split_once('?') {
            None => request["path"] = json!(target),
            Some((path, query)) => {
                request["path"] = json!(path);
                request["query"] = json!(query);
            }
        }
        let response = match body {
            None => json!({ "status": 404 }),
            Some(Value::Null) => json!({ "status": 500 }),
            Some(body) => {
                let file = format!("{number}.json");
                folder = folder.with(&file, body.to_string());
                json!({
                    "status": 200,
                    "headers": { "content-type": "application/json" },
                    "body": file
                })
            }
        };
        recorded.push(json!({ "request": request, "response": response }));
    }
    let recording = json!({
        "origin": "Written by the test, in the shape of the recordings of https://www.bitstamp.net.",
        "exchanges": recorded
    });
    let folder = folder.with("recording.json", recording.to_string());
    RecordedSource::start(folder.path().join("recording.json")).await
}

/// The ticker: Bitcoin at 88000.5 and Ether at 3000, up from 80000 and 2500.
fn ticker() -> (String, Option<Value>) {
    let line = |pair: &str, last: &str, open: &str| {
        json!({
            "timestamp": "1797865650", "pair": pair, "market": pair,
            "open": open, "open_24": open, "last": last,
            "high": "89000.00", "low": "2000.00", "volume": "10.00000000", "vwap": "2900.00",
            "bid": last, "ask": last, "side": "0", "percent_change_24": "1.00",
            "market_type": "SPOT"
        })
    };
    let lines = json!([
        line("BTC/USD", "88000.50", "80000.00"),
        line("ETH/USD", "3000.00", "2500.00"),
        // One that Barras does not list.
        line("ETH/EUR", "2600.00", "2500.00"),
    ]);
    ("/api/v2/ticker/".to_owned(), Some(lines))
}

/// The request for a page of bars, as the provider writes it.
fn page(pair: &str, step: u32, limit: u32, end: OffsetDateTime) -> String {
    let closed_alone = if step == 60 {
        "&exclude_current_candle=true"
    } else {
        ""
    };
    let end = end.unix_timestamp();
    format!("/api/v2/ohlc/{pair}/?step={step}&limit={limit}&end={end}{closed_alone}")
}

/// A page of bars that start at `starts`, each open at 2, high at 4, low at 1, close at 3 and
/// volume 1.5.
fn bars(starts: &[OffsetDateTime]) -> Option<Value> {
    let bars: Vec<Value> = starts
        .iter()
        .map(|start| {
            json!({
                "timestamp": start.unix_timestamp().to_string(),
                "open": "2.00", "high": "4.00", "low": "1.00", "close": "3.00",
                "volume": "1.50000000"
            })
        })
        .collect();
    Some(json!({ "data": { "pair": "BTC/USD", "ohlc": bars } }))
}

/// The bridge to Bitstamp at the two URLs. A stream ends after 2 seconds of silence, long before
/// its first heartbeat, which no recording of these holds.
fn bitstamp(api: &str, stream: &str) -> BitstampSource {
    let metrics = Metrics::new(barras_adapter_http::ServiceInfo {
        name: "barras-ingest",
        version: "test",
    })
    .unwrap();
    let metrics = ProviderMetrics::register(metrics.registry()).unwrap();
    let settings = StreamSettings {
        silence: Duration::from_secs(2),
        ..StreamSettings::default()
    };
    BitstampSource::new(
        BitstampRest::new(
            &SourceUrl::parse(api).unwrap(),
            &UserAgent::new("barras-ingest", "test").unwrap(),
            ClientSettings::default(),
            &metrics,
        )
        .unwrap(),
        BitstampStream::new(&StreamUrl::parse(stream).unwrap(), settings, &metrics).unwrap(),
    )
}

/// The feed on the database, `valkey` and `source`, at `now`.
fn feed(
    pools: &Pools,
    valkey: &Valkey,
    source: BitstampSource,
    now: OffsetDateTime,
    settings: FeedSettings,
) -> BitstampMarket {
    let ports = FeedPorts {
        instruments: Arc::new(MarketsInstrumentRepository::new(pools)),
        source: Arc::new(source),
        publisher: Arc::new(ValkeyQuotePublisher::new(valkey.clone())),
        quotes: Arc::new(MarketsQuoteRepository::new(pools)),
        bars: Arc::new(MarketsBarRepository::new(pools)),
        clock: Arc::new(FixedClock::new(now)),
    };
    BitstampMarket::new(ports, settings)
}

/// A feed that runs, until a test stops it.
struct Running {
    cancel: CancellationToken,
    run: JoinHandle<Result<(), JobError>>,
}

impl Running {
    fn start(feed: BitstampMarket) -> Self {
        let cancel = CancellationToken::new();
        let until = cancel.clone();
        let run = tokio::spawn(async move { feed.run(until).await });
        Self { cancel, run }
    }

    async fn stop(self) {
        self.cancel.cancel();
        timeout(PATIENCE, self.run)
            .await
            .expect("the run did not stop")
            .unwrap()
            .unwrap();
    }
}

/// The ticks published from now on.
async fn subscribed(valkey: &Valkey) -> Fanout {
    let mut fanout = valkey.fanout().unwrap();
    let first = timeout(PATIENCE, fanout.next()).await.unwrap().unwrap();
    assert!(matches!(first, FanoutEvent::Subscribed));
    fanout
}

/// The next ticks up to the first of `symbol` at `price`, that one included.
async fn ticks_until(fanout: &mut Fanout, symbol: &str, price: &str) -> Vec<Tick> {
    let read = async {
        let mut ticks = Vec::new();
        loop {
            if let FanoutEvent::Tick(tick) = fanout.next().await.unwrap() {
                let is_last = tick.symbol == symbol && tick.data["price"] == price;
                ticks.push(tick);
                if is_last {
                    return ticks;
                }
            }
        }
    };
    timeout(PATIENCE, read)
        .await
        .unwrap_or_else(|_| panic!("no tick of {symbol} at {price}"))
}

/// Waits until the latest quote kept of the tick's symbol is that tick.
async fn wait_for_latest(valkey: &Valkey, tick: &Tick) {
    let kept = async {
        loop {
            let latest = valkey.latest_values().quotes(&[&tick.symbol]).await;
            if latest.unwrap()[0].as_ref() == Some(tick) {
                return;
            }
            sleep(Duration::from_millis(10)).await;
        }
    };
    timeout(PATIENCE, kept)
        .await
        .unwrap_or_else(|_| panic!("the latest quote never was {tick:?}"));
}

/// Waits until `sql` prints `expected`.
async fn wait_for_rows(container: &PostgresContainer, sql: &str, expected: &str) {
    let deadline = Instant::now() + PATIENCE;
    loop {
        let printed = container.psql(sql);
        if printed == expected {
            return;
        }
        assert!(Instant::now() < deadline, "{sql} still prints: {printed}");
        sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn the_ticker_seeds_every_quote_and_a_trades_tick_comes_before_its_write() {
    let (container, pools) = database().await;
    let valkey_container = ValkeyContainer::start().await;
    let valkey = valkey_at(valkey_container.url());
    let mut fanout = subscribed(&valkey).await;
    let api = api("feed_seed_api", vec![ticker()]).await;
    let stream = stream(
        "feed_seed_stream",
        vec![connection(Some("89500.25"), "silence")],
    )
    .await;
    let source = bitstamp(&api.url(), stream.url());

    let running = Running::start(feed(&pools, &valkey, source, NOW, settings()));
    let ticks = ticks_until(&mut fanout, "BTC-USD", "89500.25").await;
    let written_by_then = container.psql(PRICES);
    // Kept right after its tick: a run cancelled between the two would keep the one before.
    wait_for_latest(&valkey, ticks.last().unwrap()).await;
    running.stop().await;

    // Ether trades nothing, so its quote is the ticker's.
    let ether = ticks.iter().find(|tick| tick.symbol == "ETH-USD").unwrap();
    assert_eq!(ether.at, datetime!(2026-12-21 15:07:30 UTC));
    assert_eq!(
        ether.data,
        json!({
            "price": "3000",
            "currency": "USD",
            "change24h": "20.00",
            "high24h": "89000",
            "low24h": "2000",
            "volume24h": "10",
            "quoteVolume24h": "29000",
            "at": "2026-12-21T15:07:30Z",
        })
    );
    // Bitcoin's takes the trade's price and time, and the trade widens the ticker's high.
    let bitcoin = ticks.last().unwrap();
    assert_eq!(bitcoin.at, datetime!(2026-12-21 15:07:31.25 UTC));
    assert_eq!(bitcoin.data["high24h"], "89500.25");
    assert_eq!(bitcoin.data["volume24h"], "10");
    // The tick came before any write; the cancelled run wrote what it held.
    assert_eq!(written_by_then, "");
    assert_eq!(container.psql(PRICES), "BTC-USD|89500.25\nETH-USD|3000");
    let latest = valkey.latest_values().quotes(&["ETH-USD"]).await.unwrap();
    assert_eq!(latest[0].as_ref(), Some(ether));
}

#[tokio::test]
async fn the_stream_connects_again_after_a_close_a_drop_and_a_silence() {
    let (container, pools) = database().await;
    let valkey_container = ValkeyContainer::start().await;
    let valkey = valkey_at(valkey_container.url());
    let mut fanout = subscribed(&valkey).await;
    let api = api("feed_reconnection_api", vec![ticker()]).await;
    // Played one after another, so the last one's trade comes only once the three before it ended.
    let stream = stream(
        "feed_reconnection_stream",
        vec![
            connection(Some("89001"), "close"),
            connection(Some("89002"), "drop"),
            connection(Some("89003"), "silence"),
            connection(Some("89004"), "silence"),
        ],
    )
    .await;
    let source = bitstamp(&api.url(), stream.url());

    let running = Running::start(feed(&pools, &valkey, source, NOW, settings()));
    ticks_until(&mut fanout, "BTC-USD", "89004").await;
    running.stop().await;

    assert_eq!(container.psql(PRICES), "BTC-USD|89004\nETH-USD|3000");
}

#[tokio::test]
async fn the_minutes_that_closed_are_written_10_seconds_after_the_last_one() {
    let (container, pools) = database().await;
    let valkey_container = ValkeyContainer::start().await;
    let valkey = valkey_at(valkey_container.url());
    let last = datetime!(2026-12-21 15:06 UTC);
    let minutes = [last - time::Duration::MINUTE, last];
    // The source no longer has Ether.
    let exchanges = vec![
        ticker(),
        (page("btcusd", 60, 3, last), bars(&minutes)),
        (page("ethusd", 60, 3, last), None),
    ];
    let api = api("feed_minutes_api", exchanges).await;
    let stream = stream("feed_minutes_stream", Vec::new()).await;
    let source = bitstamp(&api.url(), stream.url());
    // A tenth of a second before the read. The clock stands still, so the next one is a minute off.
    let now = datetime!(2026-12-21 15:07:09.9 UTC);
    let settings = FeedSettings {
        after_each_minute: FeedSettings::default().after_each_minute,
        ..settings()
    };

    let running = Running::start(feed(&pools, &valkey, source, now, settings));
    let written = "SELECT symbol, interval, to_char(starts_at AT TIME ZONE 'UTC', 'HH24:MI'), \
                   trim_scale(open), trim_scale(high), trim_scale(low), trim_scale(close), \
                   trim_scale(volume) FROM barras.market_bars \
                   JOIN barras.instruments ON id = instrument_id ORDER BY starts_at";
    wait_for_rows(
        &container,
        written,
        "BTC-USD|1m|15:05|2|4|1|3|1.5\nBTC-USD|1m|15:06|2|4|1|3|1.5",
    )
    .await;
    running.stop().await;
}

#[tokio::test]
async fn with_valkey_down_the_quotes_are_written_and_the_app_is_degraded() {
    let (container, pools) = database().await;
    let valkey = valkey_at(&format!("redis://127.0.0.1:{}", closed_port()));
    let api = api("feed_degraded_api", vec![ticker()]).await;
    let stream = stream(
        "feed_degraded_stream",
        vec![connection(Some("89500.25"), "silence")],
    )
    .await;
    let source = bitstamp(&api.url(), stream.url());
    let settings = FeedSettings {
        between_writes: Duration::from_millis(50),
        ..settings()
    };
    let mut dependencies = Dependencies::new(pools.clone()).unwrap();
    dependencies.valkey = Some(valkey.clone());
    dependencies
        .feeds
        .push(Arc::new(feed(&pools, &valkey, source, NOW, settings)));
    let app = build_app(dependencies).unwrap();
    let internal = bind("internal", ANY_PORT).await.unwrap();
    let internal_addr = internal.local_addr().unwrap();
    let (stop, stopped) = oneshot::channel::<()>();
    let serving = tokio::spawn(serve(app, internal, async move {
        let _ = stopped.await;
    }));

    wait_for_rows(&container, PRICES, "BTC-USD|89500.25\nETH-USD|3000").await;
    let health = fetch(internal_addr, "/health").await;
    stop.send(()).unwrap();
    let served = timeout(PATIENCE, serving).await.unwrap().unwrap();

    assert_eq!(health.status, 200);
    let health = health.json();
    assert_eq!(health["status"], "degraded");
    let reported: Vec<_> = health["dependencies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|one| {
            (
                one["name"].as_str().unwrap(),
                one["status"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(reported, [("postgres", "up"), ("valkey", "down")]);
    assert!(served.is_ok(), "{served:?}");
    // One run, which the shutdown stopped in time: a Valkey that is down never ended it.
    let runs = "SELECT outcome FROM barras.ingest_runs WHERE job = 'bitstamp_market'";
    assert_eq!(container.psql(runs), "succeeded");
}

#[tokio::test]
async fn market_bars_writes_the_bars_a_pair_has_and_warns_of_one_the_source_no_longer_knows() {
    let (container, pools) = database().await;
    let hour = |hour: i64| datetime!(2026-12-21 00:00 UTC) + time::Duration::hours(hour);
    // The pair was listed at 04:00, the last hour of the 20th in Bogotá.
    let hours: Vec<_> = (4..=15).map(hour).collect();
    let minute = datetime!(2026-12-21 15:06 UTC);
    let exchanges = vec![
        // The newest hours of each pair, then the first fill of the one the source has.
        (page("btcusd", 3_600, 50, hour(15)), bars(&hours)),
        (page("ethusd", 3_600, 50, hour(15)), None),
        (page("btcusd", 60, 1_000, minute), bars(&[minute])),
        (page("btcusd", 3_600, 1_000, hour(15)), bars(&hours)),
        (page("btcusd", 3_600, 1_000, hour(15 - 1_000)), bars(&[])),
        // 40 Bogotá days, the last with 11 hours so far; then the 40 before, which are empty.
        (page("btcusd", 3_600, 39 * 24 + 11, hour(15)), bars(&hours)),
        (
            page("btcusd", 3_600, 960, datetime!(2026-11-12 04:00 UTC)),
            bars(&[]),
        ),
    ];
    let api = api("market_bars_api", exchanges).await;
    let job = KeepMarketBars::new(
        Arc::new(MarketsInstrumentRepository::new(&pools)),
        Arc::new(bitstamp(
            &api.url(),
            &format!("ws://127.0.0.1:{}", closed_port()),
        )),
        Arc::new(MarketsBarRepository::new(&pools)),
        Arc::new(FixedClock::new(NOW)),
    );

    let (ran, lines) = support::logged(job.run(CancellationToken::new())).await;

    ran.unwrap();
    // The pools warn of a statement slower than 250 ms, as any is on a busy machine.
    let warned: Vec<_> = lines
        .iter()
        .filter(|line| line["level"] == "WARN" && line["target"] != "sqlx::query")
        .map(|line| {
            let field = |name: &str| line["fields"][name].as_str().unwrap_or_default().to_owned();
            (field("symbol"), field("code"))
        })
        .collect();
    assert_eq!(
        warned,
        [("ETH-USD".to_owned(), "MARKET_PAIR_MISSING".to_owned())]
    );
    let counts = "SELECT interval, count(*), min(starts_at) AT TIME ZONE 'UTC' \
                  FROM barras.market_bars GROUP BY interval ORDER BY interval";
    assert_eq!(
        container.psql(counts),
        "1d|2|2026-12-20 05:00:00\n1h|12|2026-12-21 04:00:00\n1m|1|2026-12-21 15:06:00"
    );
    // Today's day in Bogotá, from its 11 hours so far.
    let today = "SELECT trim_scale(open), trim_scale(high), trim_scale(low), trim_scale(close), \
                 trim_scale(volume) FROM barras.market_bars \
                 WHERE interval = '1d' AND starts_at = '2026-12-21 05:00:00+00'";
    assert_eq!(container.psql(today), "2|4|1|3|16.5");
}

/// The job on the database and a recording, its run at `NOW`.
async fn keep_bars(
    pools: &Pools,
    name: &str,
    exchanges: Vec<(String, Option<Value>)>,
) -> Result<(), JobError> {
    let api = api(name, exchanges).await;
    let job = KeepMarketBars::new(
        Arc::new(MarketsInstrumentRepository::new(pools)),
        Arc::new(bitstamp(
            &api.url(),
            &format!("ws://127.0.0.1:{}", closed_port()),
        )),
        Arc::new(MarketsBarRepository::new(pools)),
        Arc::new(FixedClock::new(NOW)),
    );
    job.run(CancellationToken::new()).await
}

#[tokio::test]
async fn a_first_fill_the_source_cuts_keeps_the_newest_bars_and_the_next_run_goes_on_from_there() {
    let (container, pools) = database().await;
    container.psql(
        "UPDATE barras.instruments SET delisted_at = listed_at + interval '1 day' \
         WHERE symbol = 'ETH-USD'",
    );
    let now = datetime!(2026-12-21 15:00 UTC);
    let minute = datetime!(2026-12-21 15:06 UTC);
    let today = datetime!(2026-12-21 05:00 UTC);
    let ago = |hours: i64| now - time::Duration::hours(hours);
    // Listed 45 days ago, at Bogotá's midnight: 1,091 hours with the one under way.
    let of_the_page = |end: OffsetDateTime, limit: i64| {
        let first = (end - time::Duration::hours(limit - 1)).max(ago(1_090));
        let hours =
            (0..=(end - first).whole_hours()).map(|hour| first + time::Duration::hours(hour));
        bars(&hours.collect::<Vec<_>>())
    };
    let hours = |end: OffsetDateTime, limit: u32| {
        let body = of_the_page(end, limit.into());
        (page("btcusd", 3_600, limit, end), body)
    };
    // The template asks three times for a page the source fails.
    let failing = |end, limit| vec![(page("btcusd", 3_600, limit, end), Some(Value::Null)); 3];
    let day = |days: i64| today - time::Duration::days(days) - time::Duration::HOUR;

    let mut first = vec![
        hours(now, 50),
        (page("btcusd", 60, 1_000, minute), bars(&[minute])),
        hours(now, 39 * 24 + 11),
    ];
    first.extend(failing(now, 1_000));
    first.extend(failing(day(39), 960));
    let cut = keep_bars(&pools, "first_fill_cut", first).await;

    let stored = "SELECT interval, count(*), min(starts_at) AT TIME ZONE 'UTC' \
                  FROM barras.market_bars GROUP BY interval ORDER BY interval";
    assert_eq!(cut.unwrap_err().code(), "MARKET_BARS_FAILED");
    assert_eq!(
        container.psql(stored),
        "1d|40|2026-11-12 05:00:00\n1h|3|2026-12-21 13:00:00\n1m|1|2026-12-21 15:06:00"
    );

    let before = (minute - time::Duration::MINUTE, bars(&[]));
    let second = vec![
        hours(now, 50),
        (page("btcusd", 60, 999, before.0), before.1),
        hours(ago(3), 1_000),
        hours(ago(1_003), 1_000),
        (page("btcusd", 3_600, 1_000, ago(2_003)), bars(&[])),
        hours(day(39), 960),
        (page("btcusd", 3_600, 960, day(79)), bars(&[])),
    ];
    keep_bars(&pools, "first_fill_gone_on_with", second)
        .await
        .unwrap();

    assert_eq!(
        container.psql(stored),
        "1d|46|2026-11-06 05:00:00\n1h|1091|2026-11-06 05:00:00\n1m|1|2026-12-21 15:06:00"
    );
}

#[tokio::test]
async fn prune_market_bars_deletes_the_minutes_past_30_days_and_the_hours_past_2_years() {
    let (container, pools) = database().await;
    container.psql(&format!(
        "INSERT INTO barras.market_bars \
             (instrument_id, interval, starts_at, open, high, low, close, volume) \
         SELECT '{BITCOIN}', interval, starts_at::timestamptz, 1, 1, 1, 1, 0 \
         FROM (VALUES ('1m', '2026-11-20 15:00:00+00'), ('1m', '2026-11-22 15:00:00+00'), \
                      ('1h', '2024-12-10 15:00:00+00'), ('1h', '2025-01-10 15:00:00+00'), \
                      ('1d', '2020-01-01 05:00:00+00')) AS bars (interval, starts_at)"
    ));
    container.psql(
        "INSERT INTO barras.bank_rates \
             (institution, product, min_days, max_days, cut_date, rate) \
         VALUES ('nu', 'savings', 0, NULL, '2025-11-10', 8), \
                ('nu', 'savings', 0, NULL, '2025-12-10', 8)",
    );
    container.psql(&format!(
        "INSERT INTO barras.trend_history (instrument_id, hour, score, rank) \
         VALUES ('{BITCOIN}', '2025-11-10 15:00:00+00', 50, 1), \
                ('{BITCOIN}', '2025-12-10 15:00:00+00', 50, 1)"
    ));
    let job = PruneMarketBars::new(
        Arc::new(MarketsBarRepository::new(&pools)),
        Arc::new(MarketsTrendRepository::new(&pools)),
        Arc::new(BankRateRepository::new(&pools)),
        Arc::new(FixedClock::new(NOW)),
    );

    let (ran, lines) = support::logged(job.run(CancellationToken::new())).await;

    ran.unwrap();
    let left = "SELECT interval, (starts_at AT TIME ZONE 'UTC')::date \
                FROM barras.market_bars ORDER BY interval";
    assert_eq!(
        container.psql(left),
        "1d|2020-01-01\n1h|2025-01-10\n1m|2026-11-22"
    );
    let line = lines
        .iter()
        .find(|line| line["fields"]["message"] == "the bars too old to be kept were deleted")
        .unwrap();
    assert_eq!(line["fields"]["deleted"], 2);
    assert_eq!(line["fields"]["trends"], 1);
    let hours = "SELECT (hour AT TIME ZONE 'UTC')::date FROM barras.trend_history";
    assert_eq!(container.psql(hours), "2025-12-10");
    let cuts = "SELECT cut_date FROM barras.bank_rates";
    assert_eq!(container.psql(cuts), "2025-12-10");
}
