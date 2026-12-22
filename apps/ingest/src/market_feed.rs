//! The feed `bitstamp_market` (BAR-34 plan R1 to R4, S5): each crypto's live quote, from Bitstamp's
//! trades and its ticker, published to Valkey as it changes, and again each minute, and written to
//! Postgres every 5 seconds, and the bars of the minutes that closed.
//!
//! A run is a task for each thing that waits, so that none waits on another's network: the stream,
//! the ticker, the minutes, the desk, which holds the book, the publisher and the writer. The
//! first two hand what they read to the desk through channels of a bounded size; the desk hands the
//! last two the newest quote of each instrument. Every decision is the domain's or a use case's: the
//! run owns the timers and the tasks alone.

mod desk;
mod waiting;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use barras_adapter_jobs::{Feed, JobError, backoff};
use barras_bootstrap::with_sources;
use barras_kernel::{AppError, Clock, InstrumentId};
use barras_markets::application::{
    ListSourcedInstruments, PublishQuote, ReadTicker, ReadTickerOutput, RecordMinuteBars,
    SaveQuotes,
};
use barras_markets::domain::bar_interval::BarInterval;
use barras_markets::domain::errors::MarketsError;
use barras_markets::domain::instrument::SourcedInstrument;
use barras_markets::domain::market_quote::MarketQuote;
use barras_markets::ports::{
    BarStore, InstrumentStore, MarketSource, QuotePublisher, QuoteStore, TradeStream,
};
use time::OffsetDateTime;
use tokio::sync::mpsc;
use tokio::task::{JoinError, JoinSet};
use tokio::time::{Instant, MissedTickBehavior, interval_at, sleep};
use tokio_util::sync::CancellationToken;

use crate::market_log::{AtMostEvery, LeftOut, NUMBER_REFUSED, PAIR_MISSING, warn_failed};
use desk::{Desk, StreamEvent};
use waiting::WaitingQuotes;

/// The source of the instruments the feed and the job `market_bars` read, as the catalog names it.
pub(crate) const SOURCE: &str = "bitstamp";

/// The code of a run that failed.
const MARKET_FEED_FAILED: &str = "MARKET_FEED_FAILED";

/// The trades read and not yet taken by the desk, which takes each at once.
const EVENTS_WAITING: usize = 1_024;

/// The outside systems of a run, and its clock.
#[derive(Clone)]
pub struct FeedPorts {
    pub instruments: Arc<dyn InstrumentStore>,
    pub source: Arc<dyn MarketSource>,
    pub publisher: Arc<dyn QuotePublisher>,
    pub quotes: Arc<dyn QuoteStore>,
    pub bars: Arc<dyn BarStore>,
    pub clock: Arc<dyn Clock>,
}

/// The times of a run. The binary takes the default; a test, which must not wait for real seconds,
/// its own.
#[derive(Debug, Clone, Copy)]
pub struct FeedSettings {
    /// From one read of the ticker to the next.
    pub between_ticker_reads: Duration,
    /// How long after a minute closes its bar is asked for: the source lacks it for its first
    /// seconds (BAR-34 plan R4).
    pub after_each_minute: Duration,
    /// From one write of the quotes that changed to the next.
    pub between_writes: Duration,
    /// The longest wait before the first connection again. Each one after doubles it.
    pub first_reconnection: Duration,
    pub longest_reconnection: Duration,
    /// A connection that lived this long starts those waits over.
    pub healthy_connection: Duration,
    /// The wait after a quote that was not published, before it or another is tried.
    pub before_publishing_again: Duration,
    /// From one time every quote is published again to the next: Valkey keeps nothing on disk, so
    /// one that restarted lacks the quote of each pair that has not moved since.
    pub between_republishes: Duration,
    /// The least time between two lines that say a quote was not published.
    pub between_publish_warnings: Duration,
}

impl Default for FeedSettings {
    fn default() -> Self {
        Self {
            between_ticker_reads: Duration::from_secs(30),
            after_each_minute: Duration::from_secs(10),
            between_writes: Duration::from_secs(5),
            first_reconnection: Duration::from_secs(1),
            longest_reconnection: Duration::from_secs(30),
            healthy_connection: Duration::from_secs(60),
            before_publishing_again: Duration::from_secs(1),
            between_republishes: Duration::from_secs(60),
            between_publish_warnings: Duration::from_secs(60),
        }
    }
}

