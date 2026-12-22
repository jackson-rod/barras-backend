//! Bitstamp's REST API (BAR-34 plan R2, R4 to R6, S8, S11), as the provider `bitstamp_rest`: the
//! ticker of every pair in one document, and a pair's bars by the page.

use std::fmt;
use std::time::Duration;

use serde::{Deserialize, Deserializer};
use time::OffsetDateTime;
use url::Url;

use super::{ATTRIBUTION, is_pair, unix_time};
use crate::client::json;
use crate::pace::Pace;
use crate::{
    Attribution, BuildError, ClientSettings, ProviderClient, ProviderError, ProviderMetrics,
    SourceUrl, UserAgent,
};

/// The provider's name, which labels its metrics.
const NAME: &str = "bitstamp_rest";

/// The time from one request to the next: at most 4 a second, where the source allows 400 a second
/// and 10,000 in 10 minutes, and says nothing in its answers of how many are left (S8).
const BETWEEN_REQUESTS: Duration = Duration::from_millis(250);

/// A pair's line of the ticker: its figures over the last 24 hours, each as the source wrote it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BitstampTicker {
    /// The pair, such as `btcusd`, which the ticker writes `BTC/USD`.
    pub pair: String,
    pub last: String,
    /// The price 24 hours before.
    pub open_24h: String,
    pub high_24h: String,
    pub low_24h: String,
    /// In the base, such as bitcoins.
    pub volume_24h: String,
    /// The average price of the 24 hours, weighted by volume.
    pub vwap_24h: String,
    /// When the source answered, not when the pair last traded.
    pub at: OffsetDateTime,
}

/// The length of a bar asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BitstampStep {
    /// A minute. The one still open is left out.
    Minute,
    /// An hour, the one still open included.
    Hour,
}

/// A pair's bar, its numbers as the source wrote them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BitstampBar {
    pub starts_at: OffsetDateTime,
    pub open: String,
    pub high: String,
    pub low: String,
    pub close: String,
    /// In the base, such as bitcoins.
    pub volume: String,
}

/// The answer to a request for a pair's bars.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BitstampBars {
    /// The bars of the page, the oldest first; none before the pair's listing.
    Found(Vec<BitstampBar>),
    /// The source has no such pair, as once it delisted it: an answer, not a failure (R6).
    PairUnknown,
}

/// The provider of Bitstamp's REST API. Its requests, each attempt at one included, start at least
/// a quarter of a second apart, whoever shares it.
pub struct BitstampRest {
    client: ProviderClient,
    base: Url,
}

impl BitstampRest {
    /// The provider of the API at `source`, as `https://www.bitstamp.net`; its requests name
    /// `user_agent`.
    pub fn new(
        source: &SourceUrl,
        user_agent: &UserAgent,
        settings: ClientSettings,
        metrics: &ProviderMetrics,
    ) -> Result<Self, BuildError> {
        Ok(Self {
            client: ProviderClient::new(NAME, user_agent, settings, metrics)?
                .paced(Pace::new(BETWEEN_REQUESTS)),
            base: source.url().clone(),
        })
    }

    /// What Barras shows beside the prices.
    pub fn attribution(&self) -> Attribution {
        ATTRIBUTION
    }

    /// Reads the ticker: a line for each pair the source has.
    pub async fn ticker(&self) -> Result<Vec<BitstampTicker>, ProviderError> {
        let lines: Vec<Line> = self.client.get(&self.url("ticker/", None), json).await?;
        Ok(lines.into_iter().map(BitstampTicker::from).collect())
    }

    /// Reads the bars of `pair`: `limit` of them, 1,000 at most, the last starting at `end` or just
    /// before it. Where the source has a hole, they may reach further back. A pair that is not
    /// lower-case letters and digits is unknown to the source, and is not asked for.
    pub async fn bars(
        &self,
        pair: &str,
        step: BitstampStep,
        end: OffsetDateTime,
        limit: u32,
    ) -> Result<BitstampBars, ProviderError> {
        if !is_pair(pair) {
            return Ok(BitstampBars::PairUnknown);
        }
        let (seconds, closed_alone) = match step {
            BitstampStep::Minute => (60, "&exclude_current_candle=true"),
            BitstampStep::Hour => (3_600, ""),
        };
        let end = end.unix_timestamp();
        let query = format!("step={seconds}&limit={limit}&end={end}{closed_alone}");
        let url = self.url(&format!("ohlc/{pair}/"), Some(&query));
        match self.client.get(&url, json::<Page>).await {
            Ok(page) => Ok(BitstampBars::Found(
                page.data.ohlc.into_iter().map(BitstampBar::from).collect(),
            )),
            Err(ProviderError::Rejected { status: 404 }) => Ok(BitstampBars::PairUnknown),
            Err(error) => Err(error),
        }
    }

    fn url(&self, path: &str, query: Option<&str>) -> Url {
        let mut url = self.base.clone();
        url.set_path(&format!("/api/v2/{path}"));
        url.set_query(query);
        url
    }
}

/// Names the source's host alone: a URL's user, path and query can hold a key.
impl fmt::Debug for BitstampRest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BitstampRest")
            .field("host", &self.base.host_str().unwrap_or_default())
            .finish_non_exhaustive()
    }
}

/// The members read of a pair's line of the ticker.
#[derive(Deserialize)]
struct Line {
    pair: String,
    last: String,
    open_24: String,
    high: String,
    low: String,
    volume: String,
    vwap: String,
    #[serde(deserialize_with = "unix_seconds")]
    timestamp: OffsetDateTime,
}

impl From<Line> for BitstampTicker {
    fn from(line: Line) -> Self {
        Self {
            pair: line.pair.replace('/', "").to_ascii_lowercase(),
            last: line.last,
            open_24h: line.open_24,
            high_24h: line.high,
            low_24h: line.low,
            volume_24h: line.volume,
            vwap_24h: line.vwap,
            at: line.timestamp,
        }
    }
}

/// The document of a page of bars.
#[derive(Deserialize)]
struct Page {
    data: PageData,
}

#[derive(Deserialize)]
struct PageData {
    ohlc: Vec<Candle>,
}

#[derive(Deserialize)]
struct Candle {
    #[serde(deserialize_with = "unix_seconds")]
    timestamp: OffsetDateTime,
    open: String,
    high: String,
    low: String,
    close: String,
    volume: String,
}

impl From<Candle> for BitstampBar {
    fn from(candle: Candle) -> Self {
        Self {
            starts_at: candle.timestamp,
            open: candle.open,
            high: candle.high,
            low: candle.low,
            close: candle.close,
            volume: candle.volume,
        }
    }
}

/// A time the source writes in seconds.
fn unix_seconds<'de, D: Deserializer<'de>>(deserializer: D) -> Result<OffsetDateTime, D::Error> {
    unix_time(deserializer, 1_000_000_000)
}
