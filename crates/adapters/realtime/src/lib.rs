//! The realtime gateway (spec §4.3): one websocket route that pushes the user's changes, the
//! markets' ticks and the trends to the app, as ADR-0011 describes.
//!
//! The gateway declares the ports it needs ([`ports`]), which `barras-api` bridges to the Valkey
//! adapter, since adapters do not depend on each other: the node's subscription
//! ([`EventFeed`]), each user's history of events ([`EventHistory`]), the latest quotes
//! ([`Quotes`]) and the limit on connections ([`ConnectLimiter`]), besides the kernel's
//! `AccessTokenVerifier` and `Clock`.
//!
//! A client sends [`ClientFrame`]s, and receives envelopes, `{ id, type, ts, data }`: the
//! events the gateway makes itself ([`RealtimeEvent`]), and the user's own ([`UserEventFrame`]).
//! The OpenAPI document holds their [`schemas`] and the gateway's [`description`], which
//! `barras-api` hands to the HTTP adapter.

// Taken for its features, not code; named so that cargo never reports it as an unused dependency.
use workspace_hack as _;

mod channels;
mod close;
mod description;
mod events;
mod frames;
mod gateway;
pub mod ports;
mod session;
#[cfg(test)]
mod tests;

pub use description::{
    ChannelDescription, CloseCodeDescription, GatewayDescription, PATH, description, schemas,
};
pub use events::{
    ErrorEvent, ErrorEventData, ErrorEventType, ReadyEvent, ReadyEventData, ReadyEventType,
    RealtimeErrorCode, RealtimeEvent, ResyncEvent, ResyncEventData, ResyncEventType, TickEvent,
    TickEventData, TickEventType, Timestamp, TrendEvent, TrendEventType, UserEventFrame,
};
pub use frames::{AccessToken, ClientFrame, MalformedFrame};
pub use gateway::{Gateway, Ports};
pub use ports::{
    ConnectDecision, ConnectLimiter, EventFeed, EventHistory, EventId, FeedEvent, NotAnEventId,
    PortError, Quotes, Replay, ReplayStart, StoredEvent, Tick, Trend, UserEvent,
};
