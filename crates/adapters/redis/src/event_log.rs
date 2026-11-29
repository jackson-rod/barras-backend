//! Each user's events, in a capped stream that replays what a reconnecting client missed, and
//! the notification that tells every node that a user has a new one (spec §6.6, §7).

use std::fmt;
use std::num::NonZeroUsize;
use std::str::FromStr;

use barras_kernel::UserId;
use redis::streams::{StreamId, StreamRangeReply};
use redis::{FromRedisValue, Script, Value};
use serde_json::Value as Json;
use time::OffsetDateTime;

use crate::ValkeyError;
use crate::client::Commands;
use crate::wire::{USER_CHANNEL, ms_of, time_of};

/// The prefix of each user's stream, followed by the user's id.
const STREAM_PREFIX: &str = "barras:rt:user:";

/// About how many events each stream keeps: `XADD … MAXLEN ~` trims whole nodes of the stream,
/// so it may keep a few more (spec §6.6).
const KEPT: usize = 1000;

/// How long a stream lives after its last event, in milliseconds: a day (spec §6.6).
const KEPT_FOR_MS: u64 = 24 * 60 * 60 * 1000;

/// Appends an event to a user's stream, refreshes the stream's expiry and publishes `<user id>
/// <event id>`, in one step, since `MULTI` cannot hand the id `XADD` makes to `PUBLISH`.
///
/// KEYS[1] the stream. ARGV: [1] how many entries to keep, about; [2] how long the stream lives
/// after its last event, in milliseconds; [3] the channel; [4] the user's id; [5] the event's
/// type; [6] its time, in milliseconds since the Unix epoch; [7] its data, as JSON.
const APPEND: &str = r"
local id = redis.call('XADD', KEYS[1], 'MAXLEN', '~', ARGV[1], '*',
    'type', ARGV[5], 'ts', ARGV[6], 'data', ARGV[7])
redis.call('PEXPIRE', KEYS[1], ARGV[2])
redis.call('PUBLISH', ARGV[3], ARGV[4] .. ' ' .. id)
return id
";

/// Answers the events of a user's stream from an id, or why the client must refetch instead,
/// in one step, so that nothing changes between the two (plan, appendix A.2).
///
/// KEYS[1] the stream. ARGV: [1] the id the replay starts from; [2] `(` to start after it, or
/// nothing to start at it; [3] how many events at most.
///
/// A stream exists after an id when the id lies between its first entry and the last id it gave:
/// trimming removes the oldest entries only, so every entry after the id is still there. An id
/// before the first entry of a stream that lost entries to trimming (`entries-added` above
/// `length`) is older than what the stream keeps. Before the first entry of a stream that never
/// lost one, it belongs to a stream that came before this one, which expired or which Valkey
/// lost. No field names the last entry trimmed, so a client whose last id is exactly that one is
/// told to refetch, needlessly. `XINFO STREAM` fails on a missing key, so the script asks first.
const REPLAY: &str = r"
if redis.call('EXISTS', KEYS[1]) == 0 then return {'resync', 'no stream'} end
local info = redis.call('XINFO', 'STREAM', KEYS[1])
local field = {}
for i = 1, #info, 2 do field[info[i]] = info[i + 1] end
-- Each half of an id is a decimal number that may not fit a Lua number exactly, so two halves
-- compare as text: the longer is the larger, and two of one length compare as strings.
local function less_half(a, b)
  if #a ~= #b then return #a < #b end
  return a < b
end
local function less(a, b)
  local a_ms, a_seq = string.match(a, '^(%d+)-(%d+)$')
  local b_ms, b_seq = string.match(b, '^(%d+)-(%d+)$')
  if a_ms ~= b_ms then return less_half(a_ms, b_ms) end
  return less_half(a_seq, b_seq)
end
local start = ARGV[1]
if less(field['last-generated-id'], start) then return {'resync', 'newer than its last'} end
local first = field['first-entry']
if type(first) ~= 'table' or less(start, first[1]) then
  if field['entries-added'] > field['length'] then return {'resync', 'older than the stream'} end
  return {'resync', 'recreated'}
end
return {'events', redis.call('XRANGE', KEYS[1], ARGV[2] .. start, '+', 'COUNT', ARGV[3])}
";

