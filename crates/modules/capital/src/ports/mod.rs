//! The module's ports: a trait for each role an outside system plays for it.

mod account_store;
mod category_store;
mod dashboard_store;
mod day_closes;
mod exchange_rates;
mod instrument_catalog;
mod investment_store;
mod market_prices;
mod snapshot_store;

pub use account_store::AccountStore;
pub use category_store::CategoryStore;
pub use dashboard_store::DashboardStore;
pub use day_closes::DayCloses;
pub use exchange_rates::ExchangeRates;
pub use instrument_catalog::InstrumentCatalog;
pub use investment_store::{InvestmentStore, Recorded};
pub use market_prices::MarketPrices;
pub use snapshot_store::{SnapshotBatch, SnapshotStore};
