//! Fakes of the gateway's ports, and the gateway built on them.

use std::net::IpAddr;
use std::num::NonZeroUsize;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use barras_kernel::{Entitlements, FixedClock, FixedTokens, Principal, Role, UserId};
use prometheus::{Registry, TextEncoder};
use thiserror::Error;
use time::OffsetDateTime;
use tokio::sync::mpsc;

use crate::gateway::{Gateway, Ports};
use crate::ports::{
    ConnectDecision, ConnectLimiter, EventFeed, EventHistory, EventId, FeedEvent, PortError,
    Quotes, Replay, ReplayStart, Tick,
};
use crate::session::Timings;

/// A token of Alice, which expires at [`ALICE_EXPIRES_IN`] from [`now`].
pub(crate) const ALICE: &str = "token-of-alice";
/// A later token of Alice, which expires at [`ALICE_LATER_EXPIRES_IN`] from [`now`].
pub(crate) const ALICE_LATER: &str = "later-token-of-alice";
/// A token of Bob, another user.
pub(crate) const BOB: &str = "token-of-bob";
/// A token of Alice that has already expired.
pub(crate) const ALICE_EXPIRED: &str = "expired-token-of-alice";

pub(crate) const ALICE_EXPIRES_IN: Duration = Duration::from_secs(15 * 60);
pub(crate) const ALICE_LATER_EXPIRES_IN: Duration = Duration::from_secs(30 * 60);

/// What the wall clock of the tests reads, unless a test moves it.
pub(crate) fn now() -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap()
}

/// `now` and `left` later.
pub(crate) fn after(left: Duration) -> OffsetDateTime {
    now() + left
}

/// The users of the tests, and the tokens a verifier knows them by.
pub(crate) struct Users {
    pub(crate) alice: UserId,
    pub(crate) bob: UserId,
}

impl Users {
    pub(crate) fn new() -> Self {
        Self {
            alice: UserId::generate(),
            bob: UserId::generate(),
        }
    }

    /// A verifier that knows [`ALICE`], [`ALICE_LATER`], [`BOB`] and [`ALICE_EXPIRED`], Alice's
    /// first token expiring at `alice_expires_in` from [`now`].
    pub(crate) fn verifier(&self, alice_expires_in: Duration) -> FixedTokens {
        FixedTokens::new()
            .with(ALICE, principal(self.alice, after(alice_expires_in)))
            .with(
                ALICE_LATER,
                principal(self.alice, after(ALICE_LATER_EXPIRES_IN)),
            )
            .with(BOB, principal(self.bob, after(ALICE_LATER_EXPIRES_IN)))
            .with(
                ALICE_EXPIRED,
                principal(self.alice, now() - time::Duration::SECOND),
            )
    }
}

fn principal(user_id: UserId, expires_at: OffsetDateTime) -> Principal {
    Principal {
        user_id,
        role: Role::Trader,
        entitlements: Entitlements::lite(),
        expires_at,
    }
}

/// Why a fake port fails.
#[derive(Debug, Error)]
#[error("no answer within 1 second")]
pub(crate) struct NoAnswer;

/// What a [`FakeLimiter`] answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LimiterAnswer {
    Allow,
    Limit(Duration),
    Unavailable,
    Failed,
}

/// A limiter that answers as told, and remembers whom it was asked about.
pub(crate) struct FakeLimiter {
    answer: Mutex<LimiterAnswer>,
    asked: Mutex<Vec<IpAddr>>,
}

impl FakeLimiter {
    pub(crate) fn new(answer: LimiterAnswer) -> Arc<Self> {
        Arc::new(Self {
            answer: Mutex::new(answer),
            asked: Mutex::new(Vec::new()),
        })
    }

    pub(crate) fn answer(&self, answer: LimiterAnswer) {
        *self.answer.lock().unwrap() = answer;
    }

    pub(crate) fn asked(&self) -> Vec<IpAddr> {
        self.asked.lock().unwrap().clone()
    }
}

#[async_trait]
impl ConnectLimiter for FakeLimiter {
    async fn check(&self, peer: IpAddr) -> Result<ConnectDecision, PortError> {
        self.asked.lock().unwrap().push(peer);
        let answer = *self.answer.lock().unwrap();
        match answer {
            LimiterAnswer::Allow => Ok(ConnectDecision::Allowed),
            LimiterAnswer::Limit(retry_after) => Ok(ConnectDecision::Limited { retry_after }),
            LimiterAnswer::Unavailable => Err(PortError::unavailable(NoAnswer)),
            LimiterAnswer::Failed => Err(PortError::failed(NoAnswer)),
        }
    }
}

/// A history that holds nothing.
pub(crate) struct EmptyHistory;

