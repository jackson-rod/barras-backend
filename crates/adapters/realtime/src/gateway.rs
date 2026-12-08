//! The gateway: its route, which `barras-api` hands to the HTTP adapter, the handler that checks
//! an upgrade before it accepts it, what every session shares, and the close of every session
//! on shutdown.

use std::collections::HashMap;
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use axum::extract::ws::WebSocketUpgrade;
use axum::extract::{ConnectInfo, State};
use axum::http::StatusCode;
use axum::http::header::RETRY_AFTER;
use axum::response::{IntoResponse, Response};
use axum::routing::{MethodRouter, get};
use barras_kernel::{AccessTokenVerifier, Clock};
use prometheus::Registry;
use tokio::sync::{Semaphore, watch};
use tokio::task::{AbortHandle, JoinHandle};
use tokio::time::{Instant, timeout};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use crate::fallback::{FALLBACK_LIMIT, FALLBACK_PEERS, FALLBACK_WINDOW, FallbackLimit};
use crate::market::Market;
use crate::metrics::{GatewayMetrics, MetricsError};
use crate::pace::{Sampler, WARN_EVERY};
use crate::ports::{ConnectDecision, ConnectLimiter, EventFeed, EventHistory, FeedEvent, Quotes};
use crate::session::{Admission, Limits, Session, Timings};
use crate::user_events::UserEvents;

/// The read buffer of each socket. tungstenite allocates it whole and keeps it, so 10,000
/// sockets cost tens of megabytes with 4 KiB, against more than a gigabyte with its default of
/// 128 KiB (spec §6.7; plan, appendix A.5).
const READ_BUFFER: usize = 4 * 1024;

/// The most a client's frame, and its message, may hold: its frames are small JSON (spec §6.7).
/// tungstenite refuses more as a capacity error, which closes the socket with 1009.
const MOST_FRAME_BYTES: usize = 16 * 1024;

/// The most a socket keeps for writing while its client reads nothing. tungstenite's default is
/// no limit, and a client that never reads but sends pings would make it queue a pong for each,
/// without end (the security audit of the gateway): past it, only the latest pong waits. It is
/// twice the largest frame the gateway sends, [`MOST_FRAME_SENT`](crate::events::MOST_FRAME_SENT).
const MOST_WRITE_BUFFER: usize = 64 * 1024;

/// How long the shutdown waits for the sessions past the close's grace, before it aborts those
/// left (the security audit of the gateway).
pub(crate) const SHUTDOWN_MARGIN: Duration = Duration::from_secs(1);

/// The ports the gateway runs on, besides the node's subscription, which
/// [`Gateway::run_feed`] takes.
pub struct Ports {
    /// Who a token belongs to, until when (ADR-0009).
    pub verifier: Arc<dyn AccessTokenVerifier>,
    /// The wall clock that tokens are verified against, and that events are dated by.
    pub clock: Arc<dyn Clock>,
    /// Each user's history of events, for the replay.
    pub history: Arc<dyn EventHistory>,
    /// The instruments' latest quotes, sent first on subscribing.
    pub quotes: Arc<dyn Quotes>,
    /// The limit on the connections an address opens (spec §6.1).
    pub limiter: Arc<dyn ConnectLimiter>,
}

/// The realtime gateway of one node: its route, and the sessions it serves. Its clones share
/// them.
#[derive(Clone)]
pub struct Gateway {
    shared: Arc<Shared>,
}

