//! The realtime gateway (spec §4.3): one websocket route that pushes the user's changes, the
//! markets' ticks and the trends to the app, as ADR-0011 describes.
//!
//! The gateway declares the ports it needs ([`ports`]), which `barras-api` bridges to the Valkey
//! adapter, since adapters do not depend on each other: the node's subscription
//! ([`EventFeed`]), each user's history of events ([`EventHistory`]), the latest quotes
//! ([`Quotes`]) and the limit on connections ([`ConnectLimiter`]), besides the kernel's
//! `AccessTokenVerifier` and `Clock`.
//!
//! # Wiring it
//!
//! `barras-api` builds one [`Gateway`] with [`Gateway::new`], on its [`Ports`] and the
//! `prometheus` registry of the HTTP adapter's metrics, and hands [`Gateway::route`] to the HTTP
//! adapter's `HttpAppBuilder::realtime`, with [`schemas`] as they are and [`description`] mapped
//! field by field into the adapter's `RealtimeDescription`: the route is served at [`PATH`],
//! through the middleware of every route, and documented as `x-realtime`. It runs
//! [`Gateway::run_feed`] for as long as it serves, and awaits [`Gateway::shutdown`] within its
//! drain of 10 seconds, since the HTTP server's drain never waits for an upgraded socket.
//!
//! # The protocol
//!
//! - Before the upgrade, the handler asks the limiter by the peer's address: over the limit, a
//!   bare 429 with `Retry-After` in whole seconds, which the HTTP adapter's safety net makes the
//!   `RATE_LIMITED` envelope. A limit that cannot be checked, or a node whose subscription is not
//!   up, from its first `Subscribed`, or from a drop to the next, gets the upgrade and a close
//!   with 1013 at once, without waiting for the client's answer. While the limit cannot be
//!   checked, the node counts each address itself, 30 a minute, an IPv6 address by its /64, in a
//!   window that keeps at most 10,000 addresses: past it, 429 as well. A node holds at most
//!   12,000 websockets, each from its upgrade to its session's end: past them, an upgrade gets
//!   the 101 and a close with 1013 at once too. A feed that ends closes the open sockets with
//!   1013 too.
//! - The first frame, within 5 seconds, is `auth`, verified against the clock. The connection
//!   then joins its user's events, and is answered `ready`: at once when it resumes with a
//!   `lastEventId`, otherwise once its baseline is read, which a node that cannot read it by the
//!   handshake's deadline answers with 1013. A ninth connection of one user on a node is closed
//!   with 1008, each of the eight counted until its session ends. Anything else than `auth`, or
//!   nothing, gets `error` `UNAUTHENTICATED` and a close with 4401. A later `auth` of the same
//!   user moves the expiry and is answered `ready`; any other is answered `UNAUTHENTICATED` and
//!   changes nothing. At the expiry: `TOKEN_EXPIRED`, then 4401. Until `ready`, every frame the
//!   gateway sends has until the handshake's deadline and the close's grace to leave.
//! - A ping every 25 seconds; 60 seconds without a frame from the client, a pong included,
//!   close the socket with 4408. A frame or a message over 16 KiB closes it with 1009. A frame
//!   that cannot be read is answered `MALFORMED_FRAME`, and the third in a row closes with 1008.
//!   A client may send 64 messages at once, then one a second, pings and pongs included; past
//!   that, 1008: tungstenite folds the frames of a message into one, so the budget counts
//!   messages. A socket keeps at most 64 KiB for writing while its client reads nothing, and the
//!   gateway sends no frame over 32 KiB: a larger tick or trend is dropped.
//! - A client sends [`ClientFrame`]s, and receives envelopes, `{ id, type, ts, data }`: the
//!   events the gateway makes itself ([`RealtimeEvent`]), and the user's own
//!   ([`UserEventFrame`], documented as `UserEvent`), whose id alone a client resumes from.
//! - `subscribe` joins `market:{symbol}` and `trends`, all of a frame's channels or none: a name
//!   no client can ask for, or a symbol without a latest quote, is `UNKNOWN_CHANNEL`, and more
//!   than 50 market channels `TOO_MANY_CHANNELS`, without a close. The quotes are asked once a
//!   frame, for its new symbols; quotes that cannot be read refuse it as `UNKNOWN_CHANNEL` too,
//!   since the error names no symbol. `unsubscribe` leaves channels.
//! - A new channel sends its current value first: the instrument's newest tick from the node's
//!   slot, or the latest quote the check read when it is newer or the node has none; the newest
//!   trend, when the node has one.
//!   Then each connection sends at most one tick a second per instrument, always the newest, and
//!   each trend as it comes, the newest when the connection was busy: the node keeps one
//!   latest-value slot per instrument and one for the trends, which a slow connection only skips.
//!   Ticks and trends are never replayed.
//! - After `ready`, the connection joins its user's events, before anything is read for it, so
//!   that nothing appended meanwhile is lost. With a `lastEventId` it replays what came after, a
//!   page of 100 at a time, the next read once the session has sent the last; a `lastEventId`
//!   that is no event id, or that the history no longer holds, is answered `resync`, and the
//!   connection stands at the history's last id from then on. Without one it starts at that id.
//!   Each user with a connection on the node has a hub, which reads the user's history one call
//!   at a time: one read per notification, for all of the user's connections. A read that fails
//!   is made again after a backoff, from 1 second doubling up to 30, each wait drawn from the
//!   upper half of its step, so that hubs that failed together try again apart. A user's event
//!   of a type the gateway sends itself, [`RESERVED_EVENT_TYPES`], which the Valkey adapter
//!   refuses to append, is dropped with a warning. A session never
//!   sends an id at or below the last it sent, which drops what replay and live delivery both
//!   hand over. User events wait in a queue of 256 per connection; a connection whose queue a
//!   live event finds full is closed with 4008, and resumes with its `lastEventId`. Each time the
//!   node's subscription comes back, every connection replays from where it stood, in pages, since
//!   what was published while it was down never reached the node; each hub's first read then
//!   waits a random moment of up to a second, however long its backoff had grown, and its
//!   backoff starts over.
//! - On shutdown each socket gets `Close(1001)`, and up to 2 seconds for its answer; the
//!   shutdown aborts what is still open a second later.
//!
//! Its metrics are `realtime_connections_open`; `realtime_closes_total`, by `code`: the code the
//! gateway closed with, `client`, `lost`, or `aborted` for a session the shutdown aborted;
//! `realtime_events_sent_total`, by `type`, every user event counted as `user`, since their
//! producers choose their types; and `realtime_ticks_dropped_total`, the ticks superseded before
//! a connection was sent them. The warnings that every connection or hub meets at once, while
//! Valkey is down, are logged once every 10 seconds at most, with the count of those held back.

