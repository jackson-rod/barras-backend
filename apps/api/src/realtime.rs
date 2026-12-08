//! The realtime gateway's ports, bridged to the Valkey adapter (BAR-5 spec §4, §4.5): adapters do
//! not depend on each other, so the composition root hands each call of a port to the adapter,
//! one for one, and the adapter's answer back in the gateway's terms; and the gateway's
//! description, in the HTTP adapter's. Without Valkey, as in the app built for the OpenAPI
//! document, which serves nothing, the gateway gets ports that answer what they reach is
//! unavailable, and no subscription.

use std::error::Error;
use std::net::IpAddr;
use std::num::{NonZeroU32, NonZeroUsize};
use std::sync::Arc;

use async_trait::async_trait;
use barras_adapter_http::{CloseCode, RealtimeChannel, RealtimeDescription};
use barras_adapter_realtime as gateway;
use barras_adapter_redis as valkey;
use barras_kernel::{AccessTokenVerifier, SystemClock, UserId};

/// The rate limiter's scope for the upgrades: its own, so that no other limit shares its counts.
const CONNECT_SCOPE: &str = "connect";

/// The most websockets one address opens: 30 in each window of a minute (spec §6.1).
const CONNECT_LIMIT: valkey::Limit = valkey::Limit {
    requests: match NonZeroU32::new(30) {
        Some(requests) => requests,
        None => NonZeroU32::MIN,
    },
    seconds: match NonZeroU32::new(60) {
        Some(seconds) => seconds,
        None => NonZeroU32::MIN,
    },
};

/// What the realtime gateway runs on: its ports, and the node's subscription, which the gateway
/// reads while the app serves.
pub(crate) struct Realtime {
    pub(crate) ports: gateway::Ports,
    /// None without Valkey.
    pub(crate) feed: Option<Box<dyn gateway::EventFeed>>,
}

impl Realtime {
    /// The gateway's ports on `valkey`, with `verifier` and the system clock: each user's
    /// history, the latest quotes, the limit on connections in a scope of its own, and the
    /// node's subscription, on a connection of its own. Nothing connects until it is used.
    pub(crate) fn on(
        valkey: &valkey::Valkey,
        verifier: Arc<dyn AccessTokenVerifier>,
    ) -> Result<Self, Box<dyn Error + Send + Sync>> {
        let limiter = valkey.rate_limiter(CONNECT_SCOPE, CONNECT_LIMIT)?;
        let feed = valkey.fanout()?;
        Ok(Self {
            ports: gateway::Ports {
                verifier,
                clock: Arc::new(SystemClock),
                history: Arc::new(History(valkey.event_log())),
                quotes: Arc::new(LatestQuotes(valkey.latest_values())),
                limiter: Arc::new(ConnectLimit(limiter)),
            },
            feed: Some(Box::new(Feed(feed))),
        })
    }

    /// The gateway's ports without Valkey, with `verifier` and the system clock: the others answer
    /// that what they reach is unavailable, and there is no subscription, so a socket would be
    /// closed with 1013 at once (plan, refinement 3).
    pub(crate) fn without_valkey(verifier: Arc<dyn AccessTokenVerifier>) -> Self {
        let none = Arc::new(NoValkey);
        Self {
            ports: gateway::Ports {
                verifier,
                clock: Arc::new(SystemClock),
                history: none.clone(),
                quotes: none.clone(),
                limiter: none,
            },
            feed: None,
        }
    }
}

/// The gateway's description, field by field in the HTTP adapter's terms, for `x-realtime`.
pub(crate) fn description() -> RealtimeDescription {
    let described = gateway::description();
    RealtimeDescription {
        path: described.path,
        channels: described
            .channels
            .into_iter()
            .map(|channel| RealtimeChannel {
                name: channel.name,
                events: channel.events,
            })
            .collect(),
        client_frames: described.client_frames,
        close_codes: described
            .close_codes
            .into_iter()
            .map(|close| CloseCode {
                code: close.code,
                meaning: close.meaning,
            })
            .collect(),
        error_codes: described.error_codes,
    }
}

/// The node's subscription: the adapter's fanout, each of its events the gateway's, and no other.
/// Each `Subscribed` replays every connection, so the bridge adds none; a `Dropped` refuses new
/// connections until the next.
struct Feed(valkey::Fanout);

#[async_trait]
impl gateway::EventFeed for Feed {
    // The fanout loses no message when its future is dropped, and neither does this one.
    async fn next(&mut self) -> Option<gateway::FeedEvent> {
        self.0.next().await.map(feed_event)
    }
}

/// Each user's history: the adapter's event log.
struct History(valkey::EventLog);

#[async_trait]
impl gateway::EventHistory for History {
    async fn last_id(&self, user: UserId) -> Result<Option<gateway::EventId>, gateway::PortError> {
        let last = self.0.last_id(user).await.map_err(port_error)?;
        Ok(last.map(event_id))
    }

