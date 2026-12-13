use std::future::Future;
use std::io::{self, Write};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use barras_identity::domain::code::Code;
use barras_identity::domain::code_email::CodeEmail;
use barras_identity::domain::email_address::EmailAddress;
use barras_identity::ports::CodeMailer;
use barras_kernel::AppError;
use serde_json::Value;
use tokio::sync::Semaphore;
use tokio::sync::mpsc::error::TryRecvError;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::time::timeout;
use tracing_subscriber::fmt::MakeWriter;

use super::{DeliverCodeEmail, MailWorker, QueuedCodeMailer, queue};

const PATIENCE: Duration = Duration::from_secs(5);
const CODE: &str = "246810";

/// A mail server that tells each delivery as it starts, waits at its gate, then answers by the
/// address: `fail@` fails with `PROVIDER_REJECTED`, `panic@` panics, any other is delivered.
struct FakeServer {
    started: UnboundedSender<CodeEmail>,
    gate: Arc<Semaphore>,
    in_flight: Arc<()>,
}

#[async_trait]
impl DeliverCodeEmail for FakeServer {
    async fn deliver(&self, email: CodeEmail) -> Result<(), &'static str> {
        let _in_flight = Arc::clone(&self.in_flight);
        let address = email.to().as_str().to_owned();
        self.started.send(email).unwrap();
        self.gate.acquire().await.unwrap().forget();
        if address.starts_with("panic@") {
            panic!("the fake server failed");
        }
        if address.starts_with("fail@") {
            return Err("PROVIDER_REJECTED");
        }
        Ok(())
    }
}

/// A worker over a fake server whose gate lets `passes` deliveries finish.
struct Harness {
    mailer: QueuedCodeMailer,
    worker: MailWorker,
    started: UnboundedReceiver<CodeEmail>,
    gate: Arc<Semaphore>,
    in_flight: Arc<()>,
}

impl Harness {
    fn start(passes: usize) -> Self {
        let (mailer, waiting) = queue();
        let (started_tx, started) = unbounded_channel();
        let gate = Arc::new(Semaphore::new(passes));
        let in_flight = Arc::new(());
        let server = FakeServer {
            started: started_tx,
            gate: Arc::clone(&gate),
            in_flight: Arc::clone(&in_flight),
        };
        Self {
            mailer,
            worker: MailWorker::spawn(waiting, Arc::new(server)),
            started,
            gate,
            in_flight,
        }
    }

    fn queue(&self, address: &str) -> CodeEmail {
        let email = email(address);
        self.mailer.reserve().unwrap().fill(email.clone());
        email
    }

    async fn next_start(&mut self) -> CodeEmail {
        timeout(PATIENCE, self.started.recv())
            .await
            .unwrap()
            .unwrap()
    }
}

fn email(address: &str) -> CodeEmail {
    CodeEmail::new(
        EmailAddress::parse(address).unwrap(),
        &Code::parse(CODE).unwrap(),
    )
}

/// Lets every task of the current-thread runtime run until it waits.
async fn settle() {
    for _ in 0..100 {
        tokio::task::yield_now().await;
    }
}

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'writer> MakeWriter<'writer> for Capture {
    type Writer = Self;

    fn make_writer(&'writer self) -> Self::Writer {
        self.clone()
    }
}

/// What `future` gives, and the raw text and the parsed lines logged meanwhile in JSON. The
/// subscriber is the default of this thread alone, which on the current-thread runtime is where
/// the worker and its sends run too.
async fn logged<T>(future: impl Future<Output = T>) -> (T, String, Vec<Value>) {
    let capture = Capture::default();
    let output = {
        let _default = tracing::subscriber::set_default(
            tracing_subscriber::fmt()
                .json()
                .with_writer(capture.clone())
                .finish(),
        );
        future.await
    };
    let text = String::from_utf8(capture.0.lock().unwrap().clone()).unwrap();
    let lines = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    (output, text, lines)
}

#[tokio::test]
async fn the_queue_holds_1024_emails_then_answers_sign_in_unavailable() {
    let (mailer, _waiting) = queue();
    let mut places: Vec<_> = (0..1_024).map(|_| mailer.reserve().unwrap()).collect();

    let refused = mailer.reserve().err().unwrap();
    assert_eq!(refused.code(), "SIGN_IN_UNAVAILABLE");

    drop(places.pop());
    assert!(mailer.reserve().is_ok());
}