/// What every session of the node shares.
pub(crate) struct Shared {
    pub(crate) ports: Ports,
    pub(crate) timings: Timings,
    pub(crate) limits: Limits,
    /// Every session, from before its limit is checked to its end.
    pub(crate) sessions: TaskTracker,
    /// The node's places for websockets, [`Limits::sockets`] of them: each session holds one from
    /// before its upgrade to its end.
    pub(crate) places: Arc<Semaphore>,
    /// The abort handle of each session's task, until it ends.
    running: Mutex<HashMap<u64, AbortHandle>>,
    next_session: AtomicU64,
    /// Whether the node's subscription is up: from the feed's first `Subscribed` on, until the
    /// feed ends.
    pub(crate) subscribed: watch::Sender<bool>,
    /// Cancelled when the node shuts down: every session then closes with 1001.
    pub(crate) shutdown: CancellationToken,
    /// Cancelled when the node's subscription has ended for good: every session then closes with
    /// 1013, since nothing reaches the node any more.
    pub(crate) feed_ended: CancellationToken,
    pub(crate) metrics: GatewayMetrics,
    /// The latest tick of each instrument and the latest trend, which the feed writes.
    pub(crate) market: Market,
    /// The hub of each user with a connection here, which the feed tells of their new events.
    pub(crate) users: Arc<UserEvents>,
    /// The limit on upgrades while the limiter cannot be asked.
    pub(crate) fallback: FallbackLimit,
    /// The warnings of a limiter that cannot be asked, and of quotes that cannot be read, which
    /// every connection meets at once while Valkey is down.
    pub(crate) limit_failures: Sampler,
    pub(crate) quote_failures: Sampler,
}

impl Gateway {
    /// The gateway on `ports`, with the times of the spec, recording its metrics in `registry`:
    /// the one the composition root hands the HTTP adapter's too, so that its internal port
    /// serves both. Fails only when the registry holds them already.
    pub fn new(ports: Ports, registry: &Registry) -> Result<Self, MetricsError> {
        Self::with_settings(ports, Timings::SPEC, Limits::SPEC, registry)
    }

    pub(crate) fn with_settings(
        ports: Ports,
        timings: Timings,
        limits: Limits,
        registry: &Registry,
    ) -> Result<Self, MetricsError> {
        let metrics = GatewayMetrics::register(registry)?;
        let shutdown = CancellationToken::new();
        let users = UserEvents::new(ports.history.clone(), limits.per_user, shutdown.clone());
        Ok(Self {
            shared: Arc::new(Shared {
                ports,
                timings,
                limits,
                sessions: TaskTracker::new(),
                places: Arc::new(Semaphore::new(limits.sockets)),
                running: Mutex::new(HashMap::new()),
                next_session: AtomicU64::new(0),
                subscribed: watch::Sender::new(false),
                shutdown,
                feed_ended: CancellationToken::new(),
                metrics,
                market: Market::new(),
                users,
                fallback: FallbackLimit::new(
                    FALLBACK_LIMIT,
                    FALLBACK_WINDOW,
                    FALLBACK_PEERS,
                    Instant::now(),
                ),
                limit_failures: Sampler::new(WARN_EVERY),
                quote_failures: Sampler::new(WARN_EVERY),
            }),
        })
    }

    /// The route a websocket upgrade asks for, which the HTTP adapter serves at
    /// [`PATH`](crate::PATH). Its handler takes the peer's address as `ConnectInfo<SocketAddr>`,
    /// which the server hands every request.
    pub fn route(&self) -> MethodRouter {
        get(connect).with_state(self.clone())
    }

    /// Reads the node's subscription for as long as it lasts: it returns once the feed ends, or
    /// once [`shutdown`](Self::shutdown) is called. Until the feed's first
    /// [`FeedEvent::Subscribed`], from each [`FeedEvent::Dropped`] to the next `Subscribed`, and
    /// once the feed has ended, every new connection is closed with 1013, since the node could
    /// neither replay nor fan out to it; the feed's end closes the open ones with 1013 too. Each
    /// later `Subscribed` replays every connection from where it stands: what was published
    /// while the subscription was down never reached the node.
    pub async fn run_feed(&self, mut feed: Box<dyn EventFeed>) {
        loop {
            let event = tokio::select! {
                biased;
                () = self.shared.shutdown.cancelled() => return,
                event = feed.next() => event,
            };
            match event {
                // The first finds no connection to replay, since none is let in before it.
                Some(FeedEvent::Subscribed) => {
                    self.shared.subscribed.send_replace(true);
                    self.shared.users.resubscribed();
                }
                Some(FeedEvent::Tick(tick)) => self.shared.market.publish_tick(&tick),
                Some(FeedEvent::Trend(trend)) => self.shared.market.publish_trend(&trend),
                Some(FeedEvent::UserEvent { user, id }) => self.shared.users.notify(user, id),
                Some(FeedEvent::Dropped) => {
                    self.shared.subscribed.send_replace(false);
                }
                None => break,
            }
        }
        tracing::warn!("the node's subscription to the realtime events ended");
        self.shared.subscribed.send_replace(false);
        self.shared.feed_ended.cancel();
    }

