//! The port of the node's one subscription to what is published for the gateway (spec §6.5,
//! §6.6; ADR-0011).

use async_trait::async_trait;
use barras_kernel::UserId;
use serde_json::Value;
use time::OffsetDateTime;

use super::EventId;

/// The node's one subscription to the ticks, the trends and the users' new events, which the
/// gateway fans out in memory to its connections (ADR-0011). `barras-api` bridges it to
/// Valkey's pub/sub.
#[async_trait]
pub trait EventFeed: Send + Sync {
    /// The next event, waiting as long as it takes, the store being down included; `None` once
    /// the feed has ended for good. Dropping the future loses no event.
    async fn next(&mut self) -> Option<FeedEvent>;
}

/// What the node's subscription yields.
#[derive(Debug, Clone, PartialEq)]
pub enum FeedEvent {
    /// The latest quote of an instrument.
    Tick(Tick),
    /// A change of the trends' ranking.
    Trend(Trend),
    /// `user` has a new event, `id`, which their history holds.
    UserEvent { user: UserId, id: EventId },
    /// The subscription is up: the first time, and again after each drop or each loss of
    /// messages. Whatever was published meanwhile did not reach the node, so each connection is
    /// replayed from its baseline (spec §6.6; plan, refinement 1).
    Subscribed,
    /// The subscription dropped: until the next [`Subscribed`](Self::Subscribed), nothing
    /// published reaches the node, which refuses new connections with 1013 meanwhile; the open
    /// ones stay, and are replayed once it is back (plan, refinement 3).
    Dropped,
}

/// A tick of an instrument: its symbol, such as `BTC-COP`, the time of its quote, and the
/// quote, as its producer wrote it.
#[derive(Debug, Clone, PartialEq)]
pub struct Tick {
    pub symbol: String,
    pub at: OffsetDateTime,
    pub data: Value,
}

/// A change of the trends' ranking: its time, and the ranking, as its producer wrote it.
#[derive(Debug, Clone, PartialEq)]
pub struct Trend {
    pub at: OffsetDateTime,
    pub data: Value,
}