/// The feed `bitstamp_market`. Its run fails when the instruments cannot be read, or when one of its
/// tasks ends before it is cancelled, as by a panic; the runner then starts another. Any other
/// failure is logged, and the run goes on.
pub struct BitstampMarket {
    ports: FeedPorts,
    settings: FeedSettings,
}

impl BitstampMarket {
    pub fn new(ports: FeedPorts, settings: FeedSettings) -> Self {
        Self { ports, settings }
    }
}

#[async_trait]
impl Feed for BitstampMarket {
    fn name(&self) -> &'static str {
        "bitstamp_market"
    }

    async fn run(&self, cancel: CancellationToken) -> Result<(), JobError> {
        let Some(started) = cancel.run_until_cancelled(self.start()).await else {
            return Ok(());
        };
        let run = started.map_err(|error| JobError::with_source(MARKET_FEED_FAILED, error))?;
        run.work(cancel).await
    }
}

/// A run whose instruments are read and whose desk holds the first quotes.
struct Run {
    ports: FeedPorts,
    settings: FeedSettings,
    instruments: Arc<[SourcedInstrument]>,
    desk: Desk,
    to_publish: Arc<WaitingQuotes>,
    to_write: Arc<WaitingQuotes>,
}

impl BitstampMarket {
    /// Reads the instruments, then the ticker, so that every pair has a quote before the stream
    /// brings its first trade (BAR-34 plan R3). A ticker that fails leaves that to its next read.
    async fn start(&self) -> Result<Run, MarketsError> {
        let list = ListSourcedInstruments {
            instruments: Arc::clone(&self.ports.instruments),
        };
        let instruments: Arc<[SourcedInstrument]> = list.execute(SOURCE).await?.into();
        let to_publish = Arc::new(WaitingQuotes::default());
        let to_write = Arc::new(WaitingQuotes::default());
        let mut desk = Desk::new(
            &instruments,
            Arc::clone(&self.ports.clock),
            to_publish.clone(),
            to_write.clone(),
        );
        let ticker = ReadTicker {
            source: Arc::clone(&self.ports.source),
        };
        if let Some(read) = read_ticker(&ticker, &instruments).await {
            desk.take_ticker(read);
        }
        Ok(Run {
            ports: self.ports.clone(),
            settings: self.settings,
            instruments,
            desk,
            to_publish,
            to_write,
        })
    }
}

impl Run {
    /// Runs the tasks until `cancel`, or until one of them ends before it. The set owns them, so
    /// none outlives the run, dropped or not.
    async fn work(self, cancel: CancellationToken) -> Result<(), JobError> {
        let Self {
            ports,
            settings,
            instruments,
            desk,
            to_publish,
            to_write,
        } = self;
        let (events, stream_events) = mpsc::channel(EVENTS_WAITING);
        let (reads, ticker_reads) = mpsc::channel(1);
        // Cancelled once the desk has ended, by a panic too: the last write takes the quotes it
        // handed over.
        let last_write = CancellationToken::new();
        let desk_ended = last_write.clone().drop_guard();

        let mut tasks = JoinSet::new();
        let desk = desk.run(stream_events, ticker_reads, cancel.clone());
        tasks.spawn(async move {
            let _desk_ended = desk_ended;
            desk.await;
        });
        tasks.spawn(write(
            SaveQuotes {
                quotes: ports.quotes,
            },
            to_write,
            settings.between_writes,
            last_write,
        ));
        let stream = follow_stream(
            Arc::clone(&ports.source),
            instruments.iter().map(|one| one.pair.clone()).collect(),
            settings,
            events,
        );
        tasks.spawn(until(cancel.clone(), stream));
        let ticker = ReadTicker {
            source: Arc::clone(&ports.source),
        };
        let ticker = follow_ticker(ticker, instruments.clone(), settings, reads);
        tasks.spawn(until(cancel.clone(), ticker));
        let record = RecordMinuteBars {
            source: ports.source,
            bars: ports.bars,
            clock: Arc::clone(&ports.clock),
        };
        let minutes = record_minutes(record, instruments.clone(), ports.clock, settings);
        tasks.spawn(until(cancel.clone(), minutes));
        let publish = PublishQuote {
            publisher: ports.publisher,
        };
        let publish = publish_quotes(publish, instruments, to_publish, settings);
        tasks.spawn(until(cancel.clone(), publish));

        join(tasks, &cancel).await
    }
}