    /// Closes every session with 1001, each waiting up to 2 seconds for its client's answer, and
    /// returns once all have ended, or 3 seconds after it was called, aborting the sessions left
    /// then; a session that starts afterwards is closed with 1001 at once. An upgrade whose 101
    /// cannot leave is not waited for past those 3 seconds either. hyper hands a connection over
    /// at the upgrade, so the HTTP server's drain never waits for a websocket: `barras-api`
    /// awaits this within its drain of 10 seconds (spec §6.9; plan, appendix A.4).
    pub async fn shutdown(&self) {
        self.shared.shutdown.cancel();
        self.shared.sessions.close();
        let limit = self.shared.timings.close_grace + SHUTDOWN_MARGIN;
        if timeout(limit, self.shared.sessions.wait()).await.is_ok() {
            return;
        }
        let left: Vec<AbortHandle> = self
            .shared
            .running()
            .drain()
            .map(|(_, handle)| handle)
            .collect();
        tracing::warn!(
            left = left.len(),
            "aborted the websockets still open past the close's grace"
        );
        // Each session counts itself as `aborted` in `realtime_closes_total` as its task drops it.
        for handle in left {
            handle.abort();
        }
    }

    #[cfg(test)]
    pub(crate) fn shared(&self) -> Arc<Shared> {
        self.shared.clone()
    }

    /// What to do with an upgrade from `peer`: refuse it when its address is over the limit;
    /// otherwise accept it, and say whether the session may start.
    async fn admit(&self, peer: IpAddr) -> Verdict {
        match self.shared.ports.limiter.check(peer).await {
            Ok(ConnectDecision::Allowed) if *self.shared.subscribed.borrow() => {
                Verdict::Upgrade(Admission::Open)
            }
            Ok(ConnectDecision::Allowed) => Verdict::Upgrade(Admission::TryAgainLater),
            Ok(ConnectDecision::Limited { retry_after }) => Verdict::TooMany { retry_after },
            // The node can serve no session without the store, but the count goes on, on the
            // node alone, so that a peer cannot make it open sockets without end meanwhile.
            Err(error) => {
                error.log(
                    "the connection limit could not be checked",
                    &self.shared.limit_failures,
                );
                match self.shared.fallback.check(peer, Instant::now()) {
                    ConnectDecision::Allowed => Verdict::Upgrade(Admission::TryAgainLater),
                    ConnectDecision::Limited { retry_after } => Verdict::TooMany { retry_after },
                }
            }
        }
    }
}

impl Shared {
    /// Runs `session` as a task of its own, tracked until it ends, which the shutdown aborts when
    /// it outlasts the close's grace.
    pub(crate) fn spawn_session<F>(self: &Arc<Self>, session: F) -> JoinHandle<()>
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let id = self.next_session.fetch_add(1, Ordering::Relaxed);
        // Held until the handle is in, so that the task cannot take it out before.
        let mut running = self.running();
        let shared = self.clone();
        let handle = self.sessions.spawn(async move {
            session.await;
            shared.running().remove(&id);
        });
        running.insert(id, handle.abort_handle());
        handle
    }

    /// The sessions' abort handles. A map of handles is whole enough after any panic.
    fn running(&self) -> MutexGuard<'_, HashMap<u64, AbortHandle>> {
        self.running.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// What the handler does with an upgrade.
