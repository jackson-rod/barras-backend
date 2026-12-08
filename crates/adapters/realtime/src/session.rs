//! One client's session, from the upgrade to the close (spec §6.2 to §6.8): the handshake by the
//! first frame, the re-authentication that moves the token's expiry, and the close at that
//! expiry; the pings, and the close of a silent socket; the close of one that sends a frame over
//! the limit, or three frames in a row it cannot read; the channels the client asks for, and the
//! ticks and trends they carry (§6.4, §6.5); the user's events, replayed from `lastEventId`, and
//! the close of a connection that cannot keep up with them (§6.6); the close when the node shuts
//! down (§6.9).

use std::error::Error as _;
use std::future::poll_fn;
use std::sync::Arc;
use std::task::Poll;
use std::time::Duration;

use async_trait::async_trait;
use axum::body::Bytes;
use axum::extract::ws::{CloseFrame, Message, Utf8Bytes, WebSocket};
use barras_kernel::UserId;
use time::OffsetDateTime;
use tokio::sync::OwnedSemaphorePermit;
use tokio::time::{Instant, sleep_until, timeout, timeout_at};
use tokio_tungstenite::tungstenite;

use crate::channels::{Channel, Channels};
use crate::close::CloseReason;
use crate::events::{
    ErrorEvent, ReadyEvent, RealtimeErrorCode, RealtimeEvent, ResyncEvent, TickEvent, written,
};
use crate::follow::Follow;
use crate::frames::{AccessToken, ClientFrame, MalformedFrame};
use crate::gateway::Shared;
use crate::metrics::EventType;
use crate::ports::{EventId, Tick};
use crate::user_events::{Delivery, JoinStart, Membership};

/// How many unreadable frames in a row close the socket (spec §6.8).
const MOST_MALFORMED_IN_A_ROW: u8 = 3;

/// The least time between two ticks of one instrument on one connection (spec §6.5).
const TICK_SPACING: Duration = Duration::from_secs(1);

/// How long the session's steps may take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Timings {
    /// From the upgrade to the client's auth frame (spec §6.2).
    pub(crate) handshake: Duration,
    /// Between two pings (spec §6.7).
    pub(crate) ping_every: Duration,
    /// How long the client may send no frame, a pong included, before its socket closes with
    /// 4408 (spec §6.7; plan, refinement 4). Also how long a frame may take to leave: a socket
    /// that takes none for as long is as dead as one that sends none.
    pub(crate) idle: Duration,
    /// From the gateway's close to the client's answer, after which the socket is dropped
    /// (plan, appendix A.4).
    pub(crate) close_grace: Duration,
}

impl Timings {
    /// The spec's.
    pub(crate) const SPEC: Self = Self {
        handshake: Duration::from_secs(5),
        ping_every: Duration::from_secs(25),
        idle: Duration::from_secs(60),
        close_grace: Duration::from_secs(2),
    };
}

/// How much a client may ask of the node (the security audit of the gateway).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Limits {
    /// How many messages a client may send at once, from a budget that refills by one each
    /// `message_every`: enough for an app that subscribes to 50 symbols one frame at a time.
    /// tungstenite folds the frames of a message into one, so the budget counts messages.
    pub(crate) message_burst: u32,
    pub(crate) message_every: Duration,
    /// How many connections of one user a node takes at once.
    pub(crate) per_user: usize,
    /// How many websockets the node holds at once, from the upgrade to the session's end.
    pub(crate) sockets: usize,
}

impl Limits {
    /// The gateway's: a burst of 64 messages, then one a second; 8 connections of a user;
    /// [`MOST_SOCKETS`] websockets on the node.
    pub(crate) const SPEC: Self = Self {
        message_burst: 64,
        message_every: Duration::from_secs(1),
        per_user: 8,
        sockets: MOST_SOCKETS,
    };
}

