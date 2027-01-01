//! `PushTicket`, what is kept of a message the push service took, and `Receipt`, what became of it
//! (BAR-57 plan R11; ADR-0044). Some failures, a phone that no longer has the app above all, are told
//! by the receipt alone.

use barras_kernel::SessionId;
use thiserror::Error;
use time::{Duration, OffsetDateTime};

use super::delivery::PushRefusal;

/// How long after the send its receipt is asked for: the service has most of them by then.
pub const READY_AFTER: Duration = Duration::minutes(15);

/// How long the service keeps a receipt.
pub const KEPT_FOR: Duration = Duration::hours(24);

/// The most characters of a ticket's id. The service gives a UUID today, and promises none.
const MAX_LENGTH: usize = 100;

/// The id by which the push service answers for a message it took: 1 to 100 printable ASCII
/// characters other than a space. It reaches no phone, so it is no credential.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PushTicketId(String);

/// Why a text is not a ticket's id. It names the rule broken, never the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("a ticket's id is 1 to 100 printable ASCII characters other than a space")]
pub struct PushTicketIdError;

impl PushTicketId {
    pub fn new(text: &str) -> Result<Self, PushTicketIdError> {
        let fits = (1..=MAX_LENGTH).contains(&text.len());
        if !fits || !text.bytes().all(|byte| byte.is_ascii_graphic()) {
            return Err(PushTicketIdError);
        }
        Ok(Self(text.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A message the service took, whose receipt is still to be read: to which session's phone and when,
/// never to which token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushTicket {
    pub id: PushTicketId,
    pub session: SessionId,
    /// A time before the send, so that a token the session has kept since is never taken for the
    /// one the message went to.
    pub sent_at: OffsetDateTime,
}

/// What became of a message the service took.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Receipt {
    /// Apple's or Google's service took it, which is as far as anyone tells.
    Delivered,
    /// The phone no longer has the app, or its token was replaced.
    Unregistered,
    Refused(PushRefusal),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_is_kept_as_the_service_gave_it() {
        let longest = "x".repeat(100);
        for text in ["0193f6a0-0000-7000-8000-000000000001", "~", &longest] {
            assert_eq!(PushTicketId::new(text).unwrap().as_str(), text);
        }
    }

    #[test]
    fn an_empty_a_long_or_an_odd_text_is_no_id_and_is_not_quoted() {
        for text in ["", &"x".repeat(101), "a b", "a\n", "ñ"] {
            let error = PushTicketId::new(text).unwrap_err();
            assert_eq!(
                error.to_string(),
                "a ticket's id is 1 to 100 printable ASCII characters other than a space"
            );
        }
    }
}
