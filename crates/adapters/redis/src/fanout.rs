//! The node's one subscription to the realtime channels, and what is published on them (spec
//! §6.5, §7).

use std::time::Duration;

use barras_kernel::UserId;
use redis::aio::{ConnectionManager, ConnectionManagerConfig};
use redis::{Client, PushInfo, PushKind, Value};
use serde_json::{Value as Json, json};
use time::OffsetDateTime;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::time::Instant;

use crate::client::{COMMAND_LIMIT, Commands};
use crate::wire::{TICKS_CHANNEL, TRENDS_CHANNEL, USER_CHANNEL, ms_of, time_of};
use crate::{EventId, ValkeyError};

/// How long a dropped subscription is left to redis-rs, which subscribes again as soon as it has
/// reconnected, before the fanout sends the subscription itself: redis-rs ignores a failure of
/// its own (plan, appendix A.1). Also how long the fanout waits after an attempt that failed.
const RESUBSCRIBE_AFTER: Duration = Duration::from_secs(5);

/// The longest delay between two attempts to reconnect. redis-rs adds up to as much again as
/// jitter, so two attempts are at most a second apart (plan, refinement 1).
const MOST_BETWEEN_ATTEMPTS: Duration = Duration::from_millis(500);

/// A tick of an instrument: its symbol, such as `BTC-COP`, the time of its quote, and its data.
/// The time is kept to the millisecond.
#[derive(Debug, Clone, PartialEq)]
pub struct Tick {
    pub symbol: String,
    pub at: OffsetDateTime,
    pub data: Json,
}

/// A change of the trends' ranking: its time and its data. The time is kept to the millisecond.
#[derive(Debug, Clone, PartialEq)]
pub struct Trend {
    pub at: OffsetDateTime,
    pub data: Json,
}

/// What the fanout yields.
#[derive(Debug, Clone, PartialEq)]
pub enum FanoutEvent {
    /// A tick, from `barras:rt:ticks`.
    Tick(Tick),
    /// A change of the trends, from `barras:rt:trends`.
    Trend(Trend),
    /// `user` has a new event, `id`, in their stream, from `barras:rt:user`; the stream holds it.
    UserEvent { user: UserId, id: EventId },
    /// The subscription is up: the first time, and again after each drop. Whatever was published
    /// while it was down did not reach this node, so each connection replays its user's stream
    /// from the last event it was sent (spec §6.6, plan, refinement 1).
    Subscribed,
}

/// The node's one subscription to `barras:rt:ticks`, `barras:rt:trends` and `barras:rt:user`, on
/// a connection of its own that retries without end, at most a second apart, and subscribes again
/// after Valkey drops it. It yields each message once, and says when the subscription is up. A
/// message it cannot read is skipped with a warning.
///
/// It connects and subscribes when [`next`](Self::next) is first awaited, and it must keep
/// being awaited: the messages wait for it in memory. Producers publish through
/// [`Valkey::publish_tick`](crate::Valkey::publish_tick) and
/// [`Valkey::publish_trend`](crate::Valkey::publish_trend), and through
/// [`EventLog::append`](crate::EventLog::append) for a user's event.
pub struct Fanout {
    subscription: ConnectionManager,
    pushes: UnboundedReceiver<PushInfo>,
    /// When to send the subscription again, while it is not up: `None` while it is.
    next_attempt: Option<Instant>,
}

impl Fanout {
    pub(crate) fn new(client: Client) -> Result<Self, ValkeyError> {
        let (sender, pushes) = unbounded_channel();
        let config = ConnectionManagerConfig::new()
            .set_push_sender(sender)
            .set_automatic_resubscription()
            // With redis-rs's six retries, a subscription lost in a longer outage stays lost
            // (plan, appendix A.1).
            .set_number_of_retries(usize::MAX)
            .set_max_delay(MOST_BETWEEN_ATTEMPTS)
            .set_connection_timeout(Some(COMMAND_LIMIT))
            .set_response_timeout(Some(COMMAND_LIMIT));
        Ok(Self {
            subscription: ConnectionManager::new_lazy_with_config(client, config)?,
            pushes,
            next_attempt: Some(Instant::now()),
        })
    }