/// How many websockets one node holds at once: more than the 10,000 one node must hold (spec
/// §1), which the load smoke opens, and few enough that they never starve the process. The limit
/// on upgrades counts each address on its own, so without this a botnet, or the addresses of one
/// IPv6 /48, could hold hundreds of thousands of sockets nobody authenticated, each for up to the
/// 7 seconds of a handshake and its close (the whole-branch security audit).
pub(crate) const MOST_SOCKETS: usize = 12_000;

/// Whether a session may start, as the handler found before the upgrade.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Admission {
    Open,
    /// The node cannot serve it now: the session closes with 1013 at once (plan, refinement 3).
    TryAgainLater,
}

/// How a session ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ending {
    /// The gateway closed the socket, for this reason.
    Closed(CloseReason),
    /// The client closed it.
    ClientClosed,
    /// It ended without a close: the connection broke, or took no frame for too long.
    Lost,
}

/// The websocket a session runs on: axum's, or a channel pair in the tests, so that the
/// session's time is tokio's paused clock there.
#[async_trait]
pub(crate) trait Socket: Send {
    /// The next message from the client; `None` once the connection has ended. Dropping the
    /// future loses no message.
    async fn recv(&mut self) -> Option<Result<Message, axum::Error>>;

    async fn send(&mut self, message: Message) -> Result<(), axum::Error>;
}

#[async_trait]
impl Socket for WebSocket {
    async fn recv(&mut self) -> Option<Result<Message, axum::Error>> {
        WebSocket::recv(self).await
    }

    async fn send(&mut self, message: Message) -> Result<(), axum::Error> {
        WebSocket::send(self, message).await
    }
}

/// Where a session stands.
#[derive(Debug, Clone, Copy)]
enum Phase {
    /// Waiting for the auth frame, until `deadline`.
    Handshake { deadline: Instant },
    /// Authenticated as `user`, and joined to the user's events, waiting for the history's last
    /// id, the connection's baseline, before it answers `ready`, until the handshake's
    /// `deadline`. The client's frames wait meanwhile.
    Joining {
        user: UserId,
        expiry: Option<Instant>,
        deadline: Instant,
        /// When the token expires, for `ready`.
        expires_at: OffsetDateTime,
        /// The client's `lastEventId` was no event id: `resync` follows `ready`.
        resync: bool,
    },
    /// Authenticated as `user`, until `expiry`, or for as long as the runtime's clock can tell
    /// when it has none.
    Ready {
        user: UserId,
        expiry: Option<Instant>,
    },
}

/// What a step leaves the session to do.
enum Flow {
    Continue,
    Close(CloseReason),
    End(Ending),
}

/// One client's session.
pub(crate) struct Session<S> {
    socket: S,
    shared: Arc<Shared>,
    phase: Phase,
    /// When the client last sent a frame, a ping or a pong included.
    heard_at: Instant,
    next_ping: Instant,
    /// Unreadable frames since the last one the session could read.
    malformed_in_a_row: u8,
    /// What is left of the messages the client may send.
    budget: MessageBudget,
    /// The channels the client asked for, each with the node's slot it follows.
    channels: Channels<Follow>,
    /// The user's events, once authenticated.
    inbox: Option<Inbox>,
    /// The node's place the session holds until it ends; none for a session past the node's
    /// ceiling, which closes at once.
    _place: Option<OwnedSemaphorePermit>,
}

/// A session's end of its user's events.
struct Inbox {
    queue: tokio::sync::mpsc::Receiver<Delivery>,
    membership: Membership,
    /// The last event id the client has: sent to it, or its `lastEventId`, or the baseline it
    /// joined at. No id at or below it is sent, which drops what replay and live delivery both
    /// hand over.
    last_sent: Option<EventId>,
}

