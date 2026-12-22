//! Bitstamp's websocket (BAR-34 plan R1, R8, S11), as the provider `bitstamp_stream`: the trades of
//! the pairs subscribed to, as they happen.

use std::borrow::Cow;
use std::time::Duration;

use serde::Deserialize;
use time::OffsetDateTime;
use tokio::sync::mpsc;
use tokio::task::AbortHandle;
use tokio::time::{Instant, MissedTickBehavior, interval_at};

use super::{ATTRIBUTION, is_pair, unix_time};
use crate::client::document;
use crate::{
    Attribution, BuildError, ProviderError, ProviderMetrics, StreamClient, StreamConnection,
    StreamMessage, StreamSettings, StreamUrl,
};

/// The provider's name, which labels its metrics.
const NAME: &str = "bitstamp_stream";

/// The channel of a pair's trades is this, then the pair.
const TRADES_OF: &str = "live_trades_";

/// The nanoseconds of the unit the source writes its trades' times in, a microsecond.
const MICROSECOND: i128 = 1_000;

/// What the source answers, so that a connection whose pairs trade nothing is not silent (R8).
const HEARTBEAT: &str = r#"{"event":"bts:heartbeat"}"#;

/// The time from one heartbeat to the next: a third of the silence that ends a connection.
const BETWEEN_HEARTBEATS: Duration = Duration::from_secs(10);

/// The trades read and not yet taken. Past them the connection reads no more until one is taken.
const TRADES_WAITING: usize = 1_024;

/// A trade of a pair, its numbers as the source wrote them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BitstampTrade {
    /// The pair, such as `btcusd`.
    pub pair: String,
    pub price: String,
    /// In the base, such as bitcoins.
    pub amount: String,
    pub at: OffsetDateTime,
}

/// The provider of Bitstamp's websocket.
#[derive(Debug)]
pub struct BitstampStream {
    client: StreamClient,
    source: StreamUrl,
    between_heartbeats: Duration,
}

impl BitstampStream {
    /// The provider of the websocket at `source`, as `wss://ws.bitstamp.net`.
    pub fn new(
        source: &StreamUrl,
        settings: StreamSettings,
        metrics: &ProviderMetrics,
    ) -> Result<Self, BuildError> {
        Ok(Self {
            client: StreamClient::new(NAME, settings, metrics)?,
            source: source.clone(),
            between_heartbeats: BETWEEN_HEARTBEATS,
        })
    }

    /// The same provider, with this time from one heartbeat to the next: a test's, which waits no
    /// 10 seconds.
    #[cfg(test)]
    pub(crate) fn with_heartbeats_every(mut self, time: Duration) -> Self {
        self.between_heartbeats = time;
        self
    }

    /// What Barras shows beside the prices.
    pub fn attribution(&self) -> Attribution {
        ATTRIBUTION
    }

