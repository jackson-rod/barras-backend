//! The frames the gateway sends (spec §6.4): each is the envelope of ADR-0011, `{ id, type, ts,
//! data }`, with `ts` in RFC 3339 and UTC, and `id` a string. Each event the gateway makes is a
//! struct of its own, with a `type` that takes one value, so that [`RealtimeEvent`] documents
//! them as a `oneOf` with a discriminator (plan, appendix A.6). A user's event passes its
//! producer's type, time and data through ([`UserEventFrame`]).

use std::num::NonZeroU8;

use axum::extract::ws::Utf8Bytes;
use serde::{Serialize, Serializer};
use serde_json::Value;
use time::format_description::well_known::Iso8601;
use time::format_description::well_known::iso8601::{Config, EncodedConfig, TimePrecision};
use time::{OffsetDateTime, UtcOffset};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::metrics::EventType;
use crate::ports::{StoredEvent, Tick, Trend};

/// RFC 3339 as ISO 8601 writes it in UTC, `2026-11-28T17:00:00.123Z`: always three digits of
/// the second, cut rather than rounded, so that every time has one length.
const MILLISECONDS: EncodedConfig = Config::DEFAULT
    .set_time_precision(TimePrecision::Second {
        decimal_digits: NonZeroU8::new(3),
    })
    .encode();

/// An instant as an envelope writes it: RFC 3339, in UTC, to the millisecond. An instant that
/// RFC 3339 cannot write, before the year 0 or after 9999, fails the frame's encoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timestamp(OffsetDateTime);

impl Timestamp {
    pub const fn new(at: OffsetDateTime) -> Self {
        Self(at)
    }
}

impl Serialize for Timestamp {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::Error;

        let written = self
            .0
            .checked_to_offset(UtcOffset::UTC)
            .ok_or_else(|| S::Error::custom("an instant without a UTC form"))?
            .format(&Iso8601::<MILLISECONDS>)
            .map_err(S::Error::custom)?;
        serializer.serialize_str(&written)
    }
}

/// The id of an event the gateway makes itself: a UUID v7, unique and in the order made. Only
/// a user's events carry the id of their history, which a client resumes from.
fn new_id() -> String {
    Uuid::now_v7().to_string()
}

/// The `type` of a [`ReadyEvent`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub enum ReadyEventType {
    Ready,
}

/// What a [`ReadyEvent`] says.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReadyEventData {
    /// When the access token expires: the client sends a fresh one in an `auth` frame before
    /// then, or the connection closes with 4401. RFC 3339, UTC.
    #[schema(value_type = String, format = DateTime)]
    pub expires_at: Timestamp,
}

/// An `auth` frame's token was accepted: after the first frame, the connection is on its user's
/// channel, `user:{id}`; after a later one, of the same user, its expiry moved.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub struct ReadyEvent {
    /// A UUID, unique to this event, which no client resumes from.
    pub id: String,
    pub r#type: ReadyEventType,
    /// When the gateway sent it. RFC 3339, UTC.
    #[schema(value_type = String, format = DateTime)]
    pub ts: Timestamp,
    pub data: ReadyEventData,
}

impl ReadyEvent {
    /// The event sent at `now`, for a token that expires at `expires_at`.
    pub fn new(now: OffsetDateTime, expires_at: OffsetDateTime) -> Self {
        Self {
            id: new_id(),
            r#type: ReadyEventType::Ready,
            ts: Timestamp::new(now),
            data: ReadyEventData {
                expires_at: Timestamp::new(expires_at),
            },
        }
    }
}