#[tokio::test]
async fn a_filled_place_holds_its_room_until_the_worker_takes_it() {
    let (mailer, _waiting) = queue();
    for _ in 0..1_024 {
        mailer
            .reserve()
            .unwrap()
            .fill(email("persona@barras.example"));
    }

    let refused = mailer.reserve().err().unwrap();
    assert_eq!(refused.code(), "SIGN_IN_UNAVAILABLE");
}

#[tokio::test]
async fn the_worker_sends_each_email_once_as_it_was_queued() {
    let mut harness = Harness::start(Semaphore::MAX_PERMITS);
    let queued = [
        harness.queue("una@barras.example"),
        harness.queue("dos@barras.example"),
        harness.queue("tres@barras.example"),
    ];

    let mut sent = Vec::new();
    for _ in 0..3 {
        sent.push(harness.next_start().await);
    }
    settle().await;

    assert_eq!(sent, queued);
    assert_eq!(harness.started.try_recv().err(), Some(TryRecvError::Empty));
    harness.worker.stop().await;
}

#[tokio::test]
async fn the_worker_sends_at_most_four_at_once() {
    let mut harness = Harness::start(0);
    for index in 0..6 {
        harness.queue(&format!("persona{index}@barras.example"));
    }

    for _ in 0..4 {
        harness.next_start().await;
    }
    settle().await;
    assert_eq!(harness.started.try_recv().err(), Some(TryRecvError::Empty));

    harness.gate.add_permits(6);
    harness.next_start().await;
    harness.next_start().await;
    harness.worker.stop().await;
}

#[tokio::test(flavor = "current_thread")]
async fn a_failure_is_logged_by_its_code_alone_and_the_next_email_still_goes() {
    let mut harness = Harness::start(Semaphore::MAX_PERMITS);
    let (next, text, lines) = logged(async {
        harness.queue("fail@barras.example");
        let next = harness.queue("persona@barras.example");
        harness.next_start().await;
        let started = harness.next_start().await;
        settle().await;
        assert_eq!(started, next);
        started
    })
    .await;

    assert_eq!(next.to().as_str(), "persona@barras.example");
    assert_eq!(lines.len(), 1, "{text}");
    assert_eq!(lines[0]["level"], "ERROR", "{text}");
    assert_eq!(lines[0]["fields"]["message"], "a code email was not sent");
    assert_eq!(lines[0]["fields"]["code"], "PROVIDER_REJECTED");
    assert!(!text.contains("fail@"), "{text}");
    assert!(!text.contains(CODE), "{text}");
    harness.worker.stop().await;
}

#[tokio::test(flavor = "current_thread")]
async fn a_send_that_panics_is_logged_and_the_worker_goes_on() {
    let mut harness = Harness::start(Semaphore::MAX_PERMITS);
    let ((), text, lines) = logged(async {
        harness.queue("panic@barras.example");
        let next = harness.queue("persona@barras.example");
        harness.next_start().await;
        assert_eq!(harness.next_start().await, next);
        settle().await;
    })
    .await;

    assert_eq!(lines.len(), 1, "{text}");
    assert_eq!(lines[0]["level"], "ERROR", "{text}");
    assert_eq!(
        lines[0]["fields"]["message"],
        "a code email's send ended in a panic"
    );
    assert!(!text.contains("panic@"), "{text}");
    harness.worker.stop().await;
}

#[tokio::test]
async fn stopping_the_worker_ends_the_sends_in_flight_and_closes_the_queue() {
    let mut harness = Harness::start(0);
    harness.queue("persona@barras.example");
    harness.next_start().await;
    assert_eq!(Arc::strong_count(&harness.in_flight), 3);

    timeout(PATIENCE, harness.worker.stop()).await.unwrap();

    // The server's own handle and this one: the send in flight is gone.
    assert_eq!(Arc::strong_count(&harness.in_flight), 1);
    let refused = harness.mailer.reserve().err().unwrap();
    assert_eq!(refused.code(), "SIGN_IN_UNAVAILABLE");
    drop(harness.gate);
}