impl<S: Socket> Session<S> {
    /// The session of `socket`, which holds `place` until it ends.
    pub(crate) fn new(socket: S, shared: Arc<Shared>, place: Option<OwnedSemaphorePermit>) -> Self {
        let now = Instant::now();
        let timings = shared.timings;
        let budget = MessageBudget::new(shared.limits.message_burst, now);
        Self {
            socket,
            shared,
            phase: Phase::Handshake {
                deadline: now + timings.handshake,
            },
            heard_at: now,
            next_ping: now + timings.ping_every,
            malformed_in_a_row: 0,
            budget,
            channels: Channels::default(),
            inbox: None,
            _place: place,
        }
    }

    /// Runs the session until it ends, counted as open meanwhile, and says how it ended, which
    /// is counted too.
    pub(crate) async fn run(mut self, admission: Admission) -> Ending {
        let open = self.shared.metrics.opened();
        let ending = self.serve(admission).await;
        // The socket, the user's events and the node's place go first, so that a session counted
        // as ended holds none of them.
        drop(self);
        open.ended(ending);
        ending
    }

    async fn serve(&mut self, admission: Admission) -> Ending {
        if admission == Admission::TryAgainLater {
            return self.close_at_once(CloseReason::TryAgainLater).await;
        }
        let timer = sleep_until(self.deadline());
        tokio::pin!(timer);
        loop {
            timer.as_mut().reset(self.deadline());
            let flow = tokio::select! {
                biased;
                () = self.shared.shutdown.cancelled() => Flow::Close(CloseReason::GoingAway),
                () = self.shared.feed_ended.cancelled() => Flow::Close(CloseReason::TryAgainLater),
                () = &mut timer => self.on_deadline().await,
                message = self.socket.recv(), if !self.joining() => self.on_message(message).await,
                delivery = next_delivery(&mut self.inbox) => self.on_delivery(delivery).await,
                () = changed(&mut self.channels) => self.send_followed().await,
            };
            match flow {
                Flow::Continue => {}
                Flow::Close(reason) => return self.close(reason).await,
                Flow::End(ending) => return ending,
            }
        }
    }

    /// Whether the session waits for its baseline before `ready`.
    fn joining(&self) -> bool {
        matches!(self.phase, Phase::Joining { .. })
    }

    /// When the session next has something to do on its own: refuse a late handshake, close at
    /// the token's expiry or after the client's silence, ping, or send a tick held back.
    fn deadline(&self) -> Instant {
        let now = Instant::now();
        let silent_at = self.heard_at + self.shared.timings.idle;
        let own = match self.phase {
            Phase::Handshake { deadline } | Phase::Joining { deadline, .. } => Some(deadline),
            Phase::Ready { expiry, .. } => expiry,
        };
        let followed = self
            .channels
            .values()
            .filter_map(|follow| follow.wakes_at(now));
        own.into_iter()
            .chain(followed)
            .fold(self.next_ping.min(silent_at), Instant::min)
    }

    async fn on_deadline(&mut self) -> Flow {
        let now = Instant::now();
        match self.phase {
            Phase::Handshake { deadline } if now >= deadline => {
                return self.refuse_handshake().await;
            }
            // The token was accepted, but the node could not read where the connection starts.
            Phase::Joining { deadline, .. } if now >= deadline => {
                return Flow::Close(CloseReason::TryAgainLater);
            }
            Phase::Ready {
                expiry: Some(expiry),
                ..
            } if now >= expiry => {
                return self
                    .send_error(RealtimeErrorCode::TokenExpired)
                    .await
                    .then(Flow::Close(CloseReason::Unauthenticated));
            }
            _ => {}
        }
        if now >= self.heard_at + self.shared.timings.idle {
            return Flow::Close(CloseReason::Silent);
        }
        if now >= self.next_ping {
            self.next_ping = now + self.shared.timings.ping_every;
            let sent = self.send(Message::Ping(Bytes::new())).await;
            if sent != Sent::Yes {
                return sent.then(Flow::Continue);
            }
        }
        self.send_followed().await
    }

