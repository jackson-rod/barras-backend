//! A websocket made of two channels, so that a session runs on tokio's paused clock: what the
//! test sends as the client, and what the session sends back.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use axum::extract::ws::{CloseFrame, Message};
use serde_json::Value;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::session::{Admission, Ending, Session, Socket};
use crate::tests::fakes::Fixture;

/// The session's end of the socket.
pub(crate) struct FakeSocket {
    from_client: mpsc::UnboundedReceiver<Result<Message, axum::Error>>,
    to_client: mpsc::UnboundedSender<Message>,
    /// Once true, no send completes, as on a socket whose client reads nothing.
    stalled: Arc<AtomicBool>,
    /// How long each send takes, in milliseconds, as on a slow link.
    pace: Arc<AtomicU64>,
}

#[async_trait]
impl Socket for FakeSocket {
    async fn recv(&mut self) -> Option<Result<Message, axum::Error>> {
        self.from_client.recv().await
    }

    async fn send(&mut self, message: Message) -> Result<(), axum::Error> {
        if self.stalled.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
        let pace = self.pace.load(Ordering::SeqCst);
        if pace > 0 {
            tokio::time::sleep(Duration::from_millis(pace)).await;
        }
        self.to_client
            .send(message)
            .map_err(|_| axum::Error::new("the client is gone"))
    }
}

/// The test's end of the socket.
pub(crate) struct FakeClient {
    to_session: Option<mpsc::UnboundedSender<Result<Message, axum::Error>>>,
    from_session: mpsc::UnboundedReceiver<Message>,
    stalled: Arc<AtomicBool>,
    pace: Arc<AtomicU64>,
}

/// A socket's two ends.
pub(crate) fn socket_pair() -> (FakeSocket, FakeClient) {
    let (to_session, from_client) = mpsc::unbounded_channel();
    let (to_client, from_session) = mpsc::unbounded_channel();
    let stalled = Arc::new(AtomicBool::new(false));
    let pace = Arc::new(AtomicU64::new(0));
    let socket = FakeSocket {
        from_client,
        to_client,
        stalled: stalled.clone(),
        pace: pace.clone(),
    };
    let client = FakeClient {
        to_session: Some(to_session),
        from_session,
        stalled,
        pace,
    };
    (socket, client)
}

/// A session of `fixture`'s gateway on a fake socket, started now with `admission`, tracked as
/// the handler tracks one and holding a place of the node when one is free: the client's end, and
/// the session's task, which says how it ended.
pub(crate) fn start_session(
    fixture: &Fixture,
    admission: Admission,
) -> (FakeClient, JoinHandle<Ending>) {
    let (socket, client) = socket_pair();
    let shared = fixture.gateway.shared();
    let tracked = shared.sessions.token();
    let place = shared.places.clone().try_acquire_owned().ok();
    let session = Session::new(socket, shared, place);
    let running = tokio::spawn(async move {
        let _tracked = tracked;
        session.run(admission).await
    });
    (client, running)
}

impl FakeClient {
    /// Sends `message` as the client; a session that has ended takes nothing.
    pub(crate) fn send(&self, message: Message) {
        if let Some(to_session) = &self.to_session {
            let _ = to_session.send(Ok(message));
        }
    }

    pub(crate) fn send_json(&self, frame: Value) {
        self.send(Message::text(frame.to_string()));
    }

    /// Makes the session's next read fail with `error`.
    pub(crate) fn fail(&self, error: axum::Error) {
        if let Some(to_session) = &self.to_session {
            let _ = to_session.send(Err(error));
        }
    }

    /// Makes every send of the session from now on wait for ever, as a client that reads nothing
    /// makes it once the buffers between them are full.
    pub(crate) fn stall(&self) {
        self.stalled.store(true, Ordering::SeqCst);
    }

    /// Makes every send of the session from now on take `pace`, as on a slow link.
    pub(crate) fn slow(&self, pace: Duration) {
        let millis = u64::try_from(pace.as_millis()).unwrap();
        self.pace.store(millis, Ordering::SeqCst);
    }

    /// Ends the connection, as a client that vanishes does.
    pub(crate) fn hang_up(&mut self) {
        self.to_session = None;
    }

    /// The next message the session sent; `None` once it has ended.
    pub(crate) async fn next(&mut self) -> Option<Message> {
        self.from_session.recv().await
    }

    /// The next message the session sent, which must be a JSON text frame.
    pub(crate) async fn next_json(&mut self) -> Value {
        match self.next().await {
            Some(Message::Text(text)) => serde_json::from_str(text.as_str()).unwrap(),
            other => panic!("expected a JSON frame, got {other:?}"),
        }
    }

    /// The next message the session sent, which must be a close frame: its code and reason.
    pub(crate) async fn next_close(&mut self) -> (u16, String) {
        match self.next().await {
            Some(Message::Close(Some(CloseFrame { code, reason }))) => {
                (code, reason.as_str().to_owned())
            }
            other => panic!("expected a close frame, got {other:?}"),
        }
    }

    /// Answers the session's close, as a client does.
    pub(crate) fn answer_close(&self) {
        self.send(Message::Close(None));
    }
}