    /// The next message, or [`FanoutEvent::Subscribed`] when the subscription comes up. It waits
    /// as long as it takes, Valkey down included. It is cancel-safe: dropping it loses no
    /// message. `None` only once the connection is gone, which it is not while the fanout lives.
    pub async fn next(&mut self) -> Option<FanoutEvent> {
        loop {
            let push = match self.next_attempt {
                None => self.pushes.recv().await,
                Some(at) if Instant::now() >= at => {
                    self.subscribe().await;
                    continue;
                }
                Some(at) => match tokio::time::timeout_at(at, self.pushes.recv()).await {
                    Ok(push) => push,
                    Err(_) => continue,
                },
            };
            if let Some(event) = self.event_of(push?) {
                return Some(event);
            }
        }
    }

    /// Sends the subscription, within the command's limit. Its confirmations arrive among the
    /// pushes, which say when it is up.
    async fn subscribe(&mut self) {
        let channels = [TICKS_CHANNEL, TRENDS_CHANNEL, USER_CHANNEL];
        let sent = tokio::time::timeout(COMMAND_LIMIT, self.subscription.subscribe(&channels));
        self.next_attempt = match sent.await {
            Ok(Ok(())) => Some(Instant::now() + RESUBSCRIBE_AFTER),
            Ok(Err(error)) => {
                let error = ValkeyError::from(error);
                tracing::warn!(error = %error, cause = ?source_of(&error), "subscribing to the realtime channels failed");
                Some(Instant::now() + RESUBSCRIBE_AFTER)
            }
            // Still waiting for a connection, which redis-rs goes on trying: wait on.
            Err(_) => Some(Instant::now()),
        };
    }

    /// What `push` tells the node, if anything.
    fn event_of(&mut self, push: PushInfo) -> Option<FanoutEvent> {
        match push.kind {
            PushKind::Message => message_of(&push.data),
            PushKind::Subscribe if self.next_attempt.is_some() => {
                self.next_attempt = None;
                tracing::info!("subscribed to the realtime channels");
                Some(FanoutEvent::Subscribed)
            }
            PushKind::Disconnection => {
                if self.next_attempt.is_none() {
                    tracing::warn!("the subscription to the realtime channels dropped");
                }
                self.next_attempt = Some(Instant::now() + RESUBSCRIBE_AFTER);
                None
            }
            _ => None,
        }
    }
}

/// The text of the error behind `error`, for a log line.
fn source_of(error: &ValkeyError) -> Option<String> {
    std::error::Error::source(error).map(ToString::to_string)
}

/// The message of a `message` push, `[channel, payload]`, read; `None`, with a warning, when it
/// cannot be.
fn message_of(data: &[Value]) -> Option<FanoutEvent> {
    let [Value::BulkString(channel), Value::BulkString(payload)] = data else {
        tracing::warn!("a message of the realtime channels has an unknown shape");
        return None;
    };
    let event = match channel.as_slice() {
        channel if channel == TICKS_CHANNEL.as_bytes() => tick_of(payload).map(FanoutEvent::Tick),
        channel if channel == TRENDS_CHANNEL.as_bytes() => {
            trend_of(payload).map(FanoutEvent::Trend)
        }
        channel if channel == USER_CHANNEL.as_bytes() => user_event_of(payload),
        _ => None,
    };
    if event.is_none() {
        // Never the payload: a log line holds no data of a user.
        let channel = String::from_utf8_lossy(channel);
        tracing::warn!(%channel, "a message of the realtime channels could not be read");
    }
    event
}

/// A tick, as [`Valkey::publish_tick`](crate::Valkey::publish_tick) writes it:
/// `{"symbol": …, "ts": <milliseconds>, "data": …}`.
fn tick_of(payload: &[u8]) -> Option<Tick> {
    let Json::Object(mut fields) = serde_json::from_slice(payload).ok()? else {
        return None;
    };
    let Json::String(symbol) = fields.remove("symbol")? else {
        return None;
    };
    Some(Tick {
        symbol,
        at: time_of(fields.remove("ts")?.as_i64()?)?,
        data: fields.remove("data")?,
    })
}

/// A change of the trends, as [`Valkey::publish_trend`](crate::Valkey::publish_trend) writes
/// it: `{"ts": <milliseconds>, "data": …}`.
fn trend_of(payload: &[u8]) -> Option<Trend> {
    let Json::Object(mut fields) = serde_json::from_slice(payload).ok()? else {
        return None;
    };
    Some(Trend {
        at: time_of(fields.remove("ts")?.as_i64()?)?,
        data: fields.remove("data")?,
    })
}