/// The id Valkey gave an event in its user's stream, `<milliseconds>-<sequence>`: the envelope's
/// `id`, which a reconnecting client sends back as its `lastEventId`. Ids order as the events do.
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

    /// The milliseconds since the Unix epoch at which Valkey made the id.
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
    /// `Display` writes it; a half may have leading zeros, which Valkey reads the same way.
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("not an event id")]
pub struct NotAnEventId;

/// An event of a user, as its producer gives it and a replay answers it: its type, such as
/// `plan.changed`, the time it happened, and its data. The time is kept to the millisecond.
#[derive(Debug, Clone, PartialEq)]
pub struct UserEvent {
    /// The envelope's `type`.
    pub kind: String,
    /// The envelope's `ts`.
    pub at: OffsetDateTime,
    /// The envelope's `data`.
    pub data: Json,
}

/// An event a replay answers, with the id its stream gave it.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredEvent {
    pub id: EventId,
    pub event: UserEvent,
}

/// Where a replay starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplayStart {
    /// After this id: what a connection whose last event was this one missed, whether it comes
    /// back with it as its `lastEventId` or is still connected when a notification says its user
    /// has a new event.
    After(EventId),
    /// At this id, included: the event a notification announced, and any after it, for a
    /// connection that has been sent no event yet.
    At(EventId),
}

/// What a replay answers.
#[derive(Debug, Clone, PartialEq)]
pub enum Replay {
    /// Every event from the start, oldest first, at most as many as asked for: fewer means that
    /// none is left after the last.
    Events(Vec<StoredEvent>),
    /// The client must refetch what it shows: the events after the start are not all in the
    /// stream (spec §6.6).
    Resync(ResyncReason),
}

/// Why a replay cannot answer every event after its start (plan, appendix A.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResyncReason {
    /// The start is older than the oldest event the stream keeps: some after it were trimmed.
    OlderThanTheStream,
    /// The start is newer than the last event the stream gave an id to: no event of this stream
    /// had it.
    NewerThanItsLast,
    /// The stream began after the start: the one the start came from expired, or Valkey lost it.
    Recreated,
    /// The user has no stream: it expired a day after its last event, or Valkey lost it.
    NoStream,
}

/// The users' event streams. Cloning shares the connection.
#[derive(Clone)]
pub struct EventLog {
    commands: Commands,
    append: Script,
    replay: Script,
}

impl EventLog {
    pub(crate) fn new(commands: Commands) -> Self {
        Self {
            commands,
            append: Script::new(APPEND),
            replay: Script::new(REPLAY),
        }
    }

    /// Appends `event` to `user`'s stream, which keeps about the last 1,000 and expires a day
    /// after its last event, and tells every node through the channel `barras:rt:user`, in one
    /// step; answers the id the event was given. The time is kept to the millisecond.
    pub async fn append(&self, user: UserId, event: &UserEvent) -> Result<EventId, ValkeyError> {
        let id: String = self
            .commands
            .invoke(
                self.append
                    .key(stream_of(user))
                    .arg(KEPT)
                    .arg(KEPT_FOR_MS)
                    .arg(USER_CHANNEL)
                    .arg(user.to_string())
                    .arg(&event.kind)
                    .arg(ms_of(event.at))
                    .arg(event.data.to_string()),
            )
            .await?;
        id.parse()
            .map_err(|_| ValkeyError::unreadable("XADD answered something other than an id"))
    }

    /// The events of `user`'s stream from `start`, oldest first, at most `limit`; or why the
    /// client must refetch instead. One call serves a client that comes back with its
    /// `lastEventId` and a connection told by a notification that its user has a new event.
    pub async fn replay(
        &self,
        user: UserId,
        start: ReplayStart,
        limit: NonZeroUsize,
    ) -> Result<Replay, ValkeyError> {
        let (id, after) = match start {
            ReplayStart::After(id) => (id, "("),
            ReplayStart::At(id) => (id, ""),
        };
        let answer: Value = self
            .commands
            .invoke(
                self.replay
                    .key(stream_of(user))
                    .arg(id.to_string())
                    .arg(after)
                    .arg(limit.get()),
            )
            .await?;
        replay_of(answer)
    }
}

/// The key of `user`'s stream.
fn stream_of(user: UserId) -> String {
    format!("{STREAM_PREFIX}{user}")
}

