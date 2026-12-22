//! `MarketSource`: where the prices come from, by its requests and by its stream (BAR-34 plan S3).

use async_trait::async_trait;
use time::OffsetDateTime;

use crate::domain::bar::Bar;
use crate::domain::bar_coverage::BarPage;
use crate::domain::errors::MarketsError;
use crate::domain::ticker_entry::TickerEntry;
use crate::domain::trade::Trade;

/// A read of the source's ticker: every pair it has, listed here or not.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SourceTicker {
    pub entries: Vec<TickerEntry>,
    /// The pairs whose entry was left out, a number of it being refused (R12).
    pub refused: Vec<String>,
}

/// The source's answer to a request for the bars of a pair.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceBars {
    Found {
        bars: Vec<Bar>,
        /// The starts of the bars left out, a number of each being refused (R12).
        refused: Vec<OffsetDateTime>,
    },
    /// The source has no such pair, as once it delisted it: an answer, not a failure (R6).
    PairUnknown,
}

/// What the stream brings next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamedTrade {
    Trade(Trade),
    /// A trade of the pair was left out, a number of it being refused (R12).
    Refused {
        pair: String,
    },
}

/// The source of the quotes and the bars. A pair is the source's own name, such as `btcusd`. Every
/// failure is `SourceFailed`.
#[async_trait]
pub trait MarketSource: Send + Sync {
    async fn ticker(&self) -> Result<SourceTicker, MarketsError>;

    /// The pair's bars of a page. Where the source has a hole, its answer may reach further back
    /// than the page; before the pair's listing it has none.
    async fn bars(&self, pair: &str, page: BarPage) -> Result<SourceBars, MarketsError>;

    /// Opens a connection that brings the trades of the pairs.
    async fn connect(&self, pairs: &[String]) -> Result<Box<dyn TradeStream>, MarketsError>;
}

/// A connection to the source's stream.
#[async_trait]
pub trait TradeStream: Send {
    /// The next trade; none once the source closed the connection. A failure ends the connection
    /// too: neither is followed by a trade.
    async fn next(&mut self) -> Result<Option<StreamedTrade>, MarketsError>;
}
