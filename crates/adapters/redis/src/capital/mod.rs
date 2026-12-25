//! The capital module's port in Valkey: the limit on reading receipts (BAR-49 plan R5).

mod reading_limits;

pub use reading_limits::ValkeyReadingLimits;
