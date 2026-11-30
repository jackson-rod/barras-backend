//! One client's session, from the upgrade to the close: the handshake by the first frame, the
//! re-authentication that moves the token's expiry, and the close at that expiry (spec §6.2,
//! §6.3).

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use axum::extract::ws::{CloseFrame, Message, Utf8Bytes, WebSocket};
use barras_kernel::UserId;
use time::OffsetDateTime;
use tokio::time::{Instant, sleep_until, timeout};

use crate::close::CloseReason;
use crate::events::{ErrorEvent, ReadyEvent, RealtimeErrorCode, RealtimeEvent};
use crate::frames::{AccessToken, ClientFrame, MalformedFrame};
use crate::gateway::Shared;

/// How long the session's steps may take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Timings {
    /// From the upgrade to the client's auth frame (spec §6.2).
    pub(crate) handshake: Duration,
    /// From the gateway's close to the client's answer, after which the socket is dropped
    /// (plan, appendix A.4).
    pub(crate) close_grace: Duration,
}

impl Timings {
    /// The spec's.
    pub(crate) const SPEC: Self = Self {
        handshake: Duration::from_secs(5),
        close_grace: Duration::from_secs(2),
    };
}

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
    /// It ended without a close: the connection broke.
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
}

impl<S: Socket> Session<S> {
    pub(crate) fn new(socket: S, shared: Arc<Shared>) -> Self {
        let deadline = Instant::now() + shared.timings.handshake;
        Self {
            socket,
            shared,
            phase: Phase::Handshake { deadline },
        }
    }

    /// Runs the session until it ends, and says how it did.
    pub(crate) async fn run(mut self, admission: Admission) -> Ending {
        if admission == Admission::TryAgainLater {
            return self.close(CloseReason::TryAgainLater).await;
        }
        let timer = sleep_until(Instant::now());
        tokio::pin!(timer);
        loop {
            let deadline = self.deadline();
            if let Some(deadline) = deadline {
                timer.as_mut().reset(deadline);
            }
            let flow = tokio::select! {
                () = &mut timer, if deadline.is_some() => self.on_deadline().await,
                message = self.socket.recv() => self.on_message(message).await,
            };
            match flow {
                Flow::Continue => {}
                Flow::Close(reason) => return self.close(reason).await,
                Flow::End(ending) => return ending,
            }
        }
    }

    /// When the session next has something to do on its own.
    fn deadline(&self) -> Option<Instant> {
        match self.phase {
            Phase::Handshake { deadline } => Some(deadline),
            Phase::Ready { expiry, .. } => expiry,
        }
    }

    async fn on_deadline(&mut self) -> Flow {
        match self.phase {
            Phase::Handshake { .. } => self.refuse_handshake().await,
            Phase::Ready { .. } => self
                .send_error(RealtimeErrorCode::TokenExpired)
                .await
                .then(Flow::Close(CloseReason::Unauthenticated)),
        }
    }

    async fn on_message(&mut self, message: Option<Result<Message, axum::Error>>) -> Flow {
        match message {
            None | Some(Err(_)) => Flow::End(Ending::Lost),
            Some(Ok(Message::Close(_))) => Flow::End(self.answer_close().await),
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => Flow::Continue,
            Some(Ok(Message::Text(text))) => {
                let frame = ClientFrame::read(text.as_str());
                // The frame may hold a token: nothing of it outlives its reading.
                drop(text);
                self.on_frame(frame).await
            }
            Some(Ok(Message::Binary(_))) => self.on_frame(Err(MalformedFrame::NotText)).await,
        }
    }

    async fn on_frame(&mut self, frame: Result<ClientFrame, MalformedFrame>) -> Flow {
        match (self.phase, frame) {
            (Phase::Handshake { .. }, Ok(ClientFrame::Auth { token, .. })) => {
                self.authenticate(token).await
            }
            (Phase::Handshake { .. }, _) => self.refuse_handshake().await,
            (Phase::Ready { user, .. }, Ok(ClientFrame::Auth { token, .. })) => {
                self.reauthenticate(user, token).await
            }
            (Phase::Ready { .. }, _) => Flow::Continue,
        }
    }

    /// Verifies the first frame's token, then answers `ready`, or refuses the session.
    async fn authenticate(&mut self, token: AccessToken) -> Flow {
        let now = self.shared.ports.clock.now();
        let verified = self.shared.ports.verifier.verify(token.expose(), now);
        drop(token);
        let Ok(principal) = verified else {
            return self.refuse_handshake().await;
        };
        self.phase = Phase::Ready {
            user: principal.user_id,
            expiry: expiry_of(principal.expires_at, now),
        };
        self.send_event(ReadyEvent::new(now, principal.expires_at))
            .await
            .then(Flow::Continue)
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
        let text = match event.encode() {
            Ok(text) => text,
            Err(error) => {
                tracing::error!(error = %error, "a realtime event could not be written");
                return Sent::Yes;
            }
        };
        match self.socket.send(Message::text(text)).await {
            Ok(()) => Sent::Yes,
            Err(_) => Sent::Lost,
        }
    }

    /// Sends the close of `reason`, and waits for the client's answer, reading and dropping
    /// whatever comes before it, for `close_grace` at most.
    async fn close(&mut self, reason: CloseReason) -> Ending {
        let frame = CloseFrame {
            code: reason.code(),
            reason: Utf8Bytes::from_static(reason.meaning()),
        };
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
        let _ = timeout(self.shared.timings.close_grace, answered).await;
        tracing::debug!(code = reason.code(), "closed a websocket");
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
    /// The connection broke: the session ends.
    Lost,
}

impl Sent {
    /// `flow` once the frame went out; the end of the session otherwise.
    fn then(self, flow: Flow) -> Flow {
        match self {
            Self::Yes => flow,
            Self::Lost => Flow::End(Ending::Lost),
        }
    }
}

/// The instant of the runtime's clock at which a token that expires at `expires_at` expires,
/// the wall clock reading `now`: at once for one already expired, and `None` past what the
/// runtime's clock can hold.
fn expiry_of(expires_at: OffsetDateTime, now: OffsetDateTime) -> Option<Instant> {
    let left = Duration::try_from(expires_at - now).unwrap_or(Duration::ZERO);
    Instant::now().checked_add(left)
}