    async fn replay(
        &self,
        user: UserId,
        start: gateway::ReplayStart,
        max: NonZeroUsize,
    ) -> Result<gateway::Replay, gateway::PortError> {
        let start = match start {
            gateway::ReplayStart::First => valkey::ReplayStart::First,
            gateway::ReplayStart::After(id) => valkey::ReplayStart::After(valkey_id(id)),
        };
        let replay = self.0.replay(user, start, max).await.map_err(port_error)?;
        Ok(replay_of(replay))
    }
}

/// The latest quotes: the adapter's cache, read in one call.
struct LatestQuotes(valkey::LatestValues);

#[async_trait]
impl gateway::Quotes for LatestQuotes {
    async fn quotes(
        &self,
        symbols: &[&str],
    ) -> Result<Vec<Option<gateway::Tick>>, gateway::PortError> {
        let quotes = self.0.quotes(symbols).await.map_err(port_error)?;
        Ok(quotes.into_iter().map(|quote| quote.map(tick_of)).collect())
    }
}

/// The limit on the connections an address opens: the adapter's rate limiter, keyed by the
/// peer's address.
struct ConnectLimit(valkey::RateLimiter);

#[async_trait]
impl gateway::ConnectLimiter for ConnectLimit {
    async fn check(&self, peer: IpAddr) -> Result<gateway::ConnectDecision, gateway::PortError> {
        let decision = self.0.check(&valkey::RateKey::peer(peer)).await;
        decision.map(decision_of).map_err(port_error)
    }
}

/// The ports of a gateway without Valkey: each answers that what it reaches is unavailable.
struct NoValkey;

#[async_trait]
impl gateway::EventHistory for NoValkey {
    async fn last_id(&self, _: UserId) -> Result<Option<gateway::EventId>, gateway::PortError> {
        Err(no_valkey())
    }

    async fn replay(
        &self,
        _: UserId,
        _: gateway::ReplayStart,
        _: NonZeroUsize,
    ) -> Result<gateway::Replay, gateway::PortError> {
        Err(no_valkey())
    }
}

#[async_trait]
impl gateway::Quotes for NoValkey {
    async fn quotes(&self, _: &[&str]) -> Result<Vec<Option<gateway::Tick>>, gateway::PortError> {
        Err(no_valkey())
    }
}

#[async_trait]
impl gateway::ConnectLimiter for NoValkey {
    async fn check(&self, _: IpAddr) -> Result<gateway::ConnectDecision, gateway::PortError> {
        Err(no_valkey())
    }
}

/// What a port of [`NoValkey`] answers.
fn no_valkey() -> gateway::PortError {
    gateway::PortError::unavailable("the app was built without Valkey")
}

/// The codes with which Valkey refuses a command for a while, as an outage does: it is loading
/// its data at start (`LOADING`), running a script that is taking long (`BUSY`), or a replica
/// that takes no write, as during a failover (`READONLY`).
const PASSING_REFUSALS: [&str; 3] = ["LOADING", "BUSY", "READONLY"];

/// The gateway's error for `error`: Valkey not answering in time, not reached, or refusing with
/// one of [`PASSING_REFUSALS`] is unavailable, and passes; anything else is a failure. The
/// adapter's error, which quotes no value, is its source.
fn port_error(error: valkey::ValkeyError) -> gateway::PortError {
    let unavailable = match &error {
        valkey::ValkeyError::NoAnswerInTime | valkey::ValkeyError::ConnectionFailed(_) => true,
        valkey::ValkeyError::Refused(cause) => cause
            .code()
            .is_some_and(|code| PASSING_REFUSALS.contains(&code)),
        valkey::ValkeyError::Unreadable(_) | valkey::ValkeyError::ClientFailed(_) => false,
    };
    if unavailable {
        gateway::PortError::unavailable(error)
    } else {
        gateway::PortError::failed(error)
    }
}

fn feed_event(event: valkey::FanoutEvent) -> gateway::FeedEvent {
    match event {
        valkey::FanoutEvent::Tick(tick) => gateway::FeedEvent::Tick(tick_of(tick)),
        valkey::FanoutEvent::Trend(trend) => gateway::FeedEvent::Trend(gateway::Trend {
            at: trend.at,
            data: trend.data,
        }),
        valkey::FanoutEvent::UserEvent { user, id } => gateway::FeedEvent::UserEvent {
            user,
            id: event_id(id),
        },
        valkey::FanoutEvent::Subscribed => gateway::FeedEvent::Subscribed,
        valkey::FanoutEvent::Dropped => gateway::FeedEvent::Dropped,
    }
}

