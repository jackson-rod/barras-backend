//! The rules of a run (BAR-34 plan S5), on fakes of its ports and tokio's paused clock: each wait
//! is counted, and none is waited for.

use std::collections::VecDeque;
use std::future::pending;
use std::sync::Mutex;

use barras_markets::domain::bar_coverage::BarPage;
use barras_markets::domain::instrument::Instrument;
use barras_markets::domain::instrument_class::InstrumentClass::Crypto;
use barras_markets::domain::market_quote::InstrumentPrices;
use barras_markets::domain::ticker_entry::{TickerEntry, TickerTexts};
use barras_markets::domain::trade::Trade;
use barras_markets::ports::{SourceBars, SourceTicker, StreamedTrade};
use barras_markets::testing::{
    FakeBars, FakeInstruments, FakeQuotePublisher, FakeQuotes, sample, sample_bar,
};
use serde_json::Value;
use time::Date;
use time::macros::datetime;

use super::*;
use crate::tests::support::logged;

const START: OffsetDateTime = datetime!(2026-12-21 15:00 UTC);

fn seconds(count: u64) -> Duration {
    Duration::from_secs(count)
}

/// The time by tokio's clock, paused or not, from `START` on.
struct TestClock(Instant);

impl Clock for TestClock {
    fn now(&self) -> OffsetDateTime {
        START + self.0.elapsed()
    }
}

/// A clock that breaks a second after the start: for the desk's first trade, since the minutes read
/// it at the start and then after 10 seconds alone.
struct BreakingClock(Instant);

impl Clock for BreakingClock {
    fn now(&self) -> OffsetDateTime {
        assert!(self.0.elapsed() < seconds(1), "the clock breaks");
        START
    }
}