/// A user's new event, as the append script announces it: `<user id> <event id>`.
fn user_event_of(payload: &[u8]) -> Option<FanoutEvent> {
    let (user, id) = std::str::from_utf8(payload).ok()?.split_once(' ')?;
    Some(FanoutEvent::UserEvent {
        user: UserId::parse(user).ok()?,
        id: id.parse().ok()?,
    })
}

/// Publishes `tick` on `barras:rt:ticks`, through `commands`.
pub(crate) async fn publish_tick(commands: &Commands, tick: &Tick) -> Result<(), ValkeyError> {
    let payload = json!({ "symbol": tick.symbol, "ts": ms_of(tick.at), "data": tick.data });
    publish(commands, TICKS_CHANNEL, &payload).await
}

/// Publishes `trend` on `barras:rt:trends`, through `commands`.
pub(crate) async fn publish_trend(commands: &Commands, trend: &Trend) -> Result<(), ValkeyError> {
    let payload = json!({ "ts": ms_of(trend.at), "data": trend.data });
    publish(commands, TRENDS_CHANNEL, &payload).await
}

async fn publish(commands: &Commands, channel: &str, payload: &Json) -> Result<(), ValkeyError> {
    let mut command = redis::cmd("PUBLISH");
    command.arg(channel).arg(payload.to_string());
    // How many subscribers received it, which says nothing a producer acts on.
    commands.query::<i64>(&command).await.map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bulk(text: &str) -> Value {
        Value::BulkString(text.as_bytes().to_vec())
    }

    fn message(channel: &str, payload: &str) -> Option<FanoutEvent> {
        message_of(&[bulk(channel), bulk(payload)])
    }

    fn at(ms: i64) -> OffsetDateTime {
        time_of(ms).unwrap()
    }

    #[test]
    fn a_tick_is_read_as_it_is_published() {
        assert_eq!(
            message(
                "barras:rt:ticks",
                r#"{"symbol":"BTC-COP","ts":1795887455087,"data":{"price":"412000000.5"}}"#
            ),
            Some(FanoutEvent::Tick(Tick {
                symbol: "BTC-COP".to_owned(),
                at: at(1_795_887_455_087),
                data: json!({ "price": "412000000.5" }),
            }))
        );
    }

    #[test]
    fn a_trend_is_read_as_it_is_published() {
        assert_eq!(
            message("barras:rt:trends", r#"{"ts":-5,"data":[1,2]}"#),
            Some(FanoutEvent::Trend(Trend {
                at: at(-5),
                data: json!([1, 2]),
            }))
        );
    }

    #[test]
    fn a_user_s_new_event_is_read_as_the_append_announces_it() {
        let user = UserId::generate();

        assert_eq!(
            message("barras:rt:user", &format!("{user} 1795887455087-2")),
            Some(FanoutEvent::UserEvent {
                user,
                id: EventId::new(1_795_887_455_087, 2),
            })
        );
    }

    #[test]
    fn a_message_that_cannot_be_read_is_skipped() {
        let user = UserId::generate();
        for (channel, payload) in [
            ("barras:rt:ticks", "not json"),
            ("barras:rt:ticks", "[1]"),
            ("barras:rt:ticks", r#"{"ts":1,"data":{}}"#),
            ("barras:rt:ticks", r#"{"symbol":7,"ts":1,"data":{}}"#),
            ("barras:rt:ticks", r#"{"symbol":"A","ts":"1","data":{}}"#),
            ("barras:rt:ticks", r#"{"symbol":"A","ts":1}"#),
            (
                "barras:rt:ticks",
                r#"{"symbol":"A","ts":9223372036854775807,"data":{}}"#,
            ),
            ("barras:rt:trends", "{"),
            ("barras:rt:trends", "null"),
            ("barras:rt:trends", r#"{"data":{}}"#),
            ("barras:rt:trends", r#"{"ts":1}"#),
            ("barras:rt:user", "no-space"),
            ("barras:rt:user", "not-a-user 1-0"),
            ("barras:rt:user", &format!("{user} not-an-id")),
            ("barras:rt:other", "{}"),
        ] {
            assert_eq!(message(channel, payload), None, "{channel} {payload}");
        }
        assert_eq!(message_of(&[bulk("barras:rt:ticks")]), None);
        assert_eq!(message_of(&[Value::Int(1), bulk("{}")]), None);
        assert_eq!(
            message_of(&[bulk("barras:rt:user"), Value::BulkString(vec![0xff, b' '])]),
            None
        );
    }
}