/// The code of an [`ErrorEvent`], stable and `SCREAMING_SNAKE_CASE`. `UNAUTHENTICATED`: the
/// first frame was not an `auth` frame with an accepted token within 5 seconds, then the socket
/// closes with 4401; or a later `auth` frame was refused, and the connection stays as it was.
/// `TOKEN_EXPIRED`: the token expired without a fresh one, then the socket closes with 4401.
/// `MALFORMED_FRAME`: a frame could not be read; the third in a row closes the socket with
/// 1008. `UNKNOWN_CHANNEL`: a channel of a `subscribe` or `unsubscribe` frame does not exist, or
/// names a symbol the server does not know, or could not look up then, which a later frame may
/// try again; the frame changes nothing. `TOO_MANY_CHANNELS`: a
/// `subscribe` frame would put the connection on more than 50 market channels; it changes
/// nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RealtimeErrorCode {
    Unauthenticated,
    TokenExpired,
    MalformedFrame,
    UnknownChannel,
    TooManyChannels,
}

/// The `type` of an [`ErrorEvent`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub enum ErrorEventType {
    Error,
}

/// What an [`ErrorEvent`] says.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub struct ErrorEventData {
    pub code: RealtimeErrorCode,
}

/// The gateway refused a frame or a token. It never quotes the frame.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub struct ErrorEvent {
    /// A UUID, unique to this event, which no client resumes from.
    pub id: String,
    pub r#type: ErrorEventType,
    /// When the gateway sent it. RFC 3339, UTC.
    #[schema(value_type = String, format = DateTime)]
    pub ts: Timestamp,
    pub data: ErrorEventData,
}

impl ErrorEvent {
    /// The event sent at `now`, with `code`.
    pub fn new(now: OffsetDateTime, code: RealtimeErrorCode) -> Self {
        Self {
            id: new_id(),
            r#type: ErrorEventType::Error,
            ts: Timestamp::new(now),
            data: ErrorEventData { code },
        }
    }
}

/// The `type` of a [`ResyncEvent`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub enum ResyncEventType {
    Resync,
}

/// What a [`ResyncEvent`] says: nothing more than its type.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct ResyncEventData {}

/// Some of the user's events can no longer be replayed: the app refetches what it shows, which
/// a lost event only delays (ADR-0011).
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub struct ResyncEvent {
    /// A UUID, unique to this event, which no client resumes from.
    pub id: String,
    pub r#type: ResyncEventType,
    /// When the gateway sent it. RFC 3339, UTC.
    #[schema(value_type = String, format = DateTime)]
    pub ts: Timestamp,
    pub data: ResyncEventData,
}

impl ResyncEvent {
    /// The event sent at `now`.
    pub fn new(now: OffsetDateTime) -> Self {
        Self {
            id: new_id(),
            r#type: ResyncEventType::Resync,
            ts: Timestamp::new(now),
            data: ResyncEventData {},
        }
    }
}

/// The `type` of a [`TickEvent`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub enum TickEventType {
    Tick,
}

/// What a [`TickEvent`] says.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub struct TickEventData {
    /// The instrument, as its channel names it: `BTC-USD` for `market:BTC-USD`.
    pub symbol: String,
    /// The quote, as its producer wrote it.
    #[schema(value_type = MarketQuote)]
    pub quote: Value,
}

/// An instrument's quote: its last price and its figures over the last 24 hours. Every number is a
/// decimal string.
// The document's shape alone: the gateway hands the producer's value over unread, and a test of the
// producer, `barras-ingest`'s `QuotePublisher`, holds it to these fields (BAR-34 plan R15).
#[derive(Debug, ToSchema)]
#[schema(rename_all = "camelCase")]
pub struct MarketQuote {
    /// The last price, in `currency`.
    #[schema(example = "88250.5")]
    pub price: String,
    /// The currency of the prices and of `quoteVolume24h`, by its ISO 4217 code.
    #[schema(example = "USD")]
    pub currency: String,
    /// The change of the price over 24 hours, in percent, with 2 decimals.
    #[schema(example = "-1.25")]
    pub change24h: String,
    /// The highest price of the last 24 hours.
    #[schema(example = "89900")]
    pub high24h: String,
    /// The lowest price of the last 24 hours.
    #[schema(example = "87010.25")]
    pub low24h: String,
    /// What was traded in the last 24 hours, in the instrument, such as bitcoins.
    #[schema(example = "1204.55")]
    pub volume24h: String,
    /// What was traded in the last 24 hours, in `currency`.
    #[schema(example = "106301244.12")]
    pub quote_volume24h: String,
    /// When the source gave the quote. RFC 3339, UTC.
    #[schema(format = DateTime)]
    pub at: String,
}