/// What a connection of the source does next. After its last step it stays open and quiet.
#[derive(Clone, Copy)]
enum Step {
    /// A trade of Bitcoin at this price.
    Trade(&'static str),
    /// A trade of Ether.
    Ether(&'static str),
    /// A trade of Bitcoin at this price, dated so many days after now.
    DaysAhead(&'static str, i64),
    /// A trade of a pair no instrument has.
    Unlisted,
    /// A trade of Bitcoin whose number was refused.
    Refused,
    Wait(u64),
    Close,
    Fail,
    Panic,
}

/// How the source answers a request for bars.
#[derive(Clone, Copy)]
enum Bars {
    /// The bars of the page, after so many seconds.
    After(u64),
    Fail,
    Panic,
}

/// A source that plays connections, one after another, and answers the ticker with Bitcoin's and
/// Ether's prices.
struct Scripted {
    clock: TestClock,
    /// A connection, or none for one that cannot be opened. Past the last, one that stays quiet.
    connections: Mutex<VecDeque<Option<Vec<Step>>>>,
    /// Each read's price of Bitcoin; none for a read that fails. Past the last, the last again.
    ticker: Mutex<VecDeque<Option<&'static str>>>,
    ether_is_missing: bool,
    bars: Bars,
    connected: Mutex<Vec<Instant>>,
    asked_for_bars: Mutex<Vec<(u64, String)>>,
}

fn source_failed() -> MarketsError {
    MarketsError::SourceFailed("the source is down".into())
}

fn entry(pair: &str, last: &str, at: OffsetDateTime) -> TickerEntry {
    let texts = TickerTexts {
        last,
        open_24h: "50",
        high_24h: "1000",
        low_24h: "1",
        volume_24h: "10",
        vwap_24h: "90",
    };
    TickerEntry::read(pair, texts, at).unwrap()
}

#[async_trait]
impl MarketSource for Scripted {
    async fn ticker(&self) -> Result<SourceTicker, MarketsError> {
        let price = {
            let mut reads = self.ticker.lock().unwrap();
            let next = *reads.front().unwrap();
            if reads.len() > 1 {
                reads.pop_front();
            }
            next.ok_or_else(source_failed)?
        };
        assert_ne!(price, "panic", "the ticker breaks");
        let at = self.clock.now();
        let mut entries = vec![entry("btcusd", price, at)];
        if !self.ether_is_missing {
            entries.push(entry("ethusd", "50", at));
        }
        Ok(SourceTicker {
            entries,
            refused: Vec::new(),
        })
    }

    async fn bars(&self, pair: &str, page: BarPage) -> Result<SourceBars, MarketsError> {
        let asked = (self.clock.0.elapsed().as_secs(), pair.to_owned());
        self.asked_for_bars.lock().unwrap().push(asked);
        match self.bars {
            Bars::After(time) => sleep(seconds(time)).await,
            Bars::Fail => return Err(source_failed()),
            Bars::Panic => panic!("the bars break"),
        }
        Ok(SourceBars::Found {
            bars: vec![sample_bar(page.interval, page.end)],
            refused: Vec::new(),
        })
    }

    async fn connect(&self, pairs: &[String]) -> Result<Box<dyn TradeStream>, MarketsError> {
        assert_eq!(pairs, ["btcusd", "ethusd"]);
        self.connected.lock().unwrap().push(Instant::now());
        let next = self.connections.lock().unwrap().pop_front();
        match next {
            None => Ok(Box::new(Playing(VecDeque::new(), self.clock.0))),
            Some(Some(steps)) => Ok(Box::new(Playing(steps.into(), self.clock.0))),
            Some(None) => Err(source_failed()),
        }
    }
}

struct Playing(VecDeque<Step>, Instant);

#[async_trait]
impl TradeStream for Playing {
    async fn next(&mut self) -> Result<Option<StreamedTrade>, MarketsError> {
        let dated = |pair, price, at| {
            let trade = Trade::read(pair, price, "1", at).unwrap();
            Ok(Some(StreamedTrade::Trade(trade)))
        };
        loop {
            let trade = |pair, price| dated(pair, price, TestClock(self.1).now());
            match self.0.pop_front() {
                Some(Step::Trade(price)) => return trade("btcusd", price),
                Some(Step::DaysAhead(price, days)) => {
                    return dated(
                        "btcusd",
                        price,
                        TestClock(self.1).now() + time::Duration::days(days),
                    );
                }
                Some(Step::Ether(price)) => return trade("ethusd", price),
                Some(Step::Unlisted) => return trade("dogeusd", "7"),
                Some(Step::Refused) => {
                    let pair = "btcusd".to_owned();
                    return Ok(Some(StreamedTrade::Refused { pair }));
                }
                Some(Step::Wait(time)) => sleep(seconds(time)).await,
                Some(Step::Close) => return Ok(None),
                Some(Step::Fail) => return Err(source_failed()),
                Some(Step::Panic) => panic!("the stream breaks"),
                None => pending().await,
            }
        }
    }
}

/// A Valkey or a Postgres that never answers, or whose adapter breaks.
#[derive(Clone, Copy)]
enum Broken {
    Hangs,
    Panics,
    /// Never answers, and panics as its call is dropped.
    PanicsOnceDropped,
}

struct PanicsOnDrop;

impl Drop for PanicsOnDrop {
    fn drop(&mut self) {
        panic!("the adapter breaks as it is dropped");
    }
}

impl Broken {
    async fn answer(self) -> Result<(), MarketsError> {
        match self {
            Self::Hangs => pending().await,
            Self::Panics => panic!("the adapter breaks"),
            Self::PanicsOnceDropped => {
                let _breaks = PanicsOnDrop;
                pending().await
            }
        }
    }
}

#[async_trait]
impl QuotePublisher for Broken {
    async fn publish(&self, _: &SourcedInstrument, _: &MarketQuote) -> Result<(), MarketsError> {
        self.answer().await
    }
}

#[async_trait]
impl QuoteStore for Broken {
    async fn save(&self, _: &[MarketQuote]) -> Result<(), MarketsError> {
        self.answer().await
    }

    async fn prices(
        &self,
        _: &[InstrumentId],
        _: &[Date],
        _: OffsetDateTime,
    ) -> Result<Vec<InstrumentPrices>, MarketsError> {
        panic!("the feed reads no price")
    }
}

/// A Postgres that takes a second to write.
struct Slow(Arc<FakeQuotes>);

#[async_trait]
impl QuoteStore for Slow {
    async fn save(&self, quotes: &[MarketQuote]) -> Result<(), MarketsError> {
        sleep(seconds(1)).await;
        self.0.save(quotes).await
    }

    async fn prices(
        &self,
        instruments: &[InstrumentId],
        days: &[Date],
        quoted_after: OffsetDateTime,
    ) -> Result<Vec<InstrumentPrices>, MarketsError> {
        self.0.prices(instruments, days, quoted_after).await
    }
}

/// A feed of Bitcoin and Ether on fakes. A test changes what it needs before it runs it.
struct Fixture {
    bitcoin: Instrument,
    ether: Instrument,
    instruments: Arc<FakeInstruments>,
    source: Scripted,
    published: Arc<FakeQuotePublisher>,
    quotes: Arc<FakeQuotes>,
    bars: Arc<FakeBars>,
    clock_breaks: bool,
}

fn fixture(connections: impl IntoIterator<Item = Vec<Step>>) -> Fixture {
    let bitcoin = sample("BTC-USD", "Bitcoin", Crypto);
    let ether = sample("ETH-USD", "Ether", Crypto);
    Fixture {
        instruments: Arc::new(FakeInstruments::with([bitcoin.clone(), ether.clone()])),
        bitcoin,
        ether,
        source: Scripted {
            clock: TestClock(Instant::now()),
            connections: Mutex::new(connections.into_iter().map(Some).collect()),
            ticker: Mutex::new([Some("200")].into()),
            ether_is_missing: false,
            bars: Bars::After(0),
            connected: Mutex::default(),
            asked_for_bars: Mutex::default(),
        },
        published: Arc::default(),
        quotes: Arc::default(),
        bars: Arc::default(),
        clock_breaks: false,
    }
}

/// A feed that is built, and what its tests look at.
struct Built {
    feed: BitstampMarket,
    source: Arc<Scripted>,
}

impl Fixture {
    fn build(&mut self) -> Built {
        self.build_with(self.published.clone(), self.quotes.clone())
    }

    fn build_with(
        &mut self,
        publisher: Arc<dyn QuotePublisher>,
        quotes: Arc<dyn QuoteStore>,
    ) -> Built {
        let blank = fixture([]).source;
        let source = Arc::new(std::mem::replace(&mut self.source, blank));
        let start = source.clock.0;
        let clock: Arc<dyn Clock> = if self.clock_breaks {
            Arc::new(BreakingClock(start))
        } else {
            Arc::new(TestClock(start))
        };
        let ports = FeedPorts {
            instruments: self.instruments.clone(),
            clock,
            source: source.clone(),
            publisher,
            quotes,
            bars: self.bars.clone(),
        };
        Built {
            feed: BitstampMarket::new(ports, FeedSettings::default()),
            source,
        }
    }

    /// The prices of an instrument that were published, in order.
    fn prices(&self, instrument: &Instrument) -> Vec<String> {
        let published = self.published.published();
        published
            .iter()
            .filter(|(_, quote)| quote.instrument == instrument.id)
            .map(|(_, quote)| quote.price.decimal().to_string())
            .collect()
    }

    fn stored(&self, instrument: &Instrument) -> Option<String> {
        let quote = self.quotes.of(instrument.id)?;
        Some(quote.price.decimal().to_string())
    }
}

impl Built {
    /// Runs the feed until `meanwhile` ends, then cancels it.
    async fn run_during(&self, meanwhile: impl Future<Output = ()>) -> Result<(), JobError> {
        let cancel = CancellationToken::new();
        let (ran, ()) = tokio::join!(self.feed.run(cancel.clone()), async {
            meanwhile.await;
            cancel.cancel();
        });
        ran
    }

    async fn run_for(&self, time: u64) -> Result<(), JobError> {
        self.run_during(sleep(seconds(time))).await
    }

    /// The seconds from one connection to the next.
    fn gaps(&self) -> Vec<f64> {
        let connected = self.source.connected.lock().unwrap();
        connected
            .windows(2)
            .map(|pair| (pair[1] - pair[0]).as_secs_f64())
            .collect()
    }

    /// Whether every task of the run is gone: each holds the source, or an end of a channel whose
    /// other end does. The test and the feed hold it too.
    async fn no_task_is_left(&self) -> bool {
        // An aborted task is dropped once the runtime comes to it.
        sleep(Duration::from_millis(1)).await;
        Arc::strong_count(&self.source) == 2
    }
}

/// Builds a feed one task of which panics.
type Break = fn(&mut Fixture) -> Built;

/// The lines whose message is `message`.
fn lines_of<'a>(lines: &'a [Value], message: &str) -> Vec<&'a Value> {
    let with = |line: &&Value| line["fields"]["message"] == message;
    lines.iter().filter(with).collect()
}

#[tokio::test(start_paused = true)]
async fn the_first_ticker_gives_every_pair_its_quote_and_a_trade_moves_it() {
    let mut fixture = fixture([vec![Step::Wait(1), Step::Unlisted, Step::Trade("201.50")]]);
    let built = fixture.build();
    assert_eq!(built.feed.name(), "bitstamp_market");

    built.run_for(2).await.unwrap();

    assert_eq!(fixture.prices(&fixture.bitcoin), ["200", "201.5"]);
    assert_eq!(fixture.prices(&fixture.ether), ["50"]);
    // Only a trade of a listed pair is a quote.
    assert_eq!(fixture.published.published().len(), 3);
    assert!(built.no_task_is_left().await);
}

#[tokio::test(start_paused = true)]
async fn a_burst_of_trades_publishes_its_first_and_its_newest() {
    let burst = vec![
        Step::Wait(1),
        Step::Trade("201"),
        Step::Trade("202"),
        Step::Trade("203"),
    ];
    let mut fixture = fixture([burst]);

    fixture.build().run_for(2).await.unwrap();

    assert_eq!(fixture.prices(&fixture.bitcoin), ["200", "201", "203"]);
}

#[tokio::test(start_paused = true)]
async fn a_run_whose_instruments_cannot_be_read_fails() {
    let mut fixture = fixture([]);
    fixture.instruments.outage.set(true);

    let error = fixture.build().run_for(1).await.unwrap_err();

    assert_eq!(error.code(), "MARKET_FEED_FAILED");
}

#[tokio::test(start_paused = true)]
async fn a_run_cancelled_while_it_starts_stops() {
    let mut fixture = fixture([]);
    let built = fixture.build();
    let cancel = CancellationToken::new();
    cancel.cancel();

    built.feed.run(cancel).await.unwrap();

    assert!(fixture.published.published().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_ticker_that_fails_is_a_warning_and_the_next_read_30_seconds_later_mends_it() {
    let mut fixture = fixture([]);
    fixture.source.ticker = Mutex::new([None, Some("200"), None, Some("300")].into());
    let built = fixture.build();

    let (ran, _, lines) = logged(built.run_for(100)).await;

    ran.unwrap();
    // The second is the first again, a minute after the start.
    assert_eq!(fixture.prices(&fixture.bitcoin), ["200", "200", "300"]);
    let warned = lines_of(&lines, "the ticker was not read");
    assert_eq!(warned.len(), 2, "{lines:?}");
    for line in warned {
        assert_eq!(line["level"], "WARN");
        assert_eq!(line["fields"]["code"], "MARKET_SOURCE_FAILED");
    }
}

#[tokio::test(start_paused = true)]
async fn the_stream_connects_again_after_a_close_a_failure_and_a_connection_refused() {
    let mut fixture = fixture([]);
    fixture.source.connections = Mutex::new(
        [
            Some(vec![Step::Trade("201"), Step::Wait(1), Step::Close]),
            Some(vec![Step::Trade("202"), Step::Wait(1), Step::Fail]),
            None,
            Some(vec![Step::Trade("203")]),
        ]
        .into(),
    );
    let built = fixture.build();

    let (ran, _, lines) = logged(built.run_for(20)).await;

    ran.unwrap();
    assert_eq!(built.gaps().len(), 3);
    assert_eq!(fixture.stored(&fixture.bitcoin).unwrap(), "203");
    assert_eq!(lines_of(&lines, "the source closed the stream").len(), 1);
    let warned = lines_of(&lines, "the stream is not connected");
    assert_eq!(warned.len(), 2, "{lines:?}");
    assert_eq!(warned[0]["fields"]["code"], "MARKET_SOURCE_FAILED");
}

#[tokio::test(start_paused = true)]
async fn a_trade_of_a_connection_that_ended_gives_way_to_the_tickers_next_read() {
    let mut fixture = fixture([vec![Step::Trade("250"), Step::Wait(1), Step::Close]]);

    fixture.build().run_for(31).await.unwrap();

    // The trade's price while its connection lived, then the ticker's own.
    let prices = fixture.prices(&fixture.bitcoin);
    assert_eq!(prices.last().unwrap(), "200", "{prices:?}");
    assert!(prices.contains(&"250".to_owned()), "{prices:?}");
}

#[tokio::test(start_paused = true)]
async fn the_waits_to_connect_again_double_from_a_second_up_to_30() {
    let mut fixture = fixture(vec![vec![Step::Close]; 40]);
    let built = fixture.build();

    built.run_for(20 * 60).await.unwrap();

    let gaps = built.gaps();
    assert!(gaps.len() >= 40, "{gaps:?}");
    // tokio's timer rounds each wait up to the millisecond.
    for (gap, longest) in gaps.iter().zip([1.0, 2.0, 4.0, 8.0, 16.0]) {
        assert!(*gap <= longest + 0.002, "{gaps:?}");
    }
    assert!(gaps.iter().all(|gap| *gap <= 30.002), "{gaps:?}");
    // 35 draws up to 30 seconds, none past 16, would happen with a chance of 3 in 10^10.
    assert!(gaps.iter().any(|gap| *gap > 16.0), "{gaps:?}");
}

#[test]
fn a_connection_that_lived_60_seconds_starts_the_waits_over() {
    let healthy = FeedSettings::default().healthy_connection;

    assert_eq!(next_retry(0, Duration::ZERO, healthy), 1);
    assert_eq!(next_retry(6, seconds(59), healthy), 7);
    assert_eq!(next_retry(6, seconds(60), healthy), 1);
}

#[tokio::test(start_paused = true)]
async fn a_publish_that_fails_is_said_once_a_minute_and_stops_no_write() {
    // A trade every 10 seconds, for 110: each one moves the price.
    let prices = [
        "201", "202", "203", "204", "205", "206", "207", "208", "209", "210", "211",
    ];
    let steps = prices
        .iter()
        .flat_map(|price| [Step::Wait(10), Step::Trade(price)])
        .collect();
    let mut fixture = fixture([steps]);
    fixture.published.outage.set(true);
    let built = fixture.build();

    let (ran, _, lines) = logged(built.run_for(115)).await;

    ran.unwrap();
    assert_eq!(fixture.stored(&fixture.bitcoin).unwrap(), "211");
    let warned = lines_of(&lines, "a quote was not published");
    assert_eq!(warned.len(), 2, "{lines:?}");
    assert_eq!(warned[0]["level"], "WARN");
    assert_eq!(warned[0]["fields"]["code"], "MARKETS_UNAVAILABLE");
}

#[tokio::test(start_paused = true)]
async fn a_publish_that_fails_is_tried_again_a_second_later_unless_a_newer_quote_came() {
    let mut fixture = fixture([vec![Step::Wait(2), Step::Trade("201")]]);
    let built = fixture.build();
    let published = fixture.published.clone();
    published.outage.set(true);

    let meanwhile = async {
        sleep(Duration::from_millis(3_500)).await;
        published.outage.set(false);
        // Less than two pauses, and long before the quotes are published again.
        sleep(Duration::from_millis(1_900)).await;
    };
    let started = Instant::now();
    built.run_during(meanwhile).await.unwrap();

    assert_eq!(fixture.prices(&fixture.bitcoin), ["201"]);
    assert_eq!(fixture.prices(&fixture.ether), ["50"]);
    assert!(started.elapsed() < Duration::from_millis(5_500));
}

#[tokio::test(start_paused = true)]
async fn a_run_cancelled_between_two_tries_to_publish_waits_for_neither() {
    let mut fixture = fixture([]);
    fixture.published.outage.set(true);
    let built = fixture.build();
    let started = Instant::now();

    built
        .run_during(sleep(Duration::from_millis(1_500)))
        .await
        .unwrap();

    assert!(started.elapsed() < Duration::from_millis(1_600));
    assert!(built.no_task_is_left().await);
}

#[tokio::test(start_paused = true)]
async fn every_quote_is_published_again_each_minute_as_it_was_last() {
    let mut fixture = fixture([vec![Step::Wait(70), Step::Trade("201")]]);

    fixture.build().run_for(130).await.unwrap();

    // At the start, at 60 seconds, at the trade and at 120.
    assert_eq!(
        fixture.prices(&fixture.bitcoin),
        ["200", "200", "201", "201"]
    );
    assert_eq!(fixture.prices(&fixture.ether), ["50", "50", "50"]);
}

#[tokio::test(start_paused = true)]
async fn a_write_that_fails_keeps_its_quotes_unless_a_newer_one_came() {
    let mut fixture = fixture([vec![Step::Wait(7), Step::Trade("201")]]);
    let built = fixture.build();
    let quotes = fixture.quotes.clone();
    quotes.outage.set(true);

    // The write at 5 seconds fails, Bitcoin trades at 7, and the write at 10 succeeds.
    let meanwhile = async {
        sleep(seconds(9)).await;
        assert!(quotes.of(fixture.bitcoin.id).is_none());
        quotes.outage.set(false);
        sleep(seconds(2)).await;
        assert_eq!(fixture.stored(&fixture.bitcoin).unwrap(), "201");
        assert_eq!(fixture.stored(&fixture.ether).unwrap(), "50");
    };
    let (ran, _, lines) = logged(built.run_during(meanwhile)).await;

    ran.unwrap();
    let warned = lines_of(&lines, "the quotes were not written");
    assert_eq!(warned.len(), 1, "{lines:?}");
    assert_eq!(warned[0]["fields"]["code"], "MARKETS_UNAVAILABLE");
    assert_eq!(warned[0]["fields"]["quotes"], 2);
}

#[tokio::test(start_paused = true)]
async fn a_publisher_that_hangs_holds_up_no_trade_and_no_write() {
    let mut fixture = fixture([vec![Step::Wait(1), Step::Trade("201")]]);
    let quotes = fixture.quotes.clone();
    let built = fixture.build_with(Arc::new(Broken::Hangs), quotes);

    built
        .run_during(async {
            sleep(seconds(6)).await;
            assert_eq!(fixture.stored(&fixture.bitcoin).unwrap(), "201");
        })
        .await
        .unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_store_that_hangs_holds_up_no_trade_and_no_publish_and_the_run_ends_when_dropped() {
    let mut fixture = fixture([vec![Step::Wait(12), Step::Trade("201")]]);
    let published = fixture.published.clone();
    let built = fixture.build_with(published, Arc::new(Broken::Hangs));

    // As the runner aborts a run that outlives its grace: the write never lets it end.
    let dropped = tokio::time::timeout(seconds(20), built.run_for(15)).await;

    assert!(dropped.is_err());
    assert_eq!(fixture.prices(&fixture.bitcoin), ["200", "201"]);
    assert!(built.no_task_is_left().await);
}

#[tokio::test(start_paused = true)]
async fn a_cancelled_run_writes_what_it_holds_the_quotes_of_an_open_window_too() {
    // The second trade waits for the end of the first one's window, 250 ms later.
    let mut fixture = fixture([vec![Step::Wait(1), Step::Trade("201"), Step::Trade("202")]]);
    let built = fixture.build();

    built
        .run_during(async {
            sleep(Duration::from_millis(1_100)).await;
            assert!(fixture.stored(&fixture.bitcoin).is_none());
        })
        .await
        .unwrap();

    assert_eq!(fixture.stored(&fixture.bitcoin).unwrap(), "202");
    assert_eq!(fixture.stored(&fixture.ether).unwrap(), "50");
    assert!(built.no_task_is_left().await);
}

#[tokio::test(start_paused = true)]
async fn a_task_that_panics_as_the_run_is_cancelled_fails_it_once_the_quotes_are_written() {
    let mut fixture = fixture([]);
    // The last write is still going when the publisher breaks.
    let quotes = Arc::new(Slow(fixture.quotes.clone()));
    let built = fixture.build_with(Arc::new(Broken::PanicsOnceDropped), quotes);

    let error = built.run_for(1).await.unwrap_err();

    assert_eq!(error.code(), "MARKET_FEED_FAILED");
    assert_eq!(fixture.stored(&fixture.bitcoin).unwrap(), "200");
    assert_eq!(fixture.stored(&fixture.ether).unwrap(), "50");
    assert!(built.no_task_is_left().await);
}

#[tokio::test(start_paused = true)]
async fn a_task_that_ends_by_itself_fails_the_run_and_ends_the_others() {
    let mut tasks = JoinSet::new();
    let (held, mut dropped) = mpsc::channel::<()>(1);
    tasks.spawn(async {});
    tasks.spawn(async move {
        let _held = held;
        pending().await
    });

    let ended = join(tasks, &CancellationToken::new()).await;

    assert_eq!(ended.unwrap_err().code(), "MARKET_FEED_FAILED");
    assert!(dropped.recv().await.is_none());
}

#[tokio::test(start_paused = true)]
async fn a_task_that_panics_fails_the_run_and_leaves_no_other_running() {
    let breaks: [(&str, Break); 6] = [
        ("stream", |fixture| {
            fixture.source.connections = Mutex::new([Some(vec![Step::Panic])].into());
            fixture.build()
        }),
        ("ticker", |fixture| {
            fixture.source.ticker = Mutex::new([Some("200"), Some("panic")].into());
            fixture.build()
        }),
        ("minutes", |fixture| {
            fixture.source.bars = Bars::Panic;
            fixture.build()
        }),
        ("desk", |fixture| {
            let steps = vec![Step::Wait(2), Step::Trade("201")];
            fixture.source.connections = Mutex::new([Some(steps)].into());
            fixture.clock_breaks = true;
            fixture.build()
        }),
        ("publisher", |fixture| {
            let quotes = fixture.quotes.clone();
            fixture.build_with(Arc::new(Broken::Panics), quotes)
        }),
        ("writer", |fixture| {
            let published = fixture.published.clone();
            fixture.build_with(published, Arc::new(Broken::Panics))
        }),
    ];
    for (task, breaks) in breaks {
        let mut fixture = fixture([]);
        let built = breaks(&mut fixture);

        // Never cancelled: the run ends by itself.
        let ran = tokio::time::timeout(seconds(120), built.feed.run(CancellationToken::new()));
        let error = ran.await.expect(task).unwrap_err();

        assert_eq!(error.code(), "MARKET_FEED_FAILED", "{task}");
        assert!(built.no_task_is_left().await, "{task}");
    }
}

#[tokio::test(start_paused = true)]
async fn the_minutes_are_read_10_seconds_after_each_closes() {
    let mut fixture = fixture([]);
    let built = fixture.build();

    built.run_for(135).await.unwrap();

    let asked = built.source.asked_for_bars.lock().unwrap().clone();
    let bitcoin = |second| (second, "btcusd".to_owned());
    let ether = |second| (second, "ethusd".to_owned());
    assert_eq!(
        asked,
        [
            bitcoin(10),
            ether(10),
            bitcoin(70),
            ether(70),
            bitcoin(130),
            ether(130)
        ]
    );
    let stored = fixture.bars.of(fixture.bitcoin.id, BarInterval::Minute);
    let starts: Vec<_> = stored.iter().map(|bar| bar.starts_at()).collect();
    assert_eq!(
        starts,
        [
            datetime!(2026-12-21 14:59 UTC),
            datetime!(2026-12-21 15:00 UTC),
            datetime!(2026-12-21 15:01 UTC),
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn minutes_read_slowly_never_overlap_nor_queue() {
    let mut fixture = fixture([]);
    // Two pairs take 80 seconds: the read due at 70 comes due while the first still goes.
    fixture.source.bars = Bars::After(40);
    let built = fixture.build();

    built.run_for(260).await.unwrap();

    let asked = built.source.asked_for_bars.lock().unwrap().clone();
    let at: Vec<u64> = asked.iter().map(|(second, _)| *second).collect();
    assert_eq!(at, [10, 50, 130, 170, 250]);
}

#[tokio::test(start_paused = true)]
async fn minutes_that_cannot_be_read_or_written_are_warnings_and_are_read_again() {
    let mut unread = fixture([]);
    unread.source.bars = Bars::Fail;
    let built = unread.build();
    let (ran, _, lines) = logged(built.run_for(75)).await;
    ran.unwrap();
    let warned = lines_of(&lines, "bars could not be read or written");
    assert_eq!(warned.len(), 2, "{lines:?}");
    assert_eq!(warned[0]["fields"]["code"], "MARKET_SOURCE_FAILED");

    let mut unwritten = fixture([]);
    unwritten.bars.save_outage.set(true);
    let built = unwritten.build();
    let bars = unwritten.bars.clone();
    let (ran, _, lines) = logged(built.run_during(async {
        sleep(seconds(15)).await;
        bars.save_outage.set(false);
        sleep(seconds(60)).await;
    }))
    .await;
    ran.unwrap();
    let warned = lines_of(&lines, "the bars of the last minutes were not written");
    assert_eq!(warned.len(), 1, "{lines:?}");
    assert_eq!(warned[0]["fields"]["code"], "MARKETS_UNAVAILABLE");
    assert_eq!(bars.saves().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_pair_missing_from_the_ticker_or_refused_is_logged_once_and_no_line_names_a_price() {
    let steps = vec![
        Step::Refused,
        Step::Refused,
        // Read again, then refused again: at once, and a minute after the first line.
        Step::Trade("201.75"),
        Step::Refused,
        Step::Trade("201.75"),
        Step::Wait(60),
        Step::Refused,
        Step::Refused,
    ];
    let mut fixture = fixture([steps]);
    fixture.source.ether_is_missing = true;
    let built = fixture.build();

    let (ran, text, lines) = logged(built.run_for(100)).await;

    ran.unwrap();
    let left_out: Vec<_> = lines_of(&lines, "a pair was left out")
        .into_iter()
        .map(|line| {
            let field = |name: &str| line["fields"][name].as_str().unwrap().to_owned();
            [field("reading"), field("symbol"), field("code")].join(" ")
        })
        .collect();
    assert_eq!(
        left_out,
        [
            "ticker ETH-USD MARKET_PAIR_MISSING",
            "trades BTC-USD MARKET_NUMBER_REFUSED",
            "trades BTC-USD MARKET_NUMBER_REFUSED",
        ]
    );
    assert!(!text.contains("201.75"), "{text}");
}

#[tokio::test(start_paused = true)]
async fn a_pair_whose_figures_the_book_refuses_is_logged_once() {
    let mut fixture = fixture([]);
    // Its change over 24 hours, from 50, is past what a figure holds.
    fixture.source.ticker = Mutex::new([Some("999999999999999999")].into());
    let built = fixture.build();

    let (ran, _, lines) = logged(built.run_for(100)).await;

    ran.unwrap();
    let refused = lines_of(&lines, "a pair was left out");
    assert_eq!(refused.len(), 1, "{lines:?}");
    assert_eq!(refused[0]["fields"]["symbol"], "BTC-USD");
    assert_eq!(refused[0]["fields"]["code"], "MARKET_NUMBER_REFUSED");
    assert!(fixture.prices(&fixture.bitcoin).is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_trade_whose_figures_the_book_refuses_is_logged_and_the_quote_stands() {
    let mut fixture = fixture([vec![Step::Trade("999999999999999999"), Step::Ether("51")]]);
    let built = fixture.build();

    let (ran, _, lines) = logged(built.run_for(5)).await;

    ran.unwrap();
    assert_eq!(lines_of(&lines, "a pair was left out").len(), 1);
    assert_eq!(fixture.prices(&fixture.bitcoin), ["200"]);
    assert_eq!(fixture.prices(&fixture.ether), ["50", "51"]);
}

#[tokio::test(start_paused = true)]
async fn a_trade_whose_time_cannot_be_is_logged_and_the_next_quotes_are_still_written() {
    let steps = vec![
        Step::DaysAhead("999", 365_000),
        Step::DaysAhead("998", -8),
        Step::Wait(1),
        Step::Trade("201"),
    ];
    let mut fixture = fixture([steps]);
    let built = fixture.build();

    let (ran, _, lines) = logged(built.run_for(6)).await;

    ran.unwrap();
    let refused = lines_of(&lines, "a pair was left out");
    assert_eq!(refused.len(), 1, "{lines:?}");
    assert_eq!(refused[0]["fields"]["code"], "MARKET_NUMBER_REFUSED");
    assert_eq!(fixture.prices(&fixture.bitcoin), ["200", "201"]);
    assert_eq!(fixture.stored(&fixture.bitcoin).unwrap(), "201");
}

#[test]
fn the_next_read_of_the_minutes_is_after_now_and_never_the_last_again() {
    let after = seconds(10);
    let next = |now, last| next_minute_read(now, last, after);

    let first = datetime!(2026-12-21 15:07:10 UTC);
    assert_eq!(next(datetime!(2026-12-21 15:07:00 UTC), None), first);
    assert_eq!(next(datetime!(2026-12-21 15:07:09.9 UTC), None), first);
    let second = datetime!(2026-12-21 15:08:10 UTC);
    assert_eq!(next(first, None), second);
    // The timer rang a little before the clock came to the read.
    assert_eq!(
        next(datetime!(2026-12-21 15:07:09.999 UTC), Some(first)),
        second
    );
    // The read took longer than a minute: the one that came due meanwhile is let go.
    assert_eq!(
        next(datetime!(2026-12-21 15:08:40 UTC), Some(first)),
        datetime!(2026-12-21 15:09:10 UTC)
    );
    // The clock was set back: the reads follow it.
    assert_eq!(
        next(datetime!(2026-12-21 14:30:00 UTC), Some(first)),
        datetime!(2026-12-21 14:30:10 UTC)
    );
}

#[test]
fn the_times_of_the_binary_are_the_plans() {
    let settings = FeedSettings::default();

    assert_eq!(settings.between_ticker_reads, seconds(30));
    assert_eq!(settings.after_each_minute, seconds(10));
    assert_eq!(settings.between_writes, seconds(5));
    assert_eq!(settings.first_reconnection, seconds(1));
    assert_eq!(settings.longest_reconnection, seconds(30));
    assert_eq!(settings.before_publishing_again, seconds(1));
    assert_eq!(settings.between_republishes, seconds(60));
    assert_eq!(settings.between_publish_warnings, seconds(60));
}