    async fn on_message(&mut self, message: Option<Result<Message, axum::Error>>) -> Flow {
        let message = match message {
            Some(Ok(message)) => message,
            Some(Err(error)) if is_too_big(&error) => return Flow::Close(CloseReason::TooBig),
            Some(Err(_)) | None => return Flow::End(Ending::Lost),
        };
        self.heard_at = Instant::now();
        let limits = self.shared.limits;
        if !matches!(message, Message::Close(_)) && !self.budget.take(&limits, self.heard_at) {
            return Flow::Close(CloseReason::TooManyMessages);
        }
        match message {
            Message::Close(_) => Flow::End(self.answer_close().await),
            Message::Ping(_) | Message::Pong(_) => Flow::Continue,
            Message::Text(text) => {
                let frame = ClientFrame::read(text.as_str());
                // The frame may hold a token: nothing of it outlives its reading.
                drop(text);
                self.on_frame(frame).await
            }
            Message::Binary(_) => self.on_frame(Err(MalformedFrame::NotText)).await,
        }
    }

    async fn on_frame(&mut self, frame: Result<ClientFrame, MalformedFrame>) -> Flow {
        let (user, frame) = match (self.phase, frame) {
            (
                Phase::Handshake { .. },
                Ok(ClientFrame::Auth {
                    token,
                    last_event_id,
                }),
            ) => return self.authenticate(token, last_event_id).await,
            (Phase::Handshake { .. }, _) => return self.refuse_handshake().await,
            // Never read: the client's frames wait until `ready`.
            (Phase::Joining { .. }, _) => return Flow::Continue,
            (Phase::Ready { .. }, Err(malformed)) => return self.on_malformed(malformed).await,
            (Phase::Ready { user, .. }, Ok(frame)) => (user, frame),
        };
        self.malformed_in_a_row = 0;
        match frame {
            ClientFrame::Auth { token, .. } => self.reauthenticate(user, token).await,
            ClientFrame::Subscribe { channels } => self.subscribe(&channels).await,
            ClientFrame::Unsubscribe { channels } => match self.channels.unsubscribe(&channels) {
                Ok(()) => Flow::Continue,
                Err(code) => self.send_error(code).await.then(Flow::Continue),
            },
        }
    }

    /// Joins the channels `names` names, all or none, each sending its current value first: the
    /// instrument's newest tick, from the node's slot or from the quotes, whichever is newer, and
    /// the newest trend when the node has one. The quotes are asked once for every new symbol, and one
    /// without a latest quote is unknown; so is every symbol of the frame when the quotes cannot
    /// be asked, since the error names no symbol.
    async fn subscribe(&mut self, names: &[String]) -> Flow {
        let joining = match self.channels.to_join(names) {
            Ok(joining) => joining,
            Err(code) => return self.send_error(code).await.then(Flow::Continue),
        };
        let quotes = match quotes_of(&self.shared, &joining).await {
            Lookup::Found(quotes) => quotes,
            Lookup::Unknown => {
                return self
                    .send_error(RealtimeErrorCode::UnknownChannel)
                    .await
                    .then(Flow::Continue);
            }
            Lookup::Interrupted => return Flow::Close(CloseReason::GoingAway),
        };
        let mut quotes = quotes.into_iter();
        for channel in joining {
            let (slot, spacing, kind) = match &channel {
                Channel::Market(symbol) => (
                    self.shared.market.instrument(symbol),
                    TICK_SPACING,
                    EventType::Tick,
                ),
                Channel::Trends => (
                    self.shared.market.trends(),
                    Duration::ZERO,
                    EventType::Trend,
                ),
            };
            let quote = channel.symbol().and_then(|_| quotes.next());
            let (follow, current) = Follow::begin(slot, spacing);
            self.channels.join(channel, follow);
            // The node's slot misses what came while its subscription was down, or while it
            // lagged: the quote just read wins when it is newer.
            let first = match (current, quote) {
                (Some(frame), Some(tick)) if tick.at > frame.at => written(TickEvent::of(&tick)),
                (Some(frame), _) => Some(frame.text.clone()),
                (None, Some(tick)) => written(TickEvent::of(&tick)),
                (None, None) => None,
            };
            if let Some(text) = first {
                let sent = self.send_frame(kind, text).await;
                if sent != Sent::Yes {
                    return sent.then(Flow::Continue);
                }
            }
        }
        Flow::Continue
    }