    /// Opens a connection and subscribes it to the trades of `pairs`. One that is not lower-case
    /// letters and digits is left out, with a `warn` of `MARKET_PAIR_MISSING`: the source would
    /// answer it with an error that does not say which pair it is.
    pub async fn connect(&self, pairs: &[String]) -> Result<BitstampTrades, ProviderError> {
        let mut connection = self.client.connect(self.source.url()).await?;
        for pair in pairs {
            if !is_pair(pair) {
                tracing::warn!(
                    provider = NAME,
                    code = "MARKET_PAIR_MISSING",
                    pair,
                    "a pair the source cannot have was left out"
                );
                continue;
            }
            let subscription =
                format!(r#"{{"event":"bts:subscribe","data":{{"channel":"{TRADES_OF}{pair}"}}}}"#);
            connection.send(&subscription).await?;
        }
        let (sender, trades) = mpsc::channel(TRADES_WAITING);
        let task = tokio::spawn(read(connection, sender, self.between_heartbeats));
        Ok(BitstampTrades {
            trades,
            task: task.abort_handle(),
        })
    }
}

/// An open connection's trades. A task of its own holds the connection, so that its heartbeats
/// leave on time however long nobody asks for a trade; it ends with the connection, or when this is
/// dropped.
#[derive(Debug)]
pub struct BitstampTrades {
    trades: mpsc::Receiver<Result<BitstampTrade, ProviderError>>,
    task: AbortHandle,
}

impl BitstampTrades {
    /// The next trade; none once the source closed the connection, or asked for another in its
    /// place. A failure ends it too: none follows it. A call dropped before its answer loses no
    /// trade.
    pub async fn next(&mut self) -> Result<Option<BitstampTrade>, ProviderError> {
        self.trades.recv().await.transpose()
    }
}

impl Drop for BitstampTrades {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Reads the trades of `connection` into `trades`, and sends its heartbeats, until it ends; then
/// hands over the failure that ended it, if one did.
async fn read(
    mut connection: StreamConnection,
    trades: mpsc::Sender<Result<BitstampTrade, ProviderError>>,
    between_heartbeats: Duration,
) {
    if let Err(error) = read_until_the_end(&mut connection, &trades, between_heartbeats).await {
        // Refused only when nobody is left to read it.
        let _ = trades.send(Err(error)).await;
    }
}

async fn read_until_the_end(
    connection: &mut StreamConnection,
    trades: &mpsc::Sender<Result<BitstampTrade, ProviderError>>,
    between_heartbeats: Duration,
) -> Result<(), ProviderError> {
    let mut heartbeats = interval_at(Instant::now() + between_heartbeats, between_heartbeats);
    heartbeats.set_missed_tick_behavior(MissedTickBehavior::Delay);
    // Said once a connection: a source that refuses every frame would fill the log.
    let mut said_an_error = false;
    // A trade read while the channel was full: nothing more is read until it has its place.
    let mut waiting = None;
    loop {
        tokio::select! {
            // The heartbeat first: a connection that never pauses would crowd it out.
            biased;
            _ = heartbeats.tick() => connection.send(HEARTBEAT).await?,
            place = trades.reserve(), if waiting.is_some() => {
                let Ok(place) = place else { return Ok(()) };
                if let Some(trade) = waiting.take() {
                    place.send(Ok(trade));
                }
            }
            message = connection.next(), if waiting.is_none() => {
                let StreamMessage::Text(text) = message? else { return Ok(()) };
                match BitstampFrame::read(&text)? {
                    BitstampFrame::Trade(trade) => waiting = Some(trade),
                    BitstampFrame::Reconnect => return Ok(()),
                    BitstampFrame::Error if !said_an_error => {
                        said_an_error = true;
                        tracing::warn!(
                            provider = NAME,
                            code = "MARKET_STREAM_ERROR",
                            "the source answered with an error, and the connection goes on"
                        );
                    }
                    BitstampFrame::Error | BitstampFrame::Other => {}
                }
            }
        }
    }
}

/// A frame of the source, read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BitstampFrame {
    Trade(BitstampTrade),
    /// The source is about to leave, and asks for another connection.
    Reconnect,
    /// The source refused a frame, without saying which.
    Error,
    /// What says nothing of a price: a subscription taken, a heartbeat's answer, or an event the
    /// source may add.
    Other,
}

impl BitstampFrame {
    /// Reads `text`, a frame of the source. One that is not JSON or names no event, and a trade that
    /// lacks what is read of it, are `PROVIDER_UNEXPECTED_RESPONSE`.
    pub fn read(text: &str) -> Result<Self, ProviderError> {
        Self::parse(text).map_err(ProviderError::UnexpectedResponse)
    }

    fn parse(text: &str) -> Result<Self, crate::Cause> {
        // The event alone decides whether the rest is read.
        let Event { event } = document(text.as_bytes())?;
        Ok(match event.as_ref() {
            "trade" => {
                let TradeFrame { channel, data } = document(text.as_bytes())?;
                Self::Trade(BitstampTrade {
                    pair: channel.0,
                    price: data.price_str,
                    amount: data.amount_str,
                    at: data.microtimestamp,
                })
            }
            "bts:request_reconnect" => Self::Reconnect,
            "bts:error" => Self::Error,
            _ => Self::Other,
        })
    }
}

#[derive(Deserialize)]
struct Event<'a> {
    #[serde(borrow)]
    event: Cow<'a, str>,
}

#[derive(Deserialize)]
struct TradeFrame {
    channel: TradesOf,
    data: TradeData,
}

/// The members read of a trade: its other numbers are JSON's, which no decimal reads exactly (R1).
#[derive(Deserialize)]
struct TradeData {
    price_str: String,
    amount_str: String,
    #[serde(deserialize_with = "unix_time::<_, MICROSECOND>")]
    microtimestamp: OffsetDateTime,
}

/// The pair whose trades a channel carries.
#[derive(Deserialize)]
#[serde(try_from = "Cow<'_, str>")]
struct TradesOf(String);

impl TryFrom<Cow<'_, str>> for TradesOf {
    type Error = &'static str;

    fn try_from(channel: Cow<'_, str>) -> Result<Self, Self::Error> {
        channel
            .strip_prefix(TRADES_OF)
            .map(|pair| Self(pair.to_owned()))
            .ok_or("not a channel of trades")
    }
}