enum Verdict {
    /// Accepts it, and runs the session as admitted.
    Upgrade(Admission),
    /// Refuses it with a bare 429: the peer may try again after `retry_after`.
    TooMany { retry_after: Duration },
}

/// The upgrade's handler. Every check that can refuse the connection runs before `on_upgrade`,
/// which comes last: an answer given after it would leave an upgrade pending, which hyper
/// still completes.
async fn connect(
    State(gateway): State<Gateway>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    upgrade: WebSocketUpgrade,
) -> Response {
    // Before the limit is checked, which can take a second, so that the shutdown waits for the
    // session from its start; dropped with the callback when the upgrade fails.
    let tracked = gateway.shared.sessions.token();
    let admission = match gateway.admit(peer_of(peer)).await {
        Verdict::Upgrade(admission) => admission,
        Verdict::TooMany { retry_after } => return too_many_requests(retry_after),
    };
    // Past the node's ceiling, the upgrade is taken and closed with 1013 at once, as it is while
    // the node cannot serve; such a session holds no place, and ends as soon as its close is out.
    let place = gateway.shared.places.clone().try_acquire_owned().ok();
    let admission = match place {
        Some(_) => admission,
        None => Admission::TryAgainLater,
    };
    upgrade
        .read_buffer_size(READ_BUFFER)
        // Each frame goes to the socket at once, rather than gathered first.
        .write_buffer_size(0)
        .max_write_buffer_size(MOST_WRITE_BUFFER)
        .max_frame_size(MOST_FRAME_BYTES)
        .max_message_size(MOST_FRAME_BYTES)
        .on_failed_upgrade(|_| tracing::debug!("a websocket upgrade failed"))
        .on_upgrade(move |socket| async move {
            let shared = gateway.shared;
            let session = Session::new(socket, shared.clone(), place);
            shared.spawn_session(async move {
                session.run(admission).await;
            });
            drop(tracked);
        })
}

/// The address the limit counts `peer` by: an IPv4 address that a dual-stack listener hands over
/// as IPv6 (`::ffff:a.b.c.d`) is itself, rather than one of the many in a /64 (the security
/// audit of the gateway).
fn peer_of(peer: SocketAddr) -> IpAddr {
    peer.ip().to_canonical()
}

/// A bare 429, whose `Retry-After` is `retry_after` in whole seconds, rounded up: the HTTP
/// adapter's safety net makes it the `RATE_LIMITED` envelope, keeping the header.
fn too_many_requests(retry_after: Duration) -> Response {
    let seconds = retry_after.as_secs() + u64::from(retry_after.subsec_nanos() > 0);
    (
        StatusCode::TOO_MANY_REQUESTS,
        [(RETRY_AFTER, seconds.to_string())],
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_peer_is_its_address_as_ipv4_when_written_as_ipv6() {
        for (peer, address) in [
            ("[::ffff:203.0.113.7]:50000", "203.0.113.7"),
            ("203.0.113.7:50000", "203.0.113.7"),
            ("[2001:db8::7]:50000", "2001:db8::7"),
        ] {
            let peer: SocketAddr = peer.parse().unwrap();

            assert_eq!(peer_of(peer), address.parse::<IpAddr>().unwrap(), "{peer}");
        }
    }

    #[test]
    fn retry_after_is_in_whole_seconds_rounded_up() {
        for (retry_after, header) in [
            (Duration::from_millis(1), "1"),
            (Duration::from_millis(999), "1"),
            (Duration::from_secs(1), "1"),
            (Duration::from_millis(1001), "2"),
            (Duration::from_nanos(59_000_000_001), "60"),
            (Duration::ZERO, "0"),
        ] {
            let answer = too_many_requests(retry_after);

            assert_eq!(answer.status(), StatusCode::TOO_MANY_REQUESTS);
            assert_eq!(answer.headers()[RETRY_AFTER], header, "{retry_after:?}");
        }
    }
}