    /// Sends every followed value that is due: the newest of each slot whose follow may send.
    async fn send_followed(&mut self) -> Flow {
        let now = Instant::now();
        let due: Vec<_> = self
            .channels
            .iter_mut()
            .filter_map(|(channel, follow)| {
                let kind = match channel {
                    Channel::Market(_) => EventType::Tick,
                    Channel::Trends => EventType::Trend,
                };
                follow.take(now).map(|outgoing| (kind, outgoing))
            })
            .collect();
        for (kind, outgoing) in due {
            if kind == EventType::Tick {
                self.shared.metrics.ticks_dropped(outgoing.superseded);
            }
            let sent = self.send_frame(kind, outgoing.frame.text.clone()).await;
            if sent != Sent::Yes {
                return sent.then(Flow::Continue);
            }
        }
        Flow::Continue
    }

    /// Answers a frame the session cannot read with `MALFORMED_FRAME`, which never quotes it;
    /// the third in a row also closes the socket.
    async fn on_malformed(&mut self, malformed: MalformedFrame) -> Flow {
        self.malformed_in_a_row = self.malformed_in_a_row.saturating_add(1);
        tracing::debug!(%malformed, in_a_row = self.malformed_in_a_row, "a client's frame could not be read");
        let then = if self.malformed_in_a_row >= MOST_MALFORMED_IN_A_ROW {
            Flow::Close(CloseReason::Unreadable)
        } else {
            Flow::Continue
        };
        self.send_error(RealtimeErrorCode::MalformedFrame)
            .await
            .then(then)
    }

    /// Verifies the first frame's token and joins the user's events, before anything is read for
    /// the connection; or refuses the session. A connection that resumes after `last_event_id` is
    /// answered `ready` at once, since its replay holds every event after that id. Any other is
    /// answered `ready` once its baseline, the history's last id, is read: an app that refetches
    /// on `ready` then gets each event from its refetch or from the socket. A `last_event_id`
    /// that is no event id, such as the id of an event the gateway made itself, is answered
    /// `resync` after `ready`.
    async fn authenticate(&mut self, token: AccessToken, last_event_id: Option<String>) -> Flow {
        let now = self.shared.ports.clock.now();
        let verified = self.shared.ports.verifier.verify(token.expose(), now);
        drop(token);
        let Ok(principal) = verified else {
            return self.refuse_handshake().await;
        };
        let Phase::Handshake { deadline } = self.phase else {
            return Flow::Continue;
        };
        let resumed = last_event_id.map(|id| id.parse::<EventId>());
        let (start, last_sent) = match resumed {
            Some(Ok(id)) => (JoinStart::After(id), Some(id)),
            Some(Err(_)) | None => (JoinStart::Now, None),
        };
        let Some((queue, membership)) = self.shared.users.join(principal.user_id, start) else {
            return Flow::Close(CloseReason::TooManyConnections);
        };
        self.inbox = Some(Inbox {
            queue,
            membership,
            last_sent,
        });
        let user = principal.user_id;
        let expiry = expiry_of(principal.expires_at, now);
        if start == JoinStart::Now {
            self.phase = Phase::Joining {
                user,
                expiry,
                deadline,
                expires_at: principal.expires_at,
                resync: resumed.is_some(),
            };
            return Flow::Continue;
        }
        self.phase = Phase::Ready { user, expiry };
        self.send_event(ReadyEvent::new(now, principal.expires_at))
            .await
            .then(Flow::Continue)
    }