/// Waits for every task to end. One that ends before `cancel` ends the others and fails the run. One
/// that panics after it fails the run too, but only once the others ended, so that the quotes are
/// still written.
async fn join(mut tasks: JoinSet<()>, cancel: &CancellationToken) -> Result<(), JobError> {
    let mut panicked = None;
    while let Some(ended) = tasks.join_next().await {
        let ended = ended.err();
        if !cancel.is_cancelled() {
            tasks.shutdown().await;
            return Err(ended.map_or_else(|| JobError::new(MARKET_FEED_FAILED), run_failed));
        }
        panicked = panicked.or(ended);
    }
    panicked.map_or(Ok(()), |error| Err(run_failed(error)))
}

fn run_failed(panicked: JoinError) -> JobError {
    JobError::with_source(MARKET_FEED_FAILED, panicked)
}

/// Runs `task` until it ends or `cancel` is cancelled, which drops it at its next await.
async fn until(cancel: CancellationToken, task: impl Future<Output = ()>) {
    cancel.run_until_cancelled(task).await;
}

/// Reads the ticker, and logs a read that failed: the quotes keep their figures.
async fn read_ticker(
    ticker: &ReadTicker,
    instruments: &[SourcedInstrument],
) -> Option<ReadTickerOutput> {
    match ticker.execute(instruments).await {
        Ok(read) => Some(read),
        Err(error) => {
            tracing::warn!(
                code = error.code(),
                error = %with_sources(&error),
                "the ticker was not read"
            );
            None
        }
    }
}

/// Hands a read of the ticker to the desk at each interval, until the desk ends.
async fn follow_ticker(
    ticker: ReadTicker,
    instruments: Arc<[SourcedInstrument]>,
    settings: FeedSettings,
    reads: mpsc::Sender<ReadTickerOutput>,
) {
    let period = settings.between_ticker_reads;
    let mut ticks = interval_at(Instant::now() + period, period);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        ticks.tick().await;
        if let Some(read) = read_ticker(&ticker, &instruments).await
            && reads.send(read).await.is_err()
        {
            return;
        }
    }
}

/// Hands every trade to the desk, connection after connection, until the desk ends.
async fn follow_stream(
    source: Arc<dyn MarketSource>,
    pairs: Vec<String>,
    settings: FeedSettings,
    events: mpsc::Sender<StreamEvent>,
) {
    let mut retry = 0;
    loop {
        let lived = match source.connect(&pairs).await {
            Ok(mut stream) => {
                let opened = Instant::now();
                let ended = read_trades(&mut *stream, &events).await;
                let lived = opened.elapsed();
                match ended {
                    Ended::ByTheSource => tracing::info!(
                        lived_seconds = lived.as_secs(),
                        "the source closed the stream"
                    ),
                    Ended::OnAFailure(error) => warn_disconnected(&error),
                    Ended::WithTheDesk => return,
                }
                lived
            }
            Err(error) => {
                warn_disconnected(&error);
                Duration::ZERO
            }
        };
        retry = next_retry(retry, lived, settings.healthy_connection);
        sleep(backoff(
            settings.first_reconnection,
            retry,
            settings.longest_reconnection,
        ))
        .await;
    }
}

fn warn_disconnected(error: &MarketsError) {
    tracing::warn!(
        code = error.code(),
        error = %with_sources(error),
        "the stream is not connected"
    );
}

/// Which retry in a row the next connection is, 1 for the first: the count starts over after a
/// connection that lived `healthy`.
fn next_retry(retry: u32, lived: Duration, healthy: Duration) -> u32 {
    if lived >= healthy {
        1
    } else {
        retry.saturating_add(1)
    }
}

/// How a connection ended.
enum Ended {
    ByTheSource,
    OnAFailure(MarketsError),
    /// Nobody is left to take a trade.
    WithTheDesk,
}

/// Hands the trades of a connection to the desk, between the two changes it makes: its opening and
/// its end.
async fn read_trades(stream: &mut dyn TradeStream, events: &mpsc::Sender<StreamEvent>) -> Ended {
    let mut event = StreamEvent::ConnectionChanged;
    let ended = loop {
        if events.send(event).await.is_err() {
            return Ended::WithTheDesk;
        }
        match stream.next().await {
            Ok(Some(trade)) => event = StreamEvent::Trade(trade),
            Ok(None) => break Ended::ByTheSource,
            Err(error) => break Ended::OnAFailure(error),
        }
    };
    match events.send(StreamEvent::ConnectionChanged).await {
        Ok(()) => ended,
        Err(_) => Ended::WithTheDesk,
    }
}

