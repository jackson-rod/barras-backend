//! The module's ports: a trait for each role an outside system plays for it.

mod headline_source;
mod headline_store;
mod instrument_aliases;

pub use headline_source::HeadlineSource;
pub use headline_store::HeadlineStore;
pub use instrument_aliases::InstrumentAliases;
