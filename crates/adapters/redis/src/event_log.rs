//! Each user's events, in a capped stream that replays what a reconnecting client missed, and
//! the notification that tells every node that a user has a new one (spec §6.6, §7).

use std::fmt;
use std::num::NonZeroUsize;
use std::str::FromStr;

use barras_kernel::UserId;
use redis::streams::{StreamId, StreamRangeReply};
use redis::{FromRedisValue, Script, Value};
use serde_json::Value as Json;
use thiserror::Error;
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

/// The most an event's data may take, written as JSON: a user event says what changed, and the
/// app refetches it (ADR-0011), so its data is a few ids, never a document.
pub const MOST_DATA_BYTES: usize = 8 * 1024;

/// How deep an event's data may nest arrays and objects. serde_json refuses to read past 128
/// levels, so an entry nested deeper would be kept and never read back; 32 leaves room to spare.
pub const MOST_DATA_DEPTH: usize = 32;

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

/// Answers the last id a user's stream gave, or nothing when the user has no stream.
///
/// KEYS[1] the stream. `XINFO STREAM` fails on a missing key, so the script asks first.
const LAST_ID: &str = r"
if redis.call('EXISTS', KEYS[1]) == 0 then return false end
local info = redis.call('XINFO', 'STREAM', KEYS[1])
for i = 1, #info, 2 do
  if info[i] == 'last-generated-id' then return info[i + 1] end
end
return false
";

/// Answers the events of a user's stream from a start, or why the client must refetch instead,
/// with the last id the stream gave, in one step, so that nothing changes between them (plan,
/// appendix A.2). The last id is `false` when the user has no stream.
///
/// KEYS[1] the stream. ARGV: [1] `after`, `at` or `first`; [2] the id of `after` and `at`; [3]
/// how many events at most.
///
/// From an id, every entry after it is still there when the id is one of the stream's entries:
/// trimming removes the oldest entries only. An id before the first entry of a stream that lost
/// entries to trimming (`entries-added` above `length`) is older than what the stream keeps.
/// Before the first entry of a stream that never lost one, it belongs to a stream that came
/// before this one, which expired or which Valkey lost. An id newer than the last one the stream
/// gave was never one of its ids. And an id within the stream's range that is not one of its
/// entries was lost with the entries after it, as when a failover loses the tail of a stream and
/// Valkey gives those ids again. No field names the last entry trimmed, so a client whose last
/// id is exactly that one is told to refetch, needlessly.
///
/// From the first entry, for a connection whose user had no stream when it joined, every entry
/// came after the join, so the replay is whole unless the stream lost entries to trimming.
const REPLAY: &str = r"
if redis.call('EXISTS', KEYS[1]) == 0 then
  if ARGV[1] == 'first' then return {'events', false, {}} end
  return {'resync', 'no stream', false}
end
local info = redis.call('XINFO', 'STREAM', KEYS[1])
local field = {}
for i = 1, #info, 2 do field[info[i]] = info[i + 1] end
local last = field['last-generated-id']
local trimmed = field['entries-added'] > field['length']
if ARGV[1] == 'first' then
  if trimmed then return {'resync', 'older than the stream', last} end
  return {'events', last, redis.call('XRANGE', KEYS[1], '-', '+', 'COUNT', ARGV[3])}
end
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
local start = ARGV[2]
if less(last, start) then return {'resync', 'newer than its last', last} end
local first = field['first-entry']
if type(first) ~= 'table' or less(start, first[1]) then
  if trimmed then return {'resync', 'older than the stream', last} end
  return {'resync', 'recreated', last}
end
if #redis.call('XRANGE', KEYS[1], start, start) == 0 then
  return {'resync', 'not in the stream', last}