    /// Answers `ready` to a joining connection whose baseline is read, and `resync` after it
    /// when its `lastEventId` was no event id.
    async fn become_ready(&mut self) -> Flow {
        let Phase::Joining {
            user,
            expiry,
            expires_at,
            resync,
            ..
        } = self.phase
        else {
            return Flow::Continue;
        };
        self.phase = Phase::Ready { user, expiry };
        let now = self.shared.ports.clock.now();
        let sent = self.send_event(ReadyEvent::new(now, expires_at)).await;
        if sent != Sent::Yes || !resync {
            return sent.then(Flow::Continue);
        }
        self.send_event(ResyncEvent::new(now))
            .await
            .then(Flow::Continue)
    }

    /// Sends what the user's hub handed the connection: an event it has not sent, a resync; or
    /// takes its baseline, or asks for the next page of its replay. A connection the hub dropped,
    /// since it could not keep up, closes with 4008 at once, whatever its queue still holds.
    async fn on_delivery(&mut self, delivery: Option<Delivery>) -> Flow {
        let Some(inbox) = &mut self.inbox else {
            return Flow::Continue;
        };
        let Some(delivery) = delivery.filter(|_| !inbox.queue.is_closed()) else {
            return Flow::Close(CloseReason::FellBehind);
        };
        match delivery {
            Delivery::Event { id, text } => {
                if inbox.last_sent.is_some_and(|last| id <= last) {
                    return Flow::Continue;
                }
                inbox.last_sent = Some(id);
                self.send_frame(EventType::User, text)
                    .await
                    .then(Flow::Continue)
            }
            Delivery::Baseline(last) => {
                inbox.last_sent = last;
                self.become_ready().await
            }
            Delivery::Resync(last) => {
                inbox.last_sent = last;
                let now = self.shared.ports.clock.now();
                self.send_event(ResyncEvent::new(now))
                    .await
                    .then(Flow::Continue)
            }
            Delivery::More => {
                inbox.membership.more();
                Flow::Continue
            }
        }
    }

    /// Verifies a later frame's token: one of the same user moves the expiry, and is answered
    /// `ready` with it; any other is refused, and the session stays as it was.
    async fn reauthenticate(&mut self, user: UserId, token: AccessToken) -> Flow {
        let now = self.shared.ports.clock.now();
        let verified = self.shared.ports.verifier.verify(token.expose(), now);
        drop(token);
        match verified {
            Ok(principal) if principal.user_id == user => {
                self.phase = Phase::Ready {
                    user,
                    expiry: expiry_of(principal.expires_at, now),
                };
                self.send_event(ReadyEvent::new(now, principal.expires_at))
                    .await
                    .then(Flow::Continue)
            }
            _ => self
                .send_error(RealtimeErrorCode::Unauthenticated)
                .await
                .then(Flow::Continue),
        }
    }

    async fn refuse_handshake(&mut self) -> Flow {
        self.send_error(RealtimeErrorCode::Unauthenticated)
            .await
            .then(Flow::Close(CloseReason::Unauthenticated))
    }

    async fn send_error(&mut self, code: RealtimeErrorCode) -> Sent {
        let now = self.shared.ports.clock.now();
        self.send_event(ErrorEvent::new(now, code)).await
    }

    /// Sends `event`. One that cannot be written is logged and left out.
    async fn send_event(&mut self, event: impl Into<RealtimeEvent>) -> Sent {
        let event = event.into();
        let kind = event.event_type();
        match written(event) {
            Some(text) => self.send_frame(kind, text).await,
            None => Sent::Yes,
        }
    }

    /// Sends the frame `text`, an event of `kind`, which is counted once it went out.
    async fn send_frame(&mut self, kind: EventType, text: Utf8Bytes) -> Sent {
        let sent = self.send(Message::Text(text)).await;
        if sent == Sent::Yes {
            self.shared.metrics.sent(kind);
        }
        sent
    }

