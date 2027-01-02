//! `Delivery`, `PushRefusal` and `SendOutcome`: the push service's word on each message, and what
//! a send came to (BAR-97 spec §3.16; BAR-31 plan S1, S3).

use super::push_ticket::PushTicketId;

/// The push service's word on one message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Delivery {
    /// The service took the message. Its receipt is asked for by the ticket: none when the service
    /// gave no id that can be read, which makes the message no less taken.
    Taken(Option<PushTicketId>),
    /// The service no longer knows the token: the app was removed, or its token replaced.
    Unregistered,
    /// The service refused the message for another reason.
    Refused(PushRefusal),
}

/// Why the push service refused a message whose token it still knows, or gave no answer for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PushRefusal {
    MessageTooBig,
    MessageRateExceeded,
    MismatchSenderId,
    InvalidCredentials,
    /// A reason the service gave that Barras does not know.
    Other,
    /// What the service did with the message is not known: its request failed after an earlier
    /// request of the same send was taken, so it may have been taken or not, or it was never sent
    /// after that failure.
    Unanswered,
}

impl PushRefusal {
    /// The refusal's stable code, which the logs and the command `notify` print.
    pub fn code(self) -> &'static str {
        match self {
            Self::MessageTooBig => "message_too_big",
            Self::MessageRateExceeded => "message_rate_exceeded",
            Self::MismatchSenderId => "mismatch_sender_id",
            Self::InvalidCredentials => "invalid_credentials",
            Self::Other => "other",
            Self::Unanswered => "unanswered",
        }
    }
}

/// What sending a notification to a person came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SendOutcome {
    /// The person turned the notification's kind off: nothing was sent.
    KindOff,
    /// No live session of the person has a token: nothing was sent.
    NoToken,
    /// The service took the request; each message's word is counted.
    Sent {
        taken: usize,
        refused: Vec<PushRefusal>,
        unregistered: usize,
        /// The tokens the service no longer knows that could not be deleted: the next send
        /// meets them again and deletes them then.
        unregistered_left: usize,
        /// The messages taken whose receipt will not be read, since their tickets could not be kept.
        tickets_left: usize,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_refusal_has_its_code() {
        let codes: Vec<&str> = [
            PushRefusal::MessageTooBig,
            PushRefusal::MessageRateExceeded,
            PushRefusal::MismatchSenderId,
            PushRefusal::InvalidCredentials,
            PushRefusal::Other,
            PushRefusal::Unanswered,
        ]
        .into_iter()
        .map(PushRefusal::code)
        .collect();

        assert_eq!(
            codes,
            [
                "message_too_big",
                "message_rate_exceeded",
                "mismatch_sender_id",
                "invalid_credentials",
                "other",
                "unanswered"
            ]
        );
    }
}
