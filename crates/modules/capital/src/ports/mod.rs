//! The module's ports: a trait for each role an outside system plays for it.

mod account_store;
mod investment_store;
mod snapshot_store;

pub use account_store::AccountStore;
pub use investment_store::{InvestmentStore, Recorded};
pub use snapshot_store::{SnapshotBatch, SnapshotStore};