end
local from = start
if ARGV[1] == 'after' then from = '(' .. start end
return {'events', last, redis.call('XRANGE', KEYS[1], from, '+', 'COUNT', ARGV[3])}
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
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
    /// The envelope's `data`: at most [`MOST_DATA_BYTES`] as JSON, nested at most
    /// [`MOST_DATA_DEPTH`] deep.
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
    /// After this id: what a connection whose last event, or baseline, was this one missed,
    /// whether it comes back with it as its `lastEventId`, is told by a notification that its
    /// user has a new event, or is replayed once the node's subscription is back.
    After(EventId),
    /// At this id, included: the event a notification announced, and any after it.
    At(EventId),
    /// At the first event of the stream: for a connection whose user had no stream when it
    /// joined, so that every event the stream holds came after.
    First,
}

/// What a replay answers. Each answer carries `last`, the last id the stream gave, which is the
/// connection's baseline from then on, or `None` when the user has no stream: a connection keeps
/// one from its join ([`EventLog::last_id`]) and from each answer, so that it can always be
/// replayed.
#[derive(Debug, Clone, PartialEq)]
pub enum Replay {
    /// Every event from the start, oldest first, at most as many as asked for: fewer means that
    /// none is left after the last.
    Events {
        events: Vec<StoredEvent>,
        last: Option<EventId>,
    },
    /// The client must refetch what it shows: the events after the start are not all in the
    /// stream, or one of them cannot be read (spec §6.6).
    Resync {
        reason: ResyncReason,
        last: Option<EventId>,
    },
}

impl Replay {
    /// The last id the stream gave when the replay ran: the connection's new baseline.
    pub fn last(&self) -> Option<EventId> {
        match self {
            Self::Events { last, .. } | Self::Resync { last, .. } => *last,
        }
    }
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
    /// The start lies within the stream's ids but is not one of its entries: Valkey lost it with
    /// the entries after it, as a failover that loses the tail of a stream does.
    NotInTheStream,
    /// An event after the start cannot be read, since something other than this adapter wrote
    /// it: the client refetches rather than miss it, and the baseline moves past it.
    UnreadableEvent,
}

/// The types of the events the realtime gateway sends itself, which a user's event never takes:
/// the app tells the events on a socket apart by their type alone.
pub const RESERVED_TYPES: [&str; 5] = ["ready", "error", "resync", "tick", "trend"];

/// Why an event was not appended.
#[derive(Debug, Error)]
pub enum AppendError {
    /// Its type is one the realtime gateway sends itself, [`RESERVED_TYPES`].
    #[error("the event's type is one the realtime gateway sends itself")]
    ReservedType,
    /// Its data takes more than [`MOST_DATA_BYTES`] as JSON.
    #[error("the event's data is larger than 8 KiB")]
    TooLarge,
    /// Its data nests arrays and objects deeper than [`MOST_DATA_DEPTH`].
    #[error("the event's data nests deeper than 32 levels")]
    TooDeep,
    /// Valkey did not take it, or its answer did not come in time.
    #[error(transparent)]
    Valkey(#[from] ValkeyError),
}

/// The users' event streams. Cloning shares the connection.
#[derive(Clone)]
pub struct EventLog {
    commands: Commands,
    append: Script,
    last_id: Script,
    replay: Script,
}

impl EventLog {
    pub(crate) fn new(commands: Commands) -> Self {
        Self {
            commands,
            append: Script::new(APPEND),
            last_id: Script::new(LAST_ID),
            replay: Script::new(REPLAY),
        }
    }

    /// Appends `event` to `user`'s stream, which keeps about the last 1,000 and expires a day
    /// after its last event, and tells every node through the channel `barras:rt:user`, in one
    /// step; answers the id the event was given. The time is kept to the millisecond.
    ///
    /// An append can land and still answer [`ValkeyError::NoAnswerInTime`], when Valkey ran it
    /// but its answer came after the second: a retry then appends the event twice, which only
    /// makes the app refetch twice, since a user event says what changed.
    pub async fn append(&self, user: UserId, event: &UserEvent) -> Result<EventId, AppendError> {
        if RESERVED_TYPES.contains(&event.kind.as_str()) {
            return Err(AppendError::ReservedType);
        }
        if nests_deeper_than(&event.data, MOST_DATA_DEPTH) {
            return Err(AppendError::TooDeep);
        }
        let data = event.data.to_string();
        if data.len() > MOST_DATA_BYTES {
            return Err(AppendError::TooLarge);
        }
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
                    .arg(data),
            )
            .await?;
        id.parse().map_err(|_| {
            AppendError::Valkey(ValkeyError::unreadable(
                "XADD answered something other than an id",
            ))
        })
    }