/// An instrument's latest quote, on `market:{symbol}`: the current one first on subscribing,
/// then at most one a second (ADR-0011). Ticks are not replayed.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub struct TickEvent {
    /// A UUID, unique to this event: a tick carries no history.
    pub id: String,
    pub r#type: TickEventType,
    /// When the quote was made. RFC 3339, UTC.
    #[schema(value_type = String, format = DateTime)]
    pub ts: Timestamp,
    pub data: TickEventData,
}

impl TickEvent {
    /// The event of `tick`, at the time of its quote.
    pub fn of(tick: &Tick) -> Self {
        Self {
            id: new_id(),
            r#type: TickEventType::Tick,
            ts: Timestamp::new(tick.at),
            data: TickEventData {
                symbol: tick.symbol.clone(),
                quote: tick.data.clone(),
            },
        }
    }
}

/// The `type` of a [`TrendEvent`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub enum TrendEventType {
    Trend,
}

/// A change of the trends' ranking, on `trends`. Trends are not replayed.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub struct TrendEvent {
    /// A UUID, unique to this event: a trend carries no history.
    pub id: String,
    pub r#type: TrendEventType,
    /// When the ranking changed. RFC 3339, UTC.
    #[schema(value_type = String, format = DateTime)]
    pub ts: Timestamp,
    /// The first of the ranking, as its producer wrote them.
    #[schema(value_type = TrendsTop)]
    pub data: Value,
}

/// The first of the trends, sent when the instruments there, or their order, change, and now and
/// then again unchanged, as after a restart: the same for everyone and informative only. The app
/// reads the whole list from `GET /api/v1/trends`.
// The document's shape alone, as `MarketQuote`'s: a test of the producer, `barras-ingest`'s
// `TrendPublisher`, holds it to these fields.
#[derive(Debug, ToSchema)]
#[schema(rename_all = "camelCase")]
pub struct TrendsTop {
    /// When the ranking was made. RFC 3339, UTC.
    #[schema(format = DateTime)]
    pub computed_at: String,
    /// The 8 first at most, in the order of the ranking; none when nothing is ranked.
    #[schema(max_items = 8)]
    pub items: Vec<TrendsTopItem>,
}

/// An instrument of a [`TrendsTop`].
#[derive(Debug, ToSchema)]
#[schema(rename_all = "camelCase")]
pub struct TrendsTopItem {
    /// The id by which the instrument is read.
    #[schema(format = "uuid")]
    pub instrument_id: String,
    /// Its symbol, as `market:{symbol}` names it.
    #[schema(example = "BTC-USD")]
    pub symbol: String,
    /// How much is happening to it next to the others, from 0 to 100.
    #[schema(maximum = 100)]
    pub score: u8,
    /// Its place, from 1.
    #[schema(minimum = 1)]
    pub rank: u32,
}

impl TrendEvent {
    /// The event of `trend`, at its time.
    pub fn of(trend: &Trend) -> Self {
        Self {
            id: new_id(),
            r#type: TrendEventType::Trend,
            ts: Timestamp::new(trend.at),
            data: trend.data.clone(),
        }
    }
}

/// The types of the events the gateway makes itself, [`RealtimeEvent`]'s: the app tells the
/// events on a socket apart by their type alone, so a user's event of one of them is dropped.
pub const RESERVED_EVENT_TYPES: [&str; 5] = ["ready", "error", "resync", "tick", "trend"];

