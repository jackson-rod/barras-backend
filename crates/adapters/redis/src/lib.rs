//! The Valkey adapter: the one way the workspace reaches Valkey, the BSD-licensed fork of Redis
//! that the realtime gateway runs on (BAR-5 spec §3.1). The crate keeps the protocol's name. As
//! the design's §6.2 has it, it holds pub/sub, the cache and the rate limiter, and the capped
//! streams that replay what a reconnecting client missed.
//!
//! It holds the rule a Valkey URL follows ([`ValkeyUrl`]), and the client built from one
//! ([`Valkey`]), which connects to nothing until a command needs it, so that `barras-api` serves
//! while Valkey is down, and whose readiness check is one `PING`. From the client come:
//!
//! - [`EventLog`]: each user's events in a capped stream, `barras:rt:user:{id}`, which keeps
//!   about the last 1,000 for a day after the last one; an append announces itself on the
//!   channel `barras:rt:user`, and a replay answers the events from an id, or from the first
//!   one, or why the client must refetch instead ([`Replay`]), with the stream's last id, which
//!   a connection keeps as its baseline from its join on ([`EventLog::last_id`]).
//! - [`Fanout`]: the node's one subscription to the channels `barras:rt:ticks`,
//!   `barras:rt:trends` and `barras:rt:user`, which yields each message once and says when the
//!   subscription is up again, after Valkey dropped it or after the fanout lost messages it was
//!   not read fast enough for; it pings its connection, and makes it again when no answer comes.
//!   The client publishes ticks and trends to it.
//! - [`LatestValues`], the cache: each instrument's latest quote, kept as the tick that brought
//!   it, its time included, at `barras:rt:quote:{symbol}` for a time to live, and read many at a
//!   time in one call.
//! - [`RateLimiter`]: a limit over fixed windows on Valkey's clock, each counted in one key,
//!   `barras:rl:{scope}:{key}:{window}`, that expires one window after its first request; the key
//!   is a peer's address, an IPv6 one cut to its /64, or a digest in hex ([`RateKey`]); it answers
//!   whether a request is allowed, or when its key may try again ([`RateDecision`]).
//!
//! Each connection retries without end, at most a second apart, whatever made it fail, and its
//! socket keeps itself alive; every command gives up after one second, waiting for a connection
//! included (plan, refinement 1). Its error ([`ValkeyError`]) is a fixed sentence that quotes no value, with what
//! lay behind it in the adapter's own words as its source ([`Cause`]): never the driver's or the
//! server's text, which can quote a command's arguments. The readiness check's error
//! ([`ValkeyUnavailable`]) is one sentence of a fixed set. A URL may carry a password, which the
//! adapter never logs, displays or returns: its types that hold one have no `Debug` that shows
//! it.
//!
//! Four stores implement the identity module's ports themselves (BAR-14 spec §3.2, §3.9; BAR-16
//! plan R2; BAR-95 plan R1):
//!
//! - [`ValkeyCodeChallenges`]: each address's live email code, as its digest, with the attempts it
//!   has had and the consent version it was asked under, at `barras:auth:code:{address digest}`,
//!   and each address's wrong guesses of a window at `barras:auth:wrong:{address digest}:{window}`;
//!   a guess is weighed, counted and spent in one step.
//! - [`ValkeyNonces`]: the nonces of the sign-ins with Apple and Google, each kept by its digest at
//!   `barras:auth:nonce:{nonce digest}` for its lifetime, stored with `SET … NX PX` and spent with
//!   `DEL`, one command each.
//! - [`ValkeyCeremonies`]: the passkeys' ceremonies, each kept by its id at
//!   `barras:auth:ceremony:{ceremony id}` for its lifetime, as JSON, stored with `SET … NX PX` and
//!   taken with `GETDEL`, one command each.
//! - [`ValkeySignInLimits`]: the limits on asking for a code and on guessing one, scopes of the
//!   [`RateLimiter`] keyed by the client's address or by an email address's digest.
//!
//! Each answers every [`ValkeyError`] as `SIGN_IN_UNAVAILABLE`, with the error as its source. The
//! rest of the adapter speaks in its own terms; the realtime adapter declares the ports it needs,
//! which `barras-api` bridges to this one.

mod billing;
mod capital;
mod client;
mod error;
mod event_log;
mod fanout;
mod identity;
mod latest_values;
mod rate_limiter;
mod valkey_url;
mod wire;

pub use billing::ValkeySyncLimit;
pub use capital::ValkeyReadingLimits;
pub use client::Valkey;
pub use error::{Cause, ValkeyError, ValkeyUnavailable};
pub use event_log::{
    AppendError, EventId, EventLog, MOST_DATA_BYTES, MOST_DATA_DEPTH, NotAnEventId, RESERVED_TYPES,
    Replay, ReplayStart, ResyncReason, StoredEvent, UserEvent,
};
pub use fanout::{Fanout, FanoutEvent, Tick, Trend};
pub use identity::{ValkeyCeremonies, ValkeyCodeChallenges, ValkeyNonces, ValkeySignInLimits};
pub use latest_values::LatestValues;
pub use rate_limiter::{InvalidScope, Limit, RateDecision, RateKey, RateLimiter};
pub use valkey_url::{UrlProblem, ValkeyUrl};

// Taken for its features, not code; named so that cargo never reports it as an unused dependency.
use workspace_hack as _;
