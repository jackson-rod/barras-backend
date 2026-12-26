//! The billing module's port in Valkey: the limit on readings of one's subscription (BAR-54 plan).

mod sync_limit;

pub use sync_limit::ValkeySyncLimit;