/// Every event the gateway makes itself, keyed on `type`. A user's events, whose `type` their
/// producer names, are documented by each module that sends them.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
#[serde(untagged)]
#[schema(discriminator(property_name = "type", mapping(
    ("ready" = "#/components/schemas/ReadyEvent"),
    ("error" = "#/components/schemas/ErrorEvent"),
    ("resync" = "#/components/schemas/ResyncEvent"),
    ("tick" = "#/components/schemas/TickEvent"),
    ("trend" = "#/components/schemas/TrendEvent"),
)))]
pub enum RealtimeEvent {
    Ready(ReadyEvent),
    Error(ErrorEvent),
    Resync(ResyncEvent),
    Tick(TickEvent),
    Trend(TrendEvent),
}

impl RealtimeEvent {
    /// The frame's text.
    pub fn encode(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self)
    }

    /// The event's type, as the gateway's metrics count it.
    pub(crate) fn event_type(&self) -> EventType {
        match self {
            Self::Ready(_) => EventType::Ready,
            Self::Error(_) => EventType::Error,
            Self::Resync(_) => EventType::Resync,
            Self::Tick(_) => EventType::Tick,
            Self::Trend(_) => EventType::Trend,
        }
    }
}

/// The most a frame the gateway sends may hold: half of what a socket keeps for writing, so
/// that one always fits. A user's event holds 8 KiB of data at most; a tick or a trend larger
/// than this is dropped.
pub(crate) const MOST_FRAME_SENT: usize = 32 * 1024;

/// The text of `event`, ready to send, or `None`, logged, when it cannot be written or is larger
/// than [`MOST_FRAME_SENT`].
pub(crate) fn written(event: impl Into<RealtimeEvent>) -> Option<Utf8Bytes> {
    match event.into().encode() {
        Ok(text) => sendable(text),
        Err(error) => {
            tracing::error!(error = %error, "a realtime event could not be written");
            None
        }
    }
}

/// `text`, ready to send, or `None`, logged, when it is larger than [`MOST_FRAME_SENT`].
pub(crate) fn sendable(text: String) -> Option<Utf8Bytes> {
    if text.len() > MOST_FRAME_SENT {
        tracing::warn!(
            bytes = text.len(),
            "a realtime event larger than 32 KiB was dropped"
        );
        return None;
    }
    Some(Utf8Bytes::from(text))
}

impl From<ReadyEvent> for RealtimeEvent {
    fn from(event: ReadyEvent) -> Self {
        Self::Ready(event)
    }
}

impl From<ErrorEvent> for RealtimeEvent {
    fn from(event: ErrorEvent) -> Self {
        Self::Error(event)
    }
}

impl From<ResyncEvent> for RealtimeEvent {
    fn from(event: ResyncEvent) -> Self {
        Self::Resync(event)
    }
}

impl From<TickEvent> for RealtimeEvent {
    fn from(event: TickEvent) -> Self {
        Self::Tick(event)
    }
}

impl From<TrendEvent> for RealtimeEvent {
    fn from(event: TrendEvent) -> Self {
        Self::Trend(event)
    }
}

/// An event of the user's own, on `user:{id}`: what changed for the user, sent by a module of the
/// server, which documents the events it sends; the app refetches what it shows. Its `id` is the
/// one id a client resumes from: sent back as `lastEventId` in an `auth` frame, it replays every
/// event of the user after it. The ids of the gateway's own events resume nothing.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
#[schema(as = UserEvent)]
pub struct UserEventFrame {
    /// The id the user's history gave it, `<milliseconds>-<sequence>`, which orders the user's
    /// events: the one kind of id a client resumes from.
    #[schema(pattern = "^[0-9]+-[0-9]+$", example = "1795887455087-3")]
    pub id: String,
    /// What changed, named by the module that sent it, such as `plan.changed`: never `ready`,
    /// `error`, `resync`, `tick` or `trend`, the types of the gateway's own events.
    #[schema(pattern = "^(?!(?:ready|error|resync|tick|trend)$)")]
    pub r#type: String,
    /// When it happened, as its module dates it. RFC 3339, UTC.
    #[schema(value_type = String, format = DateTime)]
    pub ts: Timestamp,
    /// What changed, as its module writes it: an object, which the module documents.
    #[schema(value_type = Object)]
    pub data: Value,
}

