//! The indicators module: its domain, its ports and its use cases. Its README lists them.

// Taken for its features, not code; named so that cargo never reports it as an unused dependency.
use workspace_hack as _;

pub mod application;
pub mod domain;
pub mod ports;

#[cfg(any(test, feature = "testing"))]
pub mod testing;
