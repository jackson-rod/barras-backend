//! The port of each user's history of events, which a connection replays from (spec §6.6).

use std::fmt;
use std::num::NonZeroUsize;
use std::str::FromStr;

use async_trait::async_trait;
use barras_kernel::UserId;
use serde_json::Value;
use thiserror::Error;
use time::OffsetDateTime;

use super::PortError;

/// Each user's events, kept for a while so that a client that reconnects gets what it missed,
/// or is told to refetch (spec §6.6). `barras-api` bridges it to Valkey's capped streams.
#[async_trait]
pub trait EventHistory: Send + Sync {
    /// The last id `user`'s history gave, or `None` when they have none: the baseline of a
    /// connection that joins without a `lastEventId`.
    async fn last_id(&self, user: UserId) -> Result<Option<EventId>, PortError>;

    /// The events of `user`'s history from `start`, oldest first, at most `max`, or why the
    /// client must refetch instead; either way with the history's last id, the connection's
    /// baseline from then on.
    async fn replay(
        &self,
        user: UserId,
        start: ReplayStart,
        max: NonZeroUsize,
    ) -> Result<Replay, PortError>;
}

/// The id a user's history gave an event, `<milliseconds>-<sequence>`: the envelope's `id`,
/// which a reconnecting client sends back as its `lastEventId`. Ids order as the events do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EventId {
    ms: u64,
    seq: u64,
}

impl EventId {
    /// The id of `ms` and `seq`, the two halves of `<milliseconds>-<sequence>`.
    pub const fn new(ms: u64, seq: u64) -> Self {
        Self { ms, seq }
    }

    /// The milliseconds since the Unix epoch at which the history made the id.
    pub const fn ms(self) -> u64 {
        self.ms
    }

    /// The sequence of the id among those of the same millisecond.
    pub const fn seq(self) -> u64 {
        self.seq
    }
}

impl FromStr for EventId {
    type Err = NotAnEventId;

    /// Reads `<milliseconds>-<sequence>`, each half a decimal number that fits 64 bits, as
    /// `Display` writes it; a half may have leading zeros. The rule is the Valkey adapter's, so
    /// that an id one writes the other reads.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let half = |text: &str| {
            (!text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))
                .then(|| text.parse::<u64>().ok())
                .flatten()
        };
        let (ms, seq) = text.split_once('-').ok_or(NotAnEventId)?;
        Ok(Self {
            ms: half(ms).ok_or(NotAnEventId)?,
            seq: half(seq).ok_or(NotAnEventId)?,
        })
    }
}

impl fmt::Display for EventId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}-{}", self.ms, self.seq)
    }
}

/// A text that is not an event id, such as a `lastEventId` a client made up. The sentence quotes
/// nothing of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("not an event id")]
pub struct NotAnEventId;

/// An event of a user, as its producer gave it: its type, such as `plan.changed`, when it
/// happened, and its data, which says what changed for the app to refetch (ADR-0011).
#[derive(Debug, Clone, PartialEq)]
pub struct UserEvent {
    /// The envelope's `type`.
    pub kind: String,
    /// The envelope's `ts`.
    pub at: OffsetDateTime,
    /// The envelope's `data`.
    pub data: Value,
}

/// An event of a user's history, with the id the history gave it.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredEvent {
    pub id: EventId,
    pub event: UserEvent,
}

/// Where a replay starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplayStart {
    /// At the history's first event: for a connection whose user had no history when it
    /// joined, so that every event it holds came after.
    First,
    /// After this id: the client's `lastEventId`, or the last id a connection was sent.
    After(EventId),
}

/// What a replay answers. Each answer carries `last`, the last id the history gave, or `None`
/// when the user has none, which is the connection's baseline from then on.
#[derive(Debug, Clone, PartialEq)]
pub enum Replay {
    /// Every event from the start, oldest first, at most as many as asked for: fewer means that
    /// none is left after the last.
    Events {
        events: Vec<StoredEvent>,
        last: Option<EventId>,
    },
    /// The client must refetch what it shows: the history no longer holds every event after the
    /// start (spec §6.6).
    Resync { last: Option<EventId> },
}

impl Replay {
    /// The last id the history gave when the replay ran.
    pub fn last(&self) -> Option<EventId> {
        match self {
            Self::Events { last, .. } | Self::Resync { last } => *last,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_reads_back_what_it_writes() {
        let id = EventId::new(1_795_887_455_087, 3);

        assert_eq!(id.to_string(), "1795887455087-3");
        assert_eq!("1795887455087-3".parse(), Ok(id));
        assert_eq!((id.ms(), id.seq()), (1_795_887_455_087, 3));
    }

    #[test]
    fn an_id_reads_its_halves_with_leading_zeros_and_writes_them_without() {
        let id: EventId = "007-0001".parse().unwrap();

        assert_eq!(id, EventId::new(7, 1));
        assert_eq!(id.to_string(), "7-1");
        assert_eq!(
            format!("{}-{}", u64::MAX, u64::MAX).parse(),
            Ok(EventId::new(u64::MAX, u64::MAX))
        );
    }

    #[test]
    fn a_text_that_is_not_two_decimal_halves_is_not_an_id() {
        for text in [
            "",
            "-",
            "1",
            "1-",
            "-1",
            "1-2-3",
            "a-1",
            "1-a",
            " 1-2",
            "1-2 ",
            "+1-2",
            "1--2",
            "1.5-0",
            "١-٢",
            "18446744073709551616-0",
            "0-18446744073709551616",
        ] {
            assert_eq!(text.parse::<EventId>(), Err(NotAnEventId), "{text:?}");
        }
        assert_eq!(NotAnEventId.to_string(), "not an event id");
    }

    #[test]
    fn ids_order_by_their_milliseconds_then_their_sequence() {
        let mut ids = vec![
            EventId::new(2, 0),
            EventId::new(1, 9),
            EventId::new(1, 10),
            EventId::new(0, 99),
        ];

        ids.sort();

        assert_eq!(
            ids,
            [
                EventId::new(0, 99),
                EventId::new(1, 9),
                EventId::new(1, 10),
                EventId::new(2, 0),
            ]
        );
    }

    #[test]
    fn either_answer_of_a_replay_says_the_last_id() {
        let last = Some(EventId::new(5, 0));

        let events = Replay::Events {
            events: Vec::new(),
            last,
        };
        let resync = Replay::Resync { last: None };

        assert_eq!(events.last(), last);
        assert_eq!(resync.last(), None);
    }
}