    /// The last id `user`'s stream gave, or `None` when the user has no stream: a connection's
    /// baseline when it joins without a `lastEventId`, from which it can be replayed with
    /// [`ReplayStart::After`], or with [`ReplayStart::First`] when there was no stream.
    pub async fn last_id(&self, user: UserId) -> Result<Option<EventId>, ValkeyError> {
        let id: Option<String> = self
            .commands
            .invoke(&self.last_id.key(stream_of(user)))
            .await?;
        id.map(|id| id.parse())
            .transpose()
            .map_err(|_| ValkeyError::unreadable("a stream's last id is not an id"))
    }

    /// The events of `user`'s stream from `start`, oldest first, at most `limit`, or why the
    /// client must refetch instead, with the stream's last id. One call serves a client that
    /// comes back with its `lastEventId`, a connection told by a notification that its user has
    /// a new event, and every connection once the node's subscription is back.
    pub async fn replay(
        &self,
        user: UserId,
        start: ReplayStart,
        limit: NonZeroUsize,
    ) -> Result<Replay, ValkeyError> {
        let (mode, id) = match start {
            ReplayStart::After(id) => ("after", id.to_string()),
            ReplayStart::At(id) => ("at", id.to_string()),
            ReplayStart::First => ("first", String::new()),
        };
        let answer: Value = self
            .commands
            .invoke(
                self.replay
                    .key(stream_of(user))
                    .arg(mode)
                    .arg(id)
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

/// Whether `value` nests arrays and objects deeper than `most` levels. It walks with a list of
/// its own rather than recursion, so that no depth can exhaust the stack.
fn nests_deeper_than(value: &Json, most: usize) -> bool {
    let mut pending = vec![(value, 0)];
    while let Some((value, depth)) = pending.pop() {
        let children: Vec<&Json> = match value {
            Json::Array(items) => items.iter().collect(),
            Json::Object(fields) => fields.values().collect(),
            _ => continue,
        };
        if depth + 1 > most {
            return true;
        }
        pending.extend(children.into_iter().map(|child| (child, depth + 1)));
    }
    false
}

/// What the replay script answered, read.
fn replay_of(answer: Value) -> Result<Replay, ValkeyError> {
    let Value::Array(parts) = answer else {
        return Err(ValkeyError::unreadable(
            "the replay answered something other than a list",
        ));
    };
    let [kind, second, third] = <[Value; 3]>::try_from(parts)
        .map_err(|_| ValkeyError::unreadable("the replay answered a list of another length"))?;
    match String::from_redis_value(kind)?.as_str() {
        "events" => {
            let last = last_of(second)?;
            let entries = StreamRangeReply::from_redis_value(third)?;
            match entries
                .ids
                .iter()
                .map(stored_event_of)
                .collect::<Option<Vec<_>>>()
            {
                Some(events) => Ok(Replay::Events { events, last }),
                None => Ok(Replay::Resync {
                    reason: ResyncReason::UnreadableEvent,
                    last,
                }),
            }
        }
        "resync" => {
            let reason = match String::from_redis_value(second)?.as_str() {
                "older than the stream" => ResyncReason::OlderThanTheStream,
                "newer than its last" => ResyncReason::NewerThanItsLast,
                "recreated" => ResyncReason::Recreated,
                "no stream" => ResyncReason::NoStream,
                "not in the stream" => ResyncReason::NotInTheStream,
                _ => return Err(ValkeyError::unreadable("the replay gave an unknown reason")),
            };
            Ok(Replay::Resync {
                reason,
                last: last_of(third)?,
            })
        }
        _ => Err(ValkeyError::unreadable(
            "the replay answered an unknown kind",
        )),
    }
}

/// The last id a stream gave, as the replay script answers it: nothing without a stream.
fn last_of(value: Value) -> Result<Option<EventId>, ValkeyError> {
    Option::<String>::from_redis_value(value)?
        .map(|id| id.parse())
        .transpose()
        .map_err(|_| ValkeyError::unreadable("a stream's last id is not an id"))
}

/// An entry of a user's stream, read as the event the append script wrote; `None` for an entry
/// something else wrote.
fn stored_event_of(entry: &StreamId) -> Option<StoredEvent> {
    Some(StoredEvent {
        id: entry.id.parse().ok()?,
        event: UserEvent {
            kind: entry.get::<String>("type")?,
            at: entry.get::<i64>("ts").and_then(time_of)?,
            data: serde_json::from_str(&entry.get::<String>("data")?).ok()?,
        },
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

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

    fn events(last: Value, entries: Vec<Value>) -> Value {
        Value::Array(vec![bulk("events"), last, Value::Array(entries)])
    }

    /// `depth` arrays, one inside the other.
    fn nested(depth: usize) -> Json {
        (0..depth).fold(Json::Null, |inner, _| Json::Array(vec![inner]))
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
    fn data_up_to_the_most_depth_is_accepted_and_deeper_is_not() {
        assert!(!nests_deeper_than(&json!(7), MOST_DATA_DEPTH));
        assert!(!nests_deeper_than(
            &nested(MOST_DATA_DEPTH),
            MOST_DATA_DEPTH
        ));
        assert!(nests_deeper_than(
            &nested(MOST_DATA_DEPTH + 1),
            MOST_DATA_DEPTH
        ));
        assert!(nests_deeper_than(
            &json!({ "a": [1, { "b": nested(MOST_DATA_DEPTH - 2) }] }),
            MOST_DATA_DEPTH
        ));
        assert!(!nests_deeper_than(
            &json!({ "a": [1, { "b": nested(MOST_DATA_DEPTH - 3) }] }),
            MOST_DATA_DEPTH
        ));
        // Far past serde_json's own limit, built without recursion.
        assert!(nests_deeper_than(&nested(10_000), MOST_DATA_DEPTH));
    }

    #[test]
    fn each_reason_to_resync_is_read_with_the_last_id() {
        for (text, reason) in [
            ("older than the stream", ResyncReason::OlderThanTheStream),
            ("newer than its last", ResyncReason::NewerThanItsLast),
            ("recreated", ResyncReason::Recreated),
            ("not in the stream", ResyncReason::NotInTheStream),
        ] {
            let answer = Value::Array(vec![bulk("resync"), bulk(text), bulk("5-1")]);

            let replay = replay_of(answer).unwrap();

            assert_eq!(
                replay,
                Replay::Resync {
                    reason,
                    last: Some(EventId::new(5, 1))
                }
            );
            assert_eq!(replay.last(), Some(EventId::new(5, 1)));
        }
        let none = Value::Array(vec![bulk("resync"), bulk("no stream"), Value::Nil]);
        assert_eq!(
            replay_of(none).unwrap(),
            Replay::Resync {
                reason: ResyncReason::NoStream,
                last: None
            }
        );
    }

    #[test]
    fn events_are_read_in_the_order_of_the_stream_with_the_last_id() {
        let answer = events(
            bulk("1795887455087-1"),
            vec![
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
            ],
        );

        let replay = replay_of(answer).unwrap();

        assert_eq!(
            replay,
            Replay::Events {
                events: vec![
                    StoredEvent {
                        id: EventId::new(1_795_887_455_087, 0),
                        event: UserEvent {
                            kind: "plan.changed".to_owned(),
                            at: OffsetDateTime::from_unix_timestamp_nanos(
                                1_795_887_455_087_000_000
                            )
                            .unwrap(),
                            data: json!({ "plan": "pro" }),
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
                ],
                last: Some(EventId::new(1_795_887_455_087, 1)),
            }
        );
    }

    #[test]
    fn no_event_is_an_empty_replay_with_or_without_a_stream() {
        assert_eq!(
            replay_of(events(bulk("9-0"), vec![])).unwrap(),
            Replay::Events {
                events: vec![],
                last: Some(EventId::new(9, 0))
            }
        );
        assert_eq!(
            replay_of(events(Value::Nil, vec![])).unwrap(),
            Replay::Events {
                events: vec![],
                last: None
            }
        );
    }

    #[test]
    fn an_entry_the_adapter_did_not_write_is_a_resync_past_it() {
        let good = entry("1-0", &[("type", "a"), ("ts", "1"), ("data", "{}")]);
        for bad in [
            entry("not-an-id", &[("type", "a"), ("ts", "1"), ("data", "{}")]),
            entry("1-1", &[("ts", "1"), ("data", "{}")]),
            entry("1-1", &[("type", "a"), ("ts", "soon"), ("data", "{}")]),
            entry(
                "1-1",
                &[("type", "a"), ("ts", "9223372036854775807"), ("data", "{}")],
            ),
            entry("1-1", &[("type", "a"), ("ts", "1"), ("data", "{")]),
            entry("1-1", &[("type", "a"), ("ts", "1")]),
        ] {
            let answer = events(bulk("1-1"), vec![good.clone(), bad.clone()]);

            assert_eq!(
                replay_of(answer).unwrap(),
                Replay::Resync {
                    reason: ResyncReason::UnreadableEvent,
                    last: Some(EventId::new(1, 1))
                },
                "{bad:?}"
            );
        }
    }

    #[test]
    fn an_answer_the_script_did_not_give_is_unreadable() {
        for answer in [
            bulk("events"),
            Value::Array(vec![bulk("events"), Value::Nil]),
            Value::Array(vec![
                bulk("events"),
                Value::Nil,
                Value::Array(vec![]),
                bulk("more"),
            ]),
            Value::Array(vec![bulk("later"), Value::Nil, Value::Array(vec![])]),
            Value::Array(vec![bulk("resync"), bulk("because"), Value::Nil]),
            Value::Array(vec![bulk("resync"), bulk("recreated"), bulk("not-an-id")]),
            Value::Array(vec![Value::Int(1), Value::Nil, Value::Array(vec![])]),
            events(bulk("not-an-id"), vec![]),
            events(Value::Nil, vec![bulk("not an entry")]),
        ] {
            let error = replay_of(answer.clone()).unwrap_err();

            assert!(
                matches!(error, ValkeyError::Unreadable(_)),
                "{answer:?}: {error:?}"
            );
        }
    }

    #[tokio::test]
    async fn an_event_of_a_type_the_gateway_sends_itself_is_refused_before_valkey_is_asked() {
        // A client that never connects: the refusal comes before any command.
        let url = crate::ValkeyUrl::parse("redis://127.0.0.1:1").unwrap();
        let log = crate::Valkey::new(&url).unwrap().event_log();
        let user = UserId::generate();

        for kind in ["ready", "error", "resync", "tick", "trend"] {
            let event = UserEvent {
                kind: kind.to_owned(),
                at: OffsetDateTime::UNIX_EPOCH,
                data: serde_json::json!({}),
            };

            let refused = log.append(user, &event).await;

            assert!(
                matches!(refused, Err(AppendError::ReservedType)),
                "{kind}: {refused:?}"
            );
        }
        assert_eq!(
            RESERVED_TYPES,
            ["ready", "error", "resync", "tick", "trend"]
        );
    }

    #[test]
    fn each_refusal_of_an_append_is_a_fixed_sentence() {
        assert_eq!(
            AppendError::ReservedType.to_string(),
            "the event's type is one the realtime gateway sends itself"
        );
        assert_eq!(
            AppendError::TooLarge.to_string(),
            "the event's data is larger than 8 KiB"
        );
        assert_eq!(
            AppendError::TooDeep.to_string(),
            "the event's data nests deeper than 32 levels"
        );
        assert_eq!(
            AppendError::from(ValkeyError::NoAnswerInTime).to_string(),
            "Valkey did not answer within 1 second"
        );
    }
}