#[async_trait]
impl EventHistory for EmptyHistory {
    async fn last_id(&self, _user: UserId) -> Result<Option<EventId>, PortError> {
        Ok(None)
    }

    async fn replay(
        &self,
        _user: UserId,
        _start: ReplayStart,
        _max: NonZeroUsize,
    ) -> Result<Replay, PortError> {
        Ok(Replay::Events {
            events: Vec::new(),
            last: None,
        })
    }
}

/// Quotes of no instrument.
pub(crate) struct NoQuotes;

#[async_trait]
impl Quotes for NoQuotes {
    async fn quotes(&self, symbols: &[&str]) -> Result<Vec<Option<Tick>>, PortError> {
        Ok(vec![None; symbols.len()])
    }
}

/// A feed that yields what the test sends it, and ends once the test drops its sender.
pub(crate) struct FakeFeed {
    events: mpsc::UnboundedReceiver<FeedEvent>,
}

impl FakeFeed {
    /// The feed, as the gateway takes it, and the sender of its events.
    pub(crate) fn open() -> (Box<dyn EventFeed>, mpsc::UnboundedSender<FeedEvent>) {
        let (sender, events) = mpsc::unbounded_channel();
        (Box::new(Self { events }), sender)
    }
}

#[async_trait]
impl EventFeed for FakeFeed {
    async fn next(&mut self) -> Option<FeedEvent> {
        self.events.recv().await
    }
}

/// A gateway on fakes: what each test can change about it.
pub(crate) struct Fixture {
    /// Where the gateway's metrics are recorded.
    pub(crate) registry: Registry,
    pub(crate) clock: Arc<FixedClock>,
    pub(crate) limiter: Arc<FakeLimiter>,
    pub(crate) gateway: Gateway,
    /// Sends the feed's events; the feed has said `Subscribed` already.
    pub(crate) feed: mpsc::UnboundedSender<FeedEvent>,
}

impl Fixture {
    /// A gateway with the spec's times, whose limiter allows every connection, Alice's first
    /// token expiring in [`ALICE_EXPIRES_IN`], and whose subscription is up.
    pub(crate) async fn new() -> Self {
        Self::with(Timings::SPEC, ALICE_EXPIRES_IN).await
    }

    /// A gateway with `timings`, Alice's first token expiring in `alice_expires_in`, whose
    /// subscription is up.
    pub(crate) async fn with(timings: Timings, alice_expires_in: Duration) -> Self {
        let fixture = Self::unsubscribed(timings, alice_expires_in);
        fixture.feed.send(FeedEvent::Subscribed).unwrap();
        fixture.subscribed().await;
        fixture
    }

    /// A gateway whose feed runs and has not said `Subscribed` yet.
    pub(crate) fn unsubscribed(timings: Timings, alice_expires_in: Duration) -> Self {
        let users = Users::new();
        let clock = Arc::new(FixedClock::new(now()));
        let limiter = FakeLimiter::new(LimiterAnswer::Allow);
        let ports = Ports {
            verifier: Arc::new(users.verifier(alice_expires_in)),
            clock: clock.clone(),
            history: Arc::new(EmptyHistory),
            quotes: Arc::new(NoQuotes),
            limiter: limiter.clone(),
        };
        let registry = Registry::new();
        let gateway = Gateway::with_timings(ports, timings, &registry).unwrap();
        let (feed, sender) = FakeFeed::open();
        let running = gateway.clone();
        tokio::spawn(async move { running.run_feed(feed).await });
        Self {
            registry,
            clock,
            limiter,
            gateway,
            feed: sender,
        }
    }

    /// How many sessions the metrics count as open.
    pub(crate) fn open_sessions(&self) -> i64 {
        self.sample("realtime_connections_open").parse().unwrap()
    }

    /// How many sessions the metrics count as ended with `code`: a close code, `client` or
    /// `lost`.
    pub(crate) fn closes(&self, code: &str) -> u64 {
        let series = format!(r#"realtime_closes_total{{code="{code}"}}"#);
        self.sample(&series).parse().unwrap()
    }

    /// The value of the sample `series`, as the text format writes it.
    fn sample(&self, series: &str) -> String {
        let text = TextEncoder::new()
            .encode_to_string(&self.registry.gather())
            .unwrap();
        text.lines()
            .find_map(|line| line.strip_prefix(series)?.strip_prefix(' '))
            .unwrap_or_else(|| panic!("no sample {series} in:\n{text}"))
            .to_owned()
    }

    /// Waits until the gateway's subscription is up.
    pub(crate) async fn subscribed(&self) {
        let mut subscribed = self.gateway.shared().subscribed.subscribe();
        subscribed.wait_for(|up| *up).await.unwrap();
    }
}