    /// The latest instant a frame may take to leave. Before the session is ready, the
    /// handshake's deadline and the close's grace: a socket nobody authenticated never outlives
    /// them, even when its client reads nothing (the security audit of the gateway). Once ready,
    /// as long as the client may stay silent.
    fn send_by(&self) -> Instant {
        match self.phase {
            Phase::Handshake { deadline } | Phase::Joining { deadline, .. } => {
                deadline + self.shared.timings.close_grace
            }
            Phase::Ready { .. } => Instant::now() + self.shared.timings.idle,
        }
    }

    /// Sends `message`, by [`send_by`](Self::send_by), and until the node shuts down: a frame
    /// stuck behind a client that reads nothing never holds the shutdown.
    async fn send(&mut self, message: Message) -> Sent {
        let sending = timeout_at(self.send_by(), self.socket.send(message));
        tokio::select! {
            biased;
            sent = sending => match sent {
                Ok(Ok(())) => Sent::Yes,
                Ok(Err(_)) | Err(_) => Sent::Lost,
            },
            () = self.shared.shutdown.cancelled() => Sent::Interrupted,
        }
    }

    /// Sends the close of `reason`, and waits for the client's answer, reading and dropping
    /// whatever comes before it, for `close_grace` at most.
    async fn close(&mut self, reason: CloseReason) -> Ending {
        let frame = CloseFrame {
            code: reason.code(),
            reason: Utf8Bytes::from_static(reason.meaning()),
        };
        let grace_ends = (Instant::now() + self.shared.timings.close_grace).min(self.send_by());
        let answered = async {
            if self.socket.send(Message::Close(Some(frame))).await.is_err() {
                return;
            }
            while let Some(Ok(message)) = self.socket.recv().await {
                if matches!(message, Message::Close(_)) {
                    return;
                }
            }
        };
        let _ = timeout_at(grace_ends, answered).await;
        tracing::debug!(code = reason.code(), "closed a websocket");
        Ending::Closed(reason)
    }

    /// Sends the close of `reason`, and drops the socket without waiting for the client's
    /// answer: for a session the node cannot serve, which a peer may open again and again.
    async fn close_at_once(&mut self, reason: CloseReason) -> Ending {
        let frame = CloseFrame {
            code: reason.code(),
            reason: Utf8Bytes::from_static(reason.meaning()),
        };
        let _ = self.send(Message::Close(Some(frame))).await;
        Ending::Closed(reason)
    }

    /// The client closed first: tungstenite answers on the next read, which then sees the end.
    async fn answer_close(&mut self) -> Ending {
        let ended = async { while let Some(Ok(_)) = self.socket.recv().await {} };
        let _ = timeout(self.shared.timings.close_grace, ended).await;
        Ending::ClientClosed
    }
}

/// Whether a frame reached the socket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
enum Sent {
    Yes,
    /// The connection broke, or took no frame for too long: the session ends.
    Lost,
    /// The node shut down before the frame left: the session closes with 1001.
    Interrupted,
}

impl Sent {
    /// `flow` once the frame went out; what ends the session otherwise.
    fn then(self, flow: Flow) -> Flow {
        match self {
            Self::Yes => flow,
            Self::Lost => Flow::End(Ending::Lost),
            Self::Interrupted => Flow::Close(CloseReason::GoingAway),
        }
    }
}

/// What is left of the messages a client may send: a burst, refilled by one message each period
/// (the security audit of the gateway). Each message but a close takes one, pings and pongs
/// included: every message costs the node a read, and some a call to Valkey. tungstenite folds
/// the frames of a message into one before the session sees it, so the budget counts messages,
/// not frames; the limit of 16 KiB on a message bounds what one costs.
#[derive(Debug, Clone, Copy)]
struct MessageBudget {
    left: u32,
    /// When the budget last earned a message, or was full.
    refilled_at: Instant,
}

