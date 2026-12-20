//! `QueuedMailer`: identity's `IdentityMailer` over a bounded queue, and `MailWorker`, the one task
//! that drains it through the mail server (BAR-15 plan, task 21). A request only queues its
//! email, so it never waits on the mail server (R10).

use std::fmt;
use std::sync::Arc;

use async_trait::async_trait;
use barras_adapter_providers::SmtpMailer;
use barras_identity::domain::errors::IdentityError;
use barras_identity::domain::identity_email::{EmailKind, IdentityEmail};
use barras_identity::ports::{IdentityMailer, QueuePlace};
use tokio::sync::mpsc::{self, OwnedPermit, Receiver, Sender};
use tokio::sync::oneshot;
use tokio::task::{JoinError, JoinHandle, JoinSet};

/// The emails that can wait at once. Past them a request that would queue one answers
/// `SIGN_IN_UNAVAILABLE`, before it spends anything.
const QUEUE_ROOM: usize = 1_024;

/// The emails the worker sends at once, so that a slow mail server holds no more connections.
const SENDS_AT_ONCE: usize = 4;

/// The code of a recipient the mail server cannot take, which the address's own rule leaves
/// unreachable: it is ASCII, as the mailer requires.
const NOT_AN_ADDRESS: &str = "MAIL_NOT_AN_ADDRESS";

/// What the worker sends through: the mail server in the binary, a fake in the tests.
#[async_trait]
pub trait DeliverEmail: Send + Sync + 'static {
    /// Delivers `email`; a failure answers its stable code alone, which is all the log keeps.
    async fn deliver(&self, email: IdentityEmail) -> Result<(), &'static str>;
}

#[async_trait]
impl DeliverEmail for SmtpMailer {
    async fn deliver(&self, email: IdentityEmail) -> Result<(), &'static str> {
        let outgoing = self
            .compose(email.to().as_str(), email.subject(), email.text())
            .map_err(|_| NOT_AN_ADDRESS)?;
        self.send(&outgoing).await.map_err(|error| error.code())
    }
}

/// Identity's `IdentityMailer`: a place in the queue, held before anything is spent.
#[derive(Clone)]
pub struct QueuedMailer {
    queue: Sender<IdentityEmail>,
}

/// The queue's two ends: the mailer the use cases hold, and what the worker drains.
pub fn queue() -> (QueuedMailer, Receiver<IdentityEmail>) {
    let (queue, waiting) = mpsc::channel(QUEUE_ROOM);
    (QueuedMailer { queue }, waiting)
}

impl IdentityMailer for QueuedMailer {
    fn reserve(&self) -> Result<Box<dyn QueuePlace>, IdentityError> {
        let permit = self
            .queue
            .clone()
            .try_reserve_owned()
            .map_err(|_| IdentityError::SignInUnavailable(Box::new(QueueRefused)))?;
        Ok(Box::new(Place(permit)))
    }
}

/// A place held in the queue, freed when it is dropped unfilled.
struct Place(OwnedPermit<IdentityEmail>);

impl QueuePlace for Place {
    fn fill(self: Box<Self>, email: IdentityEmail) {
        self.0.send(email);
    }
}

/// Why the queue held no place: full, or closed once the worker stopped.
#[derive(Debug)]
struct QueueRefused;

impl fmt::Display for QueueRefused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the email queue had no place")
    }
}

impl std::error::Error for QueueRefused {}

/// The task that sends the queued emails, at most [`SENDS_AT_ONCE`] at a time.
pub struct MailWorker {
    stop: oneshot::Sender<()>,
    task: JoinHandle<()>,
}

impl MailWorker {
    /// Spawns the worker on the current runtime.
    pub fn spawn(waiting: Receiver<IdentityEmail>, mailer: Arc<dyn DeliverEmail>) -> Self {
        let (stop, stopped) = oneshot::channel();
        Self {
            stop,
            task: tokio::spawn(drain(waiting, mailer, stopped)),
        }
    }

    /// Stops the worker and ends every send in flight; what is queued is lost (BAR-14 spec
    /// §3.3), and the queue refuses every place after. Returns once the sends have ended.
    pub async fn stop(self) {
        // An error means the worker has ended already, which is what is asked.
        let _ = self.stop.send(());
        if let Err(error) = self.task.await {
            tracing::error!(error = %error, "the email worker ended in a panic");
        }
    }
}

/// Takes each email from the queue while fewer than [`SENDS_AT_ONCE`] are in flight, until it is
/// stopped or the queue closes, then ends the sends in flight.
async fn drain(
    mut waiting: Receiver<IdentityEmail>,
    mailer: Arc<dyn DeliverEmail>,
    mut stopped: oneshot::Receiver<()>,
) {
    let mut sends = JoinSet::new();
    loop {
        tokio::select! {
            _ = &mut stopped => break,
            Some(outcome) = sends.join_next(), if !sends.is_empty() => log(outcome),
            email = waiting.recv(), if sends.len() < SENDS_AT_ONCE => match email {
                Some(email) => {
                    let mailer = Arc::clone(&mailer);
                    sends.spawn(send(mailer, email));
                }
                None => break,
            },
        }
    }
    sends.shutdown().await;
}

/// An email that was not sent: its kind, and the stable code of the failure.
struct NotSent {
    kind: EmailKind,
    code: &'static str,
}

/// Sends `email` through `mailer`, and keeps its kind for the log of a failure.
async fn send(mailer: Arc<dyn DeliverEmail>, email: IdentityEmail) -> Result<(), NotSent> {
    let kind = email.kind();
    mailer
        .deliver(email)
        .await
        .map_err(|code| NotSent { kind, code })
}

/// Logs a send that failed or panicked; the panic hook has logged the panic's payload already.
/// Neither line names the address or quotes the email.
fn log(outcome: Result<Result<(), NotSent>, JoinError>) {
    match outcome {
        Ok(Ok(())) => {}
        Ok(Err(NotSent { kind, code })) => {
            tracing::error!(email = kind.code(), code, "an email was not sent");
        }
        Err(_) => tracing::error!("an email's send ended in a panic"),
    }
}

#[cfg(test)]
mod tests;
