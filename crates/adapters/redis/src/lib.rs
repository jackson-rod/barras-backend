//! The Valkey adapter: the one way the workspace reaches Valkey, the BSD-licensed fork of Redis
//! that the realtime gateway runs on (BAR-5 spec §3.1). The crate keeps the protocol's name. As
//! the design's §6.2 has it, it holds pub/sub, the cache and the rate limiter, and the capped
//! streams that replay what a reconnecting client missed.
//!
//! It holds the rule a Valkey URL follows ([`ValkeyUrl`]), and the client built from one
//! ([`Valkey`]), which connects to nothing until a command needs it, so that `barras-api` serves
//! while Valkey is down, and whose readiness check is one `PING`.
//!
//! Every command gives up after one second, waiting for a connection included (plan,
//! refinement 1). Its error ([`ValkeyError`]) is a fixed sentence that quotes no value, with the
//! driver's error as its source; the readiness check's ([`ValkeyUnavailable`]) is one sentence of
//! a fixed set, never the driver's or the server's text. A URL may carry a password, which the
//! adapter never logs, displays or returns: its types that hold one have no `Debug` that shows
//! it.
//!
//! The adapter speaks in its own terms; the realtime adapter declares the ports it needs, which
//! `barras-api` bridges to this one.

mod client;
mod error;
mod valkey_url;

pub use client::Valkey;
pub use error::{ValkeyError, ValkeyUnavailable};
pub use valkey_url::{UrlProblem, ValkeyUrl};

// Taken for its features, not code; named so that cargo never reports it as an unused dependency.
use workspace_hack as _;
