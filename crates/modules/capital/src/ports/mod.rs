//! The module's ports: a trait for each role an outside system plays for it.

mod account_store;
mod cash_flow_store;
mod category_store;
mod dashboard_store;
mod day_closes;
mod draft_store;
mod exchange_rates;
mod fingerprints;
mod instrument_catalog;
mod investment_store;
mod market_prices;
mod person_zone;
mod reading_limits;
mod repetition_store;
mod snapshot_store;
mod transaction_store;
mod transfer_store;

pub use account_store::AccountStore;
pub use cash_flow_store::CashFlowStore;
pub use category_store::CategoryStore;
pub use dashboard_store::DashboardStore;
pub use day_closes::DayCloses;
pub use draft_store::DraftStore;
pub use exchange_rates::ExchangeRates;
pub use fingerprints::Fingerprints;
pub use instrument_catalog::InstrumentCatalog;
pub use investment_store::{InvestmentStore, Recorded, Unrecorded};
pub use market_prices::MarketPrices;
pub use person_zone::PersonZone;
pub use reading_limits::ReadingLimits;
pub use repetition_store::{RepetitionStep, RepetitionStore};
pub use snapshot_store::{SnapshotBatch, SnapshotStore};
pub use transaction_store::{TransactionRecorded, TransactionStore};
pub use transfer_store::TransferStore;