impl MessageBudget {
    fn new(burst: u32, now: Instant) -> Self {
        Self {
            left: burst,
            refilled_at: now,
        }
    }

    /// Takes a message at `now`, after the messages earned since the last; `false` when none is
    /// left.
    fn take(&mut self, limits: &Limits, now: Instant) -> bool {
        let period = limits.message_every.as_nanos().max(1);
        let elapsed = now.saturating_duration_since(self.refilled_at).as_nanos();
        let earned = u32::try_from(elapsed / period).unwrap_or(u32::MAX);
        if earned > 0 {
            self.left = self.left.saturating_add(earned).min(limits.message_burst);
            self.refilled_at = if self.left == limits.message_burst {
                now
            } else {
                self.refilled_at + limits.message_every * earned
            };
        }
        match self.left.checked_sub(1) {
            Some(left) => {
                self.left = left;
                true
            }
            None => false,
        }
    }
}

/// What the quotes answered a subscription.
enum Lookup {
    /// The latest quote of each symbol, in order.
    Found(Vec<Tick>),
    /// A symbol has none, or the quotes could not say.
    Unknown,
    /// The node shut down meanwhile.
    Interrupted,
}

/// The latest quote of each market channel of `joining`, in their order, from one call: the
/// call is not made for a frame without one.
async fn quotes_of(shared: &Shared, joining: &[Channel]) -> Lookup {
    let symbols: Vec<&str> = joining
        .iter()
        .filter_map(Channel::symbol)
        .map(|symbol| symbol.as_str())
        .collect();
    if symbols.is_empty() {
        return Lookup::Found(Vec::new());
    }
    let asked = tokio::select! {
        biased;
        () = shared.shutdown.cancelled() => return Lookup::Interrupted,
        asked = shared.ports.quotes.quotes(&symbols) => asked,
    };
    match asked {
        Ok(quotes) if quotes.len() == symbols.len() => quotes
            .into_iter()
            .collect::<Option<Vec<Tick>>>()
            .map_or(Lookup::Unknown, Lookup::Found),
        Ok(_) => {
            tracing::error!("the quotes answered a list of another length than asked");
            Lookup::Unknown
        }
        Err(error) => {
            error.log(
                "the latest quotes could not be read",
                &shared.quote_failures,
            );
            Lookup::Unknown
        }
    }
}

/// The next delivery of the user's events; never, before the session is authenticated.
async fn next_delivery(inbox: &mut Option<Inbox>) -> Option<Delivery> {
    match inbox {
        Some(inbox) => inbox.queue.recv().await,
        None => std::future::pending().await,
    }
}

/// Resolves once a slot the session follows has a value that may go out now.
async fn changed(channels: &mut Channels<Follow>) {
    poll_fn(|cx| {
        let mut changed = false;
        for (_, follow) in channels.iter_mut() {
            changed |= follow.poll_changed(cx).is_ready();
        }
        if changed {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    })
    .await;
}

/// Whether `error` is tungstenite's refusal of a frame or a message over the limit, which axum
/// hands over inside its own error, as its source. tungstenite sends nothing then, so the close
/// is the gateway's to send (plan, appendix A.5).
fn is_too_big(error: &axum::Error) -> bool {
    let inner = error
        .source()
        .and_then(|inner| inner.downcast_ref::<tungstenite::Error>());
    matches!(inner, Some(tungstenite::Error::Capacity(_)))
}

/// The instant of the runtime's clock at which a token that expires at `expires_at` expires,
/// the wall clock reading `now`: at once for one already expired, and `None` past what the
/// runtime's clock can hold.
fn expiry_of(expires_at: OffsetDateTime, now: OffsetDateTime) -> Option<Instant> {
    let left = Duration::try_from(expires_at - now).unwrap_or(Duration::ZERO);
    Instant::now().checked_add(left)
}