/// What the replay script answered, read.
fn replay_of(answer: Value) -> Result<Replay, ValkeyError> {
    let Value::Array(parts) = answer else {
        return Err(ValkeyError::unreadable(
            "the replay answered something other than a list",
        ));
    };
    let [kind, detail] = <[Value; 2]>::try_from(parts)
        .map_err(|_| ValkeyError::unreadable("the replay answered a list of another length"))?;
    match (String::from_redis_value(kind)?.as_str(), detail) {
        ("events", entries) => {
            let entries = StreamRangeReply::from_redis_value(entries)?;
            entries
                .ids
                .iter()
                .map(stored_event_of)
                .collect::<Result<_, _>>()
                .map(Replay::Events)
        }
        ("resync", reason) => {
            let reason = match String::from_redis_value(reason)?.as_str() {
                "older than the stream" => ResyncReason::OlderThanTheStream,
                "newer than its last" => ResyncReason::NewerThanItsLast,
                "recreated" => ResyncReason::Recreated,
                "no stream" => ResyncReason::NoStream,
                _ => return Err(ValkeyError::unreadable("the replay gave an unknown reason")),
            };
            Ok(Replay::Resync(reason))
        }
        _ => Err(ValkeyError::unreadable(
            "the replay answered an unknown kind",
        )),
    }
}