/// A replay in the gateway's terms. Why a client must refetch is the adapter's to know: the
/// gateway answers every reason with the same `resync`.
fn replay_of(replay: valkey::Replay) -> gateway::Replay {
    match replay {
        valkey::Replay::Events { events, last } => gateway::Replay::Events {
            events: events.into_iter().map(stored_event_of).collect(),
            last: last.map(event_id),
        },
        valkey::Replay::Resync { last, .. } => gateway::Replay::Resync {
            last: last.map(event_id),
        },
    }
}

fn stored_event_of(stored: valkey::StoredEvent) -> gateway::StoredEvent {
    gateway::StoredEvent {
        id: event_id(stored.id),
        event: gateway::UserEvent {
            kind: stored.event.kind,
            at: stored.event.at,
            data: stored.event.data,
        },
    }
}

fn tick_of(tick: valkey::Tick) -> gateway::Tick {
    gateway::Tick {
        symbol: tick.symbol,
        at: tick.at,
        data: tick.data,
    }
}

fn decision_of(decision: valkey::RateDecision) -> gateway::ConnectDecision {
    match decision {
        valkey::RateDecision::Allowed => gateway::ConnectDecision::Allowed,
        valkey::RateDecision::Limited { retry_after } => {
            gateway::ConnectDecision::Limited { retry_after }
        }
    }
}

fn event_id(id: valkey::EventId) -> gateway::EventId {
    gateway::EventId::new(id.ms(), id.seq())
}

