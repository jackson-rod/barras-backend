//! The module's ports: a trait for each role an outside system plays for it.

mod bar_store;
mod instrument_store;
mod market_source;
mod quote_publisher;
mod quote_store;

pub use bar_store::{BarStore, StoredCoverage};
pub use instrument_store::InstrumentStore;
pub use market_source::{MarketSource, SourceBars, SourceTicker, StreamedTrade, TradeStream};
pub use quote_publisher::QuotePublisher;
pub use quote_store::QuoteStore;