/// An entry of a user's stream, read as the event the append script wrote.
fn stored_event_of(entry: &StreamId) -> Result<StoredEvent, ValkeyError> {
    let unreadable = || ValkeyError::unreadable("an entry of a user's stream is not an event");
    let id = entry.id.parse().map_err(|_| unreadable())?;
    let kind = entry.get::<String>("type").ok_or_else(unreadable)?;
    let at = entry
        .get::<i64>("ts")
        .and_then(time_of)
        .ok_or_else(unreadable)?;
    let data = entry
        .get::<String>("data")
        .and_then(|data| serde_json::from_str(&data).ok())
        .ok_or_else(unreadable)?;
    Ok(StoredEvent {
        id,
        event: UserEvent { kind, at, data },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bulk(text: &str) -> Value {
        Value::BulkString(text.as_bytes().to_vec())
    }

    fn entry(id: &str, fields: &[(&str, &str)]) -> Value {
        let fields = fields
            .iter()
            .flat_map(|&(name, value)| [bulk(name), bulk(value)])
            .collect();
        Value::Array(vec![bulk(id), Value::Array(fields)])
    }

    #[test]
    fn an_id_reads_and_writes_as_milliseconds_and_sequence() {
        let id: EventId = "1795887455087-3".parse().unwrap();

        assert_eq!(id, EventId::new(1_795_887_455_087, 3));
        assert_eq!((id.ms(), id.seq()), (1_795_887_455_087, 3));
        assert_eq!(id.to_string(), "1795887455087-3");
        assert_eq!(
            "0001-02".parse::<EventId>().unwrap().to_string(),
            "1-2",
            "leading zeros, which Valkey reads the same way"
        );
    }

    #[test]
    fn ids_order_by_milliseconds_then_sequence() {
        let ids: Vec<EventId> = ["9-0", "10-0", "10-1", "10-10"]
            .iter()
            .map(|text| text.parse().unwrap())
            .collect();

        assert!(ids.windows(2).all(|pair| pair[0] < pair[1]), "{ids:?}");
    }

    #[test]
    fn a_text_that_is_not_an_id_is_refused_without_being_quoted() {
        for text in [
            "",
            "-",
            "1",
            "1-",
            "-1",
            "1-2-3",
            "+1-2",
            "1-+2",
            "a-1",
            "1-b",
            " 1-2",
            "18446744073709551616-0",
            "1-18446744073709551616",
        ] {
            assert_eq!(text.parse::<EventId>(), Err(NotAnEventId), "{text:?}");
        }
        assert_eq!(NotAnEventId.to_string(), "not an event id");
    }

    #[test]
    fn the_largest_id_is_an_id() {
        let text = format!("{}-{}", u64::MAX, u64::MAX);

        assert_eq!(text.parse::<EventId>().unwrap().to_string(), text);
    }

    #[test]
    fn a_user_s_stream_is_named_for_the_user() {
        let user = UserId::parse("0195f1e4-7a2b-7c3d-8e4f-5a6b7c8d9e0f").unwrap();

        assert_eq!(
            stream_of(user),
            "barras:rt:user:0195f1e4-7a2b-7c3d-8e4f-5a6b7c8d9e0f"
        );
    }

    #[test]
    fn each_reason_to_resync_is_read() {
        for (text, reason) in [
            ("older than the stream", ResyncReason::OlderThanTheStream),
            ("newer than its last", ResyncReason::NewerThanItsLast),
            ("recreated", ResyncReason::Recreated),
            ("no stream", ResyncReason::NoStream),
        ] {
            let answer = Value::Array(vec![bulk("resync"), bulk(text)]);

            assert_eq!(replay_of(answer).unwrap(), Replay::Resync(reason));
        }
    }

    #[test]
    fn events_are_read_in_the_order_of_the_stream() {
        let answer = Value::Array(vec![
            bulk("events"),
            Value::Array(vec![
                entry(
                    "1795887455087-0",
                    &[
                        ("type", "plan.changed"),
                        ("ts", "1795887455087"),
                        ("data", "{\"plan\":\"pro\"}"),
                    ],
                ),
                entry(
                    "1795887455087-1",
                    &[("type", "goal.reached"), ("ts", "-1"), ("data", "null")],
                ),
            ]),
        ]);

        let Replay::Events(events) = replay_of(answer).unwrap() else {
            panic!("events");
        };

        assert_eq!(
            events,
            [
                StoredEvent {
                    id: EventId::new(1_795_887_455_087, 0),
                    event: UserEvent {
                        kind: "plan.changed".to_owned(),
                        at: OffsetDateTime::from_unix_timestamp_nanos(1_795_887_455_087_000_000)
                            .unwrap(),
                        data: serde_json::json!({ "plan": "pro" }),
                    },
                },
                StoredEvent {
                    id: EventId::new(1_795_887_455_087, 1),
                    event: UserEvent {
                        kind: "goal.reached".to_owned(),
                        at: OffsetDateTime::from_unix_timestamp_nanos(-1_000_000).unwrap(),
                        data: Json::Null,
                    },
                },
            ]
        );
    }

    #[test]
    fn no_event_is_an_empty_replay() {
        let answer = Value::Array(vec![bulk("events"), Value::Array(vec![])]);

        assert_eq!(replay_of(answer).unwrap(), Replay::Events(vec![]));
    }

    #[test]
    fn an_answer_the_adapter_did_not_write_is_unreadable() {
        let good = [("type", "a"), ("ts", "1"), ("data", "{}")];
        for answer in [
            bulk("events"),
            Value::Array(vec![bulk("events")]),
            Value::Array(vec![bulk("events"), Value::Array(vec![]), bulk("more")]),
            Value::Array(vec![bulk("later"), Value::Array(vec![])]),
            Value::Array(vec![bulk("resync"), bulk("because")]),
            Value::Array(vec![Value::Int(1), Value::Array(vec![])]),
            Value::Array(vec![bulk("events"), bulk("not entries")]),
            Value::Array(vec![
                bulk("events"),
                Value::Array(vec![entry("not-an-id", &good)]),
            ]),
            Value::Array(vec![
                bulk("events"),
                Value::Array(vec![entry("1-0", &[("ts", "1"), ("data", "{}")])]),
            ]),
            Value::Array(vec![
                bulk("events"),
                Value::Array(vec![entry(
                    "1-0",
                    &[("type", "a"), ("ts", "soon"), ("data", "{}")],
                )]),
            ]),
            Value::Array(vec![
                bulk("events"),
                Value::Array(vec![entry(
                    "1-0",
                    &[("type", "a"), ("ts", "9223372036854775807"), ("data", "{}")],
                )]),
            ]),
            Value::Array(vec![
                bulk("events"),
                Value::Array(vec![entry(
                    "1-0",
                    &[("type", "a"), ("ts", "1"), ("data", "{")],
                )]),
            ]),
        ] {
            let error = replay_of(answer.clone()).unwrap_err();

            assert!(
                matches!(error, ValkeyError::Unreadable(_)),
                "{answer:?}: {error:?}"
            );
        }
    }
}