impl UserEventFrame {
    /// The frame of `stored`.
    pub fn of(stored: &StoredEvent) -> Self {
        Self {
            id: stored.id.to_string(),
            r#type: stored.event.kind.clone(),
            ts: Timestamp::new(stored.event.at),
            data: stored.event.data.clone(),
        }
    }

    /// The frame's text.
    pub fn encode(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Map, json};
    use time::{Date, Month, PrimitiveDateTime, Time};

    use super::*;
    use crate::ports::{EventId, UserEvent};

    /// The instant of `date`, `(year, month, day)`, at `time`, `(hour, minute, second, nanos)`,
    /// in UTC.
    fn utc(
        (year, month, day): (i32, u8, u8),
        (hour, minute, second, nanos): (u8, u8, u8, u32),
    ) -> OffsetDateTime {
        let month = Month::try_from(month).unwrap();
        let date = Date::from_calendar_date(year, month, day).unwrap();
        let time = Time::from_hms_nano(hour, minute, second, nanos).unwrap();
        PrimitiveDateTime::new(date, time).assume_utc()
    }

    /// `at` at `hours` from UTC: the same instant, written otherwise.
    fn at_offset(at: OffsetDateTime, hours: i8) -> OffsetDateTime {
        at.to_offset(UtcOffset::from_hms(hours, 0, 0).unwrap())
    }

    #[test]
    fn a_text_of_32_kib_is_sent_and_a_longer_one_is_dropped() {
        assert_eq!(sendable("a".repeat(32 * 1024)).unwrap().len(), 32 * 1024);
        assert!(sendable("a".repeat(32 * 1024 + 1)).is_none());
    }

    /// The frame `event` encodes to, parsed back.
    fn encoded(event: impl Into<RealtimeEvent>) -> Map<String, Value> {
        let text = event.into().encode().unwrap();
        let Value::Object(fields) = serde_json::from_str(&text).unwrap() else {
            panic!("not an object: {text}");
        };
        fields
    }

    /// The keys of `fields`, sorted.
    fn keys(fields: &Map<String, Value>) -> Vec<&str> {
        let mut keys: Vec<&str> = fields.keys().map(String::as_str).collect();
        keys.sort_unstable();
        keys
    }

    /// Whether `id` is a UUID v7 written as one.
    fn is_uuid_v7(id: &Value) -> bool {
        let id = id.as_str().unwrap_or_default();
        Uuid::try_parse(id).is_ok_and(|uuid| uuid.get_version_num() == 7 && uuid.to_string() == id)
    }

    #[test]
    fn a_ready_event_is_the_envelope_with_the_tokens_expiry() {
        let now = utc((2026, 11, 28), (17, 0, 0, 123_000_000));
        let expires_at = utc((2026, 11, 28), (17, 15, 0, 0));

        let fields = encoded(ReadyEvent::new(now, expires_at));

        assert_eq!(keys(&fields), ["data", "id", "ts", "type"]);
        assert!(is_uuid_v7(&fields["id"]), "{fields:?}");
        assert_eq!(fields["type"], "ready");
        assert_eq!(fields["ts"], "2026-11-28T17:00:00.123Z");
        assert_eq!(
            fields["data"],
            json!({ "expiresAt": "2026-11-28T17:15:00.000Z" })
        );
    }

    #[test]
    fn every_time_is_written_in_utc_with_three_digits_of_the_second_cut() {
        let in_bogota = at_offset(utc((2026, 11, 29), (2, 59, 59, 999_999_999)), -5);

        let fields = encoded(ResyncEvent::new(in_bogota));

        assert_eq!(fields["ts"], "2026-11-29T02:59:59.999Z");
    }