/// Records the bars of the minutes that closed, a while after each closes. A read that is still
/// going when another comes due takes its place: the next one reads the last 3 minutes again.
async fn record_minutes(
    record: RecordMinuteBars,
    instruments: Arc<[SourcedInstrument]>,
    clock: Arc<dyn Clock>,
    settings: FeedSettings,
) {
    const READING: &str = "minutes";
    let mut missing = LeftOut::new(READING, PAIR_MISSING);
    let mut refused = LeftOut::new(READING, NUMBER_REFUSED);
    let mut last = None;
    loop {
        let now = clock.now();
        let due = next_minute_read(now, last, settings.after_each_minute);
        sleep((due - now).unsigned_abs()).await;
        last = Some(due);
        match record.execute(&instruments).await {
            Ok(report) => {
                missing.replace(&report.missing, &report.failed);
                refused.replace(&report.refused, &report.failed);
                warn_failed(READING, &report.failed);
            }
            Err(error) => tracing::warn!(
                code = error.code(),
                error = %with_sources(&error),
                "the bars of the last minutes were not written"
            ),
        }
    }
}

/// When the minutes are read next: `after` past the first minute to do so after `now`. The timer and
/// the clock may differ by a little, so the read that was `last` is never due twice.
fn next_minute_read(
    now: OffsetDateTime,
    last: Option<OffsetDateTime>,
    after: Duration,
) -> OffsetDateTime {
    let minute = BarInterval::Minute.duration();
    // The minute under way starts one after the last that closed.
    let mut due = BarInterval::Minute.newest_start(now) + minute + after;
    while due <= now || Some(due) == last {
        due += minute;
    }
    due
}

/// Publishes each quote as it comes, and every one again once in a while. One that fails waits again,
/// unless a newer one came, and the next try comes after a pause; it is said at most once in a
/// while, since a Valkey that is down fails them all.
async fn publish_quotes(
    publish: PublishQuote,
    instruments: Arc<[SourcedInstrument]>,
    waiting: Arc<WaitingQuotes>,
    settings: FeedSettings,
) {
    let instruments: HashMap<InstrumentId, &SourcedInstrument> =
        instruments.iter().map(|one| (one.id, one)).collect();
    let mut warnings = AtMostEvery::new(settings.between_publish_warnings);
    let mut published: HashMap<InstrumentId, MarketQuote> = HashMap::new();
    let period = settings.between_republishes;
    let mut again = interval_at(Instant::now() + period, period);
    again.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        let quote = tokio::select! {
            biased;
            _ = again.tick() => {
                waiting.put_back(published.values().copied().collect());
                continue;
            }
            quote = waiting.next() => quote,
        };
        let Some(instrument) = instruments.get(&quote.instrument) else {
            continue;
        };
        let Err(error) = publish.execute(instrument, &quote).await else {
            published.insert(quote.instrument, quote);
            continue;
        };
        if warnings.allows() {
            tracing::warn!(
                symbol = instrument.symbol.as_str(),
                code = error.code(),
                error = %with_sources(&error),
                "a quote was not published"
            );
        }
        waiting.put_back(vec![quote]);
        sleep(settings.before_publishing_again).await;
    }
}

/// Writes the quotes that changed at each interval, and those left when `last_write` is cancelled,
/// after which it ends. Those of a write that fails wait for the next one.
async fn write(
    save: SaveQuotes,
    waiting: Arc<WaitingQuotes>,
    period: Duration,
    last_write: CancellationToken,
) {
    let mut ticks = interval_at(Instant::now() + period, period);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        let is_last = tokio::select! {
            biased;
            () = last_write.cancelled() => true,
            _ = ticks.tick() => false,
        };
        let quotes = waiting.take_all();
        if let Err(error) = save.execute(&quotes).await {
            tracing::warn!(
                quotes = quotes.len(),
                code = error.code(),
                error = %with_sources(&error),
                "the quotes were not written"
            );
            waiting.put_back(quotes);
        }
        if is_last {
            return;
        }
    }
}

#[cfg(test)]
mod tests;
