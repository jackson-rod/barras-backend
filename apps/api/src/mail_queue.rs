//! `QueuedCodeMailer`: identity's `CodeMailer` over a bounded queue, and `MailWorker`, the one task
//! that drains it through the mail server (BAR-15 plan, task 21). A request for a code only
//! queues its email, so it never waits on the mail server (R10).

use std::fmt;
use std::sync::Arc;

use async_trait::async_trait;
use barras_adapter_providers::SmtpMailer;
use barras_identity::domain::code_email::CodeEmail;
use barras_identity::domain::errors::IdentityError;
use barras_identity::ports::{CodeMailer, QueuePlace};
use tokio::sync::mpsc::{self, OwnedPermit, Receiver, Sender};
use tokio::sync::oneshot;
use tokio::task::{JoinError, JoinHandle, JoinSet};

/// The emails that can wait at once. Past them a request for a code answers
/// `SIGN_IN_UNAVAILABLE`, before its address's limit counts it.
const QUEUE_ROOM: usize = 1_024;

/// The emails the worker sends at once, so that a slow mail server holds no more connections.
const SENDS_AT_ONCE: usize = 4;

/// The code of a recipient the mail server cannot take, which the address's own rule leaves
/// unreachable: it is ASCII, as the mailer requires.
const NOT_AN_ADDRESS: &str = "MAIL_NOT_AN_ADDRESS";

/// What the worker sends through: the mail server in the binary, a fake in the tests.
#[async_trait]
pub trait DeliverCodeEmail: Send + Sync + 'static {
    /// Delivers `email`; a failure answers its stable code alone, which is all the log keeps.
    async fn deliver(&self, email: CodeEmail) -> Result<(), &'static str>;
}

#[async_trait]
impl DeliverCodeEmail for SmtpMailer {
    async fn deliver(&self, email: CodeEmail) -> Result<(), &'static str> {
        let outgoing = self
            .compose(email.to().as_str(), email.subject(), email.text())
            .map_err(|_| NOT_AN_ADDRESS)?;
        self.send(&outgoing).await.map_err(|error| error.code())
    }
}

/// Identity's `CodeMailer`: a place in the queue, held before the code is stored.
#[derive(Clone)]
pub struct QueuedCodeMailer {
    queue: Sender<CodeEmail>,
}

/// The queue's two ends: the mailer the use cases hold, and what the worker drains.
pub fn queue() -> (QueuedCodeMailer, Receiver<CodeEmail>) {
    let (queue, waiting) = mpsc::channel(QUEUE_ROOM);
    (QueuedCodeMailer { queue }, waiting)
}

impl CodeMailer for QueuedCodeMailer {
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
struct Place(OwnedPermit<CodeEmail>);

impl QueuePlace for Place {
    fn fill(self: Box<Self>, email: CodeEmail) {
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
    pub fn spawn(waiting: Receiver<CodeEmail>, mailer: Arc<dyn DeliverCodeEmail>) -> Self {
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
    mut waiting: Receiver<CodeEmail>,
    mailer: Arc<dyn DeliverCodeEmail>,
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
                    sends.spawn(async move { mailer.deliver(email).await });
                }
                None => break,
            },
        }
    }
    sends.shutdown().await;
}

/// Logs a send that failed or panicked; the panic hook has logged the panic's payload already.
/// Neither names the address nor the code.
fn log(outcome: Result<Result<(), &'static str>, JoinError>) {
    match outcome {
        Ok(Ok(())) => {}
        Ok(Err(code)) => tracing::error!(code, "a code email was not sent"),
        Err(_) => tracing::error!("a code email's send ended in a panic"),
    }
}

#[cfg(test)]
mod tests;
