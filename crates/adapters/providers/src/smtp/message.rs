//! The email the mailer sends, built once, so that every attempt sends the same bytes.

use std::fmt;

use lettre::address::Envelope;
use lettre::message::Mailbox;
use lettre::message::header::ContentType;
use lettre::{Address, Message};
use thiserror::Error;
use uuid::Uuid;

/// An email ready to send: its envelope and its bytes, with a `Message-ID` of its own. Every
/// attempt sends it whole, so that a send made again after one that may have been delivered gives
/// the same email twice, never two different ones. It shows none of its content.
pub struct OutgoingEmail {
    pub(crate) envelope: Envelope,
    pub(crate) bytes: Vec<u8>,
}

impl fmt::Debug for OutgoingEmail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OutgoingEmail").finish_non_exhaustive()
    }
}

/// The recipient is not an address the mailer can send to: not an address, or not in ASCII, which
/// a server without SMTPUTF8 cannot take. The sentence never quotes it.
#[derive(Debug, Error, Clone, Copy, PartialEq, Eq)]
#[error("the recipient is not an email address the mailer can send to")]
pub struct NotAnAddress;

/// The plain-text email from `sender` to `to`, its `Message-ID` a UUID v7 at `domain`.
pub(crate) fn compose(
    sender: &Mailbox,
    domain: &str,
    to: &str,
    subject: &str,
    text: &str,
) -> Result<OutgoingEmail, NotAnAddress> {
    let to = ascii_address(to).ok_or(NotAnAddress)?;
    let message = Message::builder()
        .from(sender.clone())
        .to(Mailbox::new(None, to))
        .subject(subject)
        .message_id(Some(format!("<{}@{domain}>", Uuid::now_v7())))
        .header(ContentType::TEXT_PLAIN)
        // Only an envelope without one sender or one recipient fails, and it has both.
        .body(text.to_owned())
        .map_err(|_| NotAnAddress)?;
    Ok(OutgoingEmail {
        envelope: message.envelope().clone(),
        bytes: message.formatted(),
    })
}

/// `text` as an address in ASCII, the one form every server takes: lettre would send another only
/// to a server that offers SMTPUTF8, and refuse it, as a session that failed, to any other.
pub(crate) fn ascii_address(text: &str) -> Option<Address> {
    text.is_ascii().then(|| text.parse().ok()).flatten()
}