// Taken for its features, not code; named so that cargo never reports it as an unused dependency.
use workspace_hack as _;

mod channels;
mod close;
mod description;
mod events;
mod fallback;
mod follow;
mod frames;
mod gateway;
mod market;
mod metrics;
mod module_events;
mod pace;
pub mod ports;
mod session;
#[cfg(test)]
mod tests;
mod user_events;

pub use description::{
    ChannelDescription, CloseCodeDescription, GatewayDescription, PATH, description, schemas,
};
pub use events::{
    ErrorEvent, ErrorEventData, ErrorEventType, MarketQuote, RESERVED_EVENT_TYPES, ReadyEvent,
    ReadyEventData, ReadyEventType, RealtimeErrorCode, RealtimeEvent, ResyncEvent, ResyncEventData,
    ResyncEventType, TickEvent, TickEventData, TickEventType, Timestamp, TrendEvent,
    TrendEventType, TrendsTop, TrendsTopItem, UserEventFrame,
};
pub use frames::{AccessToken, ClientFrame, MalformedFrame};
pub use gateway::{Gateway, Ports};
pub use metrics::MetricsError;
pub use module_events::{
    ENTITLEMENTS_CHANGED, EntitlementsChangedEvent, EntitlementsChangedEventType, NoEventData,
};
pub use ports::{
    ConnectDecision, ConnectLimiter, EventFeed, EventHistory, EventId, FeedEvent, NotAnEventId,
    PortError, Quotes, Replay, ReplayStart, StoredEvent, Tick, Trend, UserEvent,
};
