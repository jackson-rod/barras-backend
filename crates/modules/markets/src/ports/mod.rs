//! The module's ports: a trait for each role an outside system plays for it.

mod alert_notices;
mod bar_store;
mod favorite_store;
mod headline_counts;
mod instrument_store;
mod latest_headlines;
mod market_source;
mod market_store;
mod price_alert_store;
mod quote_publisher;
mod quote_store;
mod reached_alert_store;
mod tracker_plans;
mod trend_publisher;
mod trend_store;
mod watchlist_store;

pub use alert_notices::{AlertNotices, NoticesSent};
pub use bar_store::{BarStore, StoredCoverage};
pub use favorite_store::FavoriteStore;
pub use headline_counts::HeadlineCounts;
pub use instrument_store::InstrumentStore;
pub use latest_headlines::LatestHeadlines;
pub use market_source::{MarketSource, SourceBars, SourceTicker, StreamedTrade, TradeStream};
pub use market_store::MarketStore;
pub use price_alert_store::PriceAlertStore;
pub use quote_publisher::QuotePublisher;
pub use quote_store::QuoteStore;
pub use reached_alert_store::ReachedAlertStore;
pub use tracker_plans::TrackerPlans;
pub use trend_publisher::TrendPublisher;
pub use trend_store::TrendStore;
pub use watchlist_store::WatchlistStore;
