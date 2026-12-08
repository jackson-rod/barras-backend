//! Each code the gateway closes a socket with (spec §8; plan, refinements 3 and 4): the standard
//! codes of RFC 6455 §7.4.1 and the IANA registry, and the gateway's own, 4000 plus the HTTP
//! status they echo.

/// Why the gateway closed a socket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CloseReason {
    /// The node is shutting down (spec §6.9).
    GoingAway,
    /// Three frames in a row could not be read (spec §6.8).
    Unreadable,
    /// The client sent messages faster than its budget allows (the security audit of the
    /// gateway).
    TooManyMessages,
    /// The user has as many connections on the node as it takes (the security audit).
    TooManyConnections,
    /// A frame or a message was over 16 KiB (spec §6.7).
    TooBig,
    /// The node cannot count, replay or fan out, without its store (refinement 3), or holds as
    /// many websockets as it takes (the whole-branch security audit).
    TryAgainLater,
    /// The connection let its queue of user events fill (spec §6.6).
    FellBehind,
    /// No accepted token in time, or the token expired (spec §6.2, §6.3).
    Unauthenticated,
    /// No frame from the client for 60 seconds (spec §6.7, refinement 4).
    Silent,
}

impl CloseReason {
    /// Every reason, by code.
    pub(crate) const ALL: [Self; 9] = [
        Self::GoingAway,
        Self::Unreadable,
        Self::TooManyMessages,
        Self::TooManyConnections,
        Self::TooBig,
        Self::TryAgainLater,
        Self::FellBehind,
        Self::Unauthenticated,
        Self::Silent,
    ];

    pub(crate) const fn code(self) -> u16 {
        match self {
            Self::GoingAway => 1001,
            // Policy Violation: each is a rule of the gateway the client broke.
            Self::Unreadable | Self::TooManyMessages | Self::TooManyConnections => 1008,
            Self::TooBig => 1009,
            Self::TryAgainLater => 1013,
            Self::FellBehind => 4008,
            Self::Unauthenticated => 4401,
            Self::Silent => 4408,
        }
    }

    /// What the code means to the client: the reason its close frame gives, and its meaning in
    /// `x-realtime`. A close frame's reason holds at most 123 bytes (RFC 6455 §5.5).
    pub(crate) const fn meaning(self) -> &'static str {
        match self {
            Self::GoingAway => "The server is shutting down: reconnect with backoff and jitter.",
            Self::Unreadable => "Three frames in a row could not be read.",
            Self::TooManyMessages => {
                "Messages came faster than allowed: 64 at once, then one a second."
            }
            Self::TooManyConnections => "The user has 8 connections on this server already.",
            Self::TooBig => "A frame or a message was larger than 16 KiB.",
            Self::TryAgainLater => {
                "The server cannot take the connection now: reconnect later, with backoff."
            }
            Self::FellBehind => {
                "The connection fell too far behind its user's events: reconnect with lastEventId."
            }
            Self::Unauthenticated => {
                "No accepted access token in the first frame within 5 seconds, or the token \
                 expired without a fresh one."
            }
            Self::Silent => "No frame from the client for 60 seconds.",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_reason_is_listed_by_code_and_only_the_rules_broken_share_1008() {
        let codes: Vec<u16> = CloseReason::ALL
            .iter()
            .map(|reason| reason.code())
            .collect();

        assert_eq!(
            codes,
            [1001, 1008, 1008, 1008, 1009, 1013, 4008, 4401, 4408]
        );
    }

    #[test]
    fn every_meaning_fits_in_a_close_frame() {
        for reason in CloseReason::ALL {
            let meaning = reason.meaning();

            assert!(!meaning.is_empty(), "{reason:?}");
            assert!(meaning.len() <= 123, "{reason:?}: {} bytes", meaning.len());
        }
    }
}
