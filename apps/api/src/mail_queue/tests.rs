use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use barras_identity::domain::code::Code;
use barras_identity::domain::email_address::EmailAddress;
use barras_identity::domain::identity_email::IdentityEmail;
use barras_identity::ports::IdentityMailer;
use barras_kernel::AppError;
use time::OffsetDateTime;
use tokio::sync::Semaphore;
use tokio::sync::mpsc::error::TryRecvError;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::time::timeout;

use super::{DeliverEmail, MailWorker, QueuedMailer, queue};
use crate::tests::support::{logged, settle};

const PATIENCE: Duration = Duration::from_secs(5);
const CODE: &str = "246810";

/// A mail server that tells each delivery as it starts, waits at its gate, then answers by the
/// address: `fail@` fails with `PROVIDER_REJECTED`, `panic@` panics, any other is delivered.
struct FakeServer {
    started: UnboundedSender<IdentityEmail>,
    gate: Arc<Semaphore>,
    in_flight: Arc<()>,
}

#[async_trait]
impl DeliverEmail for FakeServer {
    async fn deliver(&self, email: IdentityEmail) -> Result<(), &'static str> {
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
    mailer: QueuedMailer,
    worker: MailWorker,
    started: UnboundedReceiver<IdentityEmail>,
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

    fn queue(&self, address: &str) -> IdentityEmail {
        let email = email(address);
        self.fill(email.clone());
        email
    }

    fn fill(&self, email: IdentityEmail) {
        self.mailer.reserve().unwrap().fill(email);
    }

    async fn next_start(&mut self) -> IdentityEmail {
        timeout(PATIENCE, self.started.recv())
            .await
            .unwrap()
            .unwrap()
    }
}

fn email(address: &str) -> IdentityEmail {
    IdentityEmail::code(
        EmailAddress::parse(address).unwrap(),
        &Code::parse(CODE).unwrap(),
    )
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
    assert_eq!(lines[0]["fields"]["message"], "an email was not sent");
    assert_eq!(lines[0]["fields"]["email"], "sign_in_code");
    assert_eq!(lines[0]["fields"]["code"], "PROVIDER_REJECTED");
    assert!(!text.contains("fail@"), "{text}");
    assert!(!text.contains(CODE), "{text}");
    harness.worker.stop().await;
}

#[tokio::test(flavor = "current_thread")]
async fn a_failure_is_logged_with_the_kind_of_its_own_email() {
    let mut harness = Harness::start(Semaphore::MAX_PERMITS);
    let ((), text, lines) = logged(async {
        let address = EmailAddress::parse("fail@barras.example").unwrap();
        harness.fill(IdentityEmail::passkey_added(
            address,
            OffsetDateTime::UNIX_EPOCH,
        ));
        harness.next_start().await;
        settle().await;
    })
    .await;

    assert_eq!(lines.len(), 1, "{text}");
    assert_eq!(lines[0]["fields"]["message"], "an email was not sent");
    assert_eq!(lines[0]["fields"]["email"], "passkey_added");
    assert_eq!(lines[0]["fields"]["code"], "PROVIDER_REJECTED");
    assert!(!text.contains("fail@"), "{text}");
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
        "an email's send ended in a panic"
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
