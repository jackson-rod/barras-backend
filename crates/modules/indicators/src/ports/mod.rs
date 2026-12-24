//! The module's ports: a trait for each role an outside system plays for it.

mod bank_rate_source;
mod bank_rate_store;
mod observation_store;
mod rate_store;
mod series_source;

pub use bank_rate_source::BankRateSource;
pub use bank_rate_store::BankRateStore;
pub use observation_store::ObservationStore;
pub use rate_store::RateStore;
pub use series_source::SeriesSource;