    #[test]
    fn an_error_event_carries_its_code_alone() {
        let now = utc((2026, 11, 28), (17, 0, 0, 0));
        let codes = [
            (RealtimeErrorCode::Unauthenticated, "UNAUTHENTICATED"),
            (RealtimeErrorCode::TokenExpired, "TOKEN_EXPIRED"),
            (RealtimeErrorCode::MalformedFrame, "MALFORMED_FRAME"),
            (RealtimeErrorCode::UnknownChannel, "UNKNOWN_CHANNEL"),
            (RealtimeErrorCode::TooManyChannels, "TOO_MANY_CHANNELS"),
        ];
        for (code, written) in codes {
            let fields = encoded(ErrorEvent::new(now, code));

            assert_eq!(fields["type"], "error");
            assert_eq!(fields["data"], json!({ "code": written }));
        }
    }

    #[test]
    fn a_resync_event_says_nothing_more_than_its_type() {
        let fields = encoded(ResyncEvent::new(utc((2026, 11, 28), (17, 0, 0, 0))));

        assert_eq!(keys(&fields), ["data", "id", "ts", "type"]);
        assert_eq!(fields["type"], "resync");
        assert_eq!(fields["data"], json!({}));
    }

    #[test]
    fn a_tick_event_carries_the_symbol_and_the_quote_at_the_time_of_the_quote() {
        let tick = Tick {
            symbol: "BTC-USD".to_owned(),
            at: utc((2026, 11, 28), (16, 59, 58, 250_000_000)),
            data: json!({ "price": "88250.5" }),
        };

        let fields = encoded(TickEvent::of(&tick));

        assert!(is_uuid_v7(&fields["id"]), "{fields:?}");
        assert_eq!(fields["type"], "tick");
        assert_eq!(fields["ts"], "2026-11-28T16:59:58.250Z");
        assert_eq!(
            fields["data"],
            json!({ "symbol": "BTC-USD", "quote": { "price": "88250.5" } })
        );
    }

    #[test]
    fn a_trend_event_carries_the_ranking_as_its_data() {
        let trend = Trend {
            at: utc((2026, 11, 28), (17, 0, 1, 0)),
            data: json!({ "items": [{ "symbol": "BTC-USD", "score": 91 }] }),
        };

        let fields = encoded(TrendEvent::of(&trend));

        assert_eq!(fields["type"], "trend");
        assert_eq!(fields["ts"], "2026-11-28T17:00:01.000Z");
        assert_eq!(
            fields["data"],
            json!({ "items": [{ "symbol": "BTC-USD", "score": 91 }] })
        );
    }

    #[test]
    fn every_event_the_gateway_makes_has_an_id_of_its_own() {
        let now = utc((2026, 11, 28), (17, 0, 0, 0));

        let first = encoded(ResyncEvent::new(now));
        let second = encoded(ResyncEvent::new(now));

        assert_ne!(first["id"], second["id"]);
    }

    #[test]
    fn a_users_event_passes_its_producers_type_time_and_data_with_its_id() {
        let stored = StoredEvent {
            id: EventId::new(1_795_887_455_087, 3),
            event: UserEvent {
                kind: "plan.changed".to_owned(),
                at: at_offset(utc((2026, 11, 28), (16, 0, 0, 500_000_000)), 1),
                data: json!({ "plan": "pro" }),
            },
        };

        let text = UserEventFrame::of(&stored).encode().unwrap();

        let frame: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            frame,
            json!({
                "id": "1795887455087-3",
                "type": "plan.changed",
                "ts": "2026-11-28T16:00:00.500Z",
                "data": { "plan": "pro" },
            })
        );
    }

    #[test]
    fn a_time_rfc_3339_cannot_write_fails_the_encoding() {
        let before_year_zero = utc((-1, 12, 31), (23, 0, 0, 0));

        let refused = RealtimeEvent::from(ResyncEvent::new(before_year_zero)).encode();

        assert!(refused.is_err(), "{refused:?}");
    }
}