fn valkey_id(id: gateway::EventId) -> valkey::EventId {
    valkey::EventId::new(id.ms(), id.seq())
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;
    use std::time::Duration;

    use barras_bootstrap::with_sources;
    use barras_kernel::RefuseEveryToken;
    use serde_json::json;
    use time::OffsetDateTime;

    use super::*;

    fn at(seconds: i64) -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(1_800_000_000 + seconds).unwrap()
    }

    fn stored(ms: u64, kind: &str) -> valkey::StoredEvent {
        valkey::StoredEvent {
            id: valkey::EventId::new(ms, 0),
            event: valkey::UserEvent {
                kind: kind.to_owned(),
                at: at(1),
                data: json!({ "goalId": "goal-1" }),
            },
        }
    }

    #[test]
    fn each_event_of_the_fanout_is_the_same_event_of_the_feed() {
        let user = UserId::generate();
        let tick = valkey::Tick {
            symbol: "BTC-COP".to_owned(),
            at: at(0),
            data: json!({ "price": "412000000.00" }),
        };
        let trend = valkey::Trend {
            at: at(2),
            data: json!([{ "symbol": "ECOPETROL" }]),
        };

        let events = [
            valkey::FanoutEvent::Tick(tick),
            valkey::FanoutEvent::Trend(trend),
            valkey::FanoutEvent::UserEvent {
                user,
                id: valkey::EventId::new(u64::MAX, 7),
            },
            valkey::FanoutEvent::Subscribed,
            valkey::FanoutEvent::Dropped,
        ]
        .map(feed_event);

        assert_eq!(
            events,
            [
                gateway::FeedEvent::Tick(gateway::Tick {
                    symbol: "BTC-COP".to_owned(),
                    at: at(0),
                    data: json!({ "price": "412000000.00" }),
                }),
                gateway::FeedEvent::Trend(gateway::Trend {
                    at: at(2),
                    data: json!([{ "symbol": "ECOPETROL" }]),
                }),
                gateway::FeedEvent::UserEvent {
                    user,
                    id: gateway::EventId::new(u64::MAX, 7),
                },
                gateway::FeedEvent::Subscribed,
                gateway::FeedEvent::Dropped,
            ]
        );
    }

    #[test]
    fn the_history_refuses_the_types_the_gateway_sends_itself_and_no_other() {
        let mut refused = valkey::RESERVED_TYPES.to_vec();
        let mut sent = gateway::RESERVED_EVENT_TYPES.to_vec();
        refused.sort_unstable();
        sent.sort_unstable();

        assert_eq!(refused, sent);
    }

    #[test]
    fn a_replay_keeps_its_events_in_order_and_the_last_id() {
        let replay = valkey::Replay::Events {
            events: vec![stored(5, "goal.updated"), stored(9, "plan.changed")],
            last: Some(valkey::EventId::new(12, 3)),
        };

        let replay = replay_of(replay);

        let gateway::Replay::Events { events, last } = replay else {
            panic!("expected events, got {replay:?}");
        };
        assert_eq!(last, Some(gateway::EventId::new(12, 3)));
        let kinds: Vec<(gateway::EventId, &str)> = events
            .iter()
            .map(|stored| (stored.id, stored.event.kind.as_str()))
            .collect();
        assert_eq!(
            kinds,
            [
                (gateway::EventId::new(5, 0), "goal.updated"),
                (gateway::EventId::new(9, 0), "plan.changed"),
            ]
        );
        assert_eq!(events[0].event.at, at(1));
        assert_eq!(events[0].event.data, json!({ "goalId": "goal-1" }));
    }

    #[test]
    fn every_reason_to_refetch_is_a_resync_with_the_last_id() {
        for reason in [
            valkey::ResyncReason::OlderThanTheStream,
            valkey::ResyncReason::NewerThanItsLast,
            valkey::ResyncReason::Recreated,
            valkey::ResyncReason::NoStream,
            valkey::ResyncReason::NotInTheStream,
            valkey::ResyncReason::UnreadableEvent,
        ] {
            for last in [None, Some(valkey::EventId::new(3, 1))] {
                let replay = replay_of(valkey::Replay::Resync { reason, last });

                assert_eq!(
                    replay,
                    gateway::Replay::Resync {
                        last: last.map(event_id)
                    },
                    "{reason:?}"
                );
            }
        }
    }

    #[test]
    fn an_id_crosses_the_bridge_unchanged_both_ways() {
        for (ms, seq) in [(0, 0), (1_795_887_455_087, 3), (u64::MAX, u64::MAX)] {
            let id = valkey::EventId::new(ms, seq);

            assert_eq!(event_id(id), gateway::EventId::new(ms, seq));
            assert_eq!(valkey_id(event_id(id)), id);
        }
    }

    #[test]
    fn a_decision_of_the_limiter_is_the_same_decision_of_the_port() {
        let retry_after = Duration::from_millis(12_345);

        assert_eq!(
            decision_of(valkey::RateDecision::Allowed),
            gateway::ConnectDecision::Allowed
        );
        assert_eq!(
            decision_of(valkey::RateDecision::Limited { retry_after }),
            gateway::ConnectDecision::Limited { retry_after }
        );
    }

    #[test]
    fn valkey_not_answering_in_time_is_unavailable_and_keeps_the_adapters_error() {
        let error = port_error(valkey::ValkeyError::NoAnswerInTime);

        assert!(error.is_unavailable());
        let source = error.source().unwrap();
        assert_eq!(source.to_string(), "Valkey did not answer within 1 second");
    }

    #[test]
    fn valkey_loading_busy_or_read_only_is_unavailable_as_an_outage_is_and_keeps_its_code() {
        for code in ["LOADING", "BUSY", "READONLY"] {
            let error = port_error(valkey::ValkeyError::refused_with(code));

            assert!(error.is_unavailable(), "{code}");
            assert!(with_sources(&error).contains(code), "{code}");
        }
    }

    #[test]
    fn any_other_refusal_of_valkey_is_a_failure() {
        for code in ["NOPERM", "ERR", "WRONGTYPE", "NOSCRIPT"] {
            let error = port_error(valkey::ValkeyError::refused_with(code));

            assert!(!error.is_unavailable(), "{code}");
        }
    }

    #[tokio::test]
    async fn without_valkey_every_port_answers_that_it_is_unavailable() {
        let realtime = Realtime::without_valkey(Arc::new(RefuseEveryToken));
        let ports = &realtime.ports;
        let user = UserId::generate();
        let start = gateway::ReplayStart::After(gateway::EventId::new(1, 0));

        let answers = [
            ports.history.last_id(user).await.err(),
            ports
                .history
                .replay(user, start, NonZeroUsize::MIN)
                .await
                .err(),
            ports.quotes.quotes(&["BTC-COP"]).await.err(),
            ports
                .limiter
                .check(IpAddr::V4(Ipv4Addr::LOCALHOST))
                .await
                .err(),
        ];

        assert!(realtime.feed.is_none());
        for answer in answers {
            let error = answer.unwrap();
            assert!(error.is_unavailable(), "{error}");
            assert_eq!(
                error.source().unwrap().to_string(),
                "the app was built without Valkey"
            );
        }
    }

    #[test]
    fn the_description_is_the_gateways_field_by_field() {
        let described = gateway::description();

        let description = description();

        assert_eq!(description.path, described.path);
        let channels: Vec<(String, Vec<String>)> = description
            .channels
            .into_iter()
            .map(|channel| (channel.name, channel.events))
            .collect();
        let expected: Vec<(String, Vec<String>)> = described
            .channels
            .into_iter()
            .map(|channel| (channel.name, channel.events))
            .collect();
        assert_eq!(channels, expected);
        assert_eq!(description.client_frames, described.client_frames);
        let close_codes: Vec<(u16, String)> = description
            .close_codes
            .into_iter()
            .map(|close| (close.code, close.meaning))
            .collect();
        let expected: Vec<(u16, String)> = described
            .close_codes
            .into_iter()
            .map(|close| (close.code, close.meaning))
            .collect();
        assert_eq!(close_codes, expected);
        assert_eq!(description.error_codes, described.error_codes);
    }
}
