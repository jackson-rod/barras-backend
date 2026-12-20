//! Fakes of the gateway's ports, and the gateway built on them.

use std::collections::HashMap;
use std::net::IpAddr;
use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use barras_kernel::{Entitlements, FixedClock, FixedTokens, Principal, Role, SessionId, UserId};
use prometheus::{Registry, TextEncoder};
use thiserror::Error;
use time::OffsetDateTime;
use tokio::sync::mpsc::error::SendError;
use tokio::sync::{Semaphore, mpsc};

use crate::gateway::{Gateway, Ports};
use crate::ports::{
    ConnectDecision, ConnectLimiter, EventFeed, EventHistory, EventId, FeedEvent, PortError,
    Quotes, Replay, ReplayStart, StoredEvent, Tick, UserEvent,
};
use crate::session::{Limits, Timings};

/// A token of Alice, which expires at [`ALICE_EXPIRES_IN`] from [`now`].
pub(crate) const ALICE: &str = "token-of-alice";
/// A later token of Alice, which expires at [`ALICE_LATER_EXPIRES_IN`] from [`now`].
pub(crate) const ALICE_LATER: &str = "later-token-of-alice";
/// A token of Bob, another user.
pub(crate) const BOB: &str = "token-of-bob";
/// A token of Alice that has already expired.
pub(crate) const ALICE_EXPIRED: &str = "expired-token-of-alice";

/// The session every token of Alice names: a refresh keeps it.
const ALICE_SESSION: &str = "0193a5b8-7c2e-7d4f-8a1b-000000000001";
/// The session Bob's token names.
const BOB_SESSION: &str = "0193a5b8-7c2e-7d4f-8a1b-000000000002";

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
            .with(
                ALICE,
                principal(self.alice, ALICE_SESSION, after(alice_expires_in)),
            )
            .with(
                ALICE_LATER,
                principal(self.alice, ALICE_SESSION, after(ALICE_LATER_EXPIRES_IN)),
            )
            .with(
                BOB,
                principal(self.bob, BOB_SESSION, after(ALICE_LATER_EXPIRES_IN)),
            )
            .with(
                ALICE_EXPIRED,
                principal(self.alice, ALICE_SESSION, now() - time::Duration::SECOND),
            )
    }
}

fn principal(user_id: UserId, session: &str, expires_at: OffsetDateTime) -> Principal {
    Principal {
        user_id,
        session_id: SessionId::parse(session).unwrap(),
        role: Role::Trader,
        entitlements: Entitlements::lite(),
        expires_at,
        signed_in_at: None,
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

/// A limiter that answers as told, and remembers whom it was asked about. It can hold each
/// answer until the test lets it go.
pub(crate) struct FakeLimiter {
    answer: Mutex<LimiterAnswer>,
    asked: Mutex<Vec<IpAddr>>,
    held: Mutex<Option<Arc<Semaphore>>>,
}

impl FakeLimiter {
    pub(crate) fn new(answer: LimiterAnswer) -> Arc<Self> {
        Arc::new(Self {
            answer: Mutex::new(answer),
            asked: Mutex::new(Vec::new()),
            held: Mutex::new(None),
        })
    }

    /// Makes every answer from now on wait for [`release`](Self::release).
    pub(crate) fn hold(&self) {
        *self.held.lock().unwrap() = Some(Arc::new(Semaphore::new(0)));
    }

    /// Lets one held answer go.
    pub(crate) fn release(&self) {
        if let Some(held) = self.held.lock().unwrap().as_ref() {
            held.add_permits(1);
        }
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
        let held = self.held.lock().unwrap().clone();
        if let Some(held) = held {
            held.acquire().await.unwrap().forget();
        }
        let answer = *self.answer.lock().unwrap();
        match answer {
            LimiterAnswer::Allow => Ok(ConnectDecision::Allowed),
            LimiterAnswer::Limit(retry_after) => Ok(ConnectDecision::Limited { retry_after }),
            LimiterAnswer::Unavailable => Err(PortError::unavailable(NoAnswer)),
            LimiterAnswer::Failed => Err(PortError::failed(NoAnswer)),
        }
    }
}

/// A call the gateway made to the history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum HistoryCall {
    LastId(UserId),
    Replay {
        user: UserId,
        start: ReplayStart,
        max: usize,
    },
}

/// Each user's events, in a stream that behaves as the Valkey adapter's does (plan, appendix
/// A.2): ids in order, the oldest trimmed first, and a resync for a start older than the stream,
/// newer than its last, from a stream made again, missing from it, or without a stream. It can
/// fail, hold each replay until the test lets it go, and remembers every call.
pub(crate) struct FakeHistory {
    state: Mutex<HistoryState>,
    /// When set, a replay answers the history as it was when asked, once a permit lets it.
    held: Mutex<Option<Arc<Semaphore>>>,
}

#[derive(Default)]
struct HistoryState {
    streams: HashMap<UserId, Stream>,
    calls: Vec<HistoryCall>,
    /// When each call was made, in the order of `calls`.
    times: Vec<tokio::time::Instant>,
    failing: bool,
    /// The milliseconds of the last id made.
    ms: u64,
}

struct Stream {
    entries: Vec<StoredEvent>,
    /// How many entries the stream was ever given: above its length once trimmed.
    added: usize,
    last: EventId,
}

impl FakeHistory {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(HistoryState {
                ms: 1_800_000_000_000,
                ..HistoryState::default()
            }),
            held: Mutex::new(None),
        })
    }

    /// Appends an event of `kind` to `user`'s stream, making the stream when they have none;
    /// answers its id. No node is told: the test publishes the notification.
    pub(crate) fn append(&self, user: UserId, kind: &str) -> EventId {
        self.append_with(user, kind, serde_json::json!({ "what": kind }))
    }

    /// Appends an event of `kind` with `data`, as [`append`](Self::append) does.
    pub(crate) fn append_with(&self, user: UserId, kind: &str, data: serde_json::Value) -> EventId {
        let mut state = self.state.lock().unwrap();
        state.ms += 1;
        let id = EventId::new(state.ms, 0);
        let event = StoredEvent {
            id,
            event: UserEvent {
                kind: kind.to_owned(),
                at: now(),
                data,
            },
        };
        let stream = state.streams.entry(user).or_insert_with(|| Stream {
            entries: Vec::new(),
            added: 0,
            last: id,
        });
        stream.entries.push(event);
        stream.added += 1;
        stream.last = id;
        id
    }

    /// Keeps the last `kept` events of `user`'s stream, as `MAXLEN` trims it.
    pub(crate) fn trim(&self, user: UserId, kept: usize) {
        let mut state = self.state.lock().unwrap();
        let stream = state.streams.get_mut(&user).unwrap();
        let trimmed = stream.entries.len().saturating_sub(kept);
        stream.entries.drain(..trimmed);
    }

    /// Deletes `user`'s stream, as its expiry does.
    pub(crate) fn delete(&self, user: UserId) {
        self.state.lock().unwrap().streams.remove(&user);
    }

    pub(crate) fn fail(&self, failing: bool) {
        self.state.lock().unwrap().failing = failing;
    }

    /// Waits for a permit of [`release`](Self::release) while reads are held.
    async fn wait_if_held(&self) {
        let held = self.held.lock().unwrap().clone();
        if let Some(held) = held {
            held.acquire().await.unwrap().forget();
        }
    }

    /// Makes every read from now on, of a last id or a replay, wait for
    /// [`release`](Self::release): it answers the history as it was when asked.
    pub(crate) fn hold(&self) {
        *self.held.lock().unwrap() = Some(Arc::new(Semaphore::new(0)));
    }

    /// Lets one held read answer.
    pub(crate) fn release(&self) {
        if let Some(held) = self.held.lock().unwrap().as_ref() {
            held.add_permits(1);
        }
    }

    pub(crate) fn calls(&self) -> Vec<HistoryCall> {
        self.state.lock().unwrap().calls.clone()
    }

    /// The replays asked so far.
    pub(crate) fn replays(&self) -> Vec<HistoryCall> {
        self.calls()
            .into_iter()
            .filter(|call| matches!(call, HistoryCall::Replay { .. }))
            .collect()
    }

    /// When each replay of `user` was asked, in order.
    pub(crate) fn replay_times(&self, user: UserId) -> Vec<tokio::time::Instant> {
        let state = self.state.lock().unwrap();
        state
            .calls
            .iter()
            .zip(&state.times)
            .filter(|(call, _)| matches!(call, HistoryCall::Replay { user: of, .. } if *of == user))
            .map(|(_, at)| *at)
            .collect()
    }

    /// Waits until the gateway has made `count` calls, of either kind, a millisecond at a time,
    /// so that tokio's paused clock moves on to a hub that waits before it reads again.
    pub(crate) async fn calls_made(&self, count: usize) {
        for _ in 0..60_000 {
            if self.calls().len() >= count {
                return;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        panic!("the gateway did not make {count} calls: {:?}", self.calls());
    }

    /// Waits until `count` replays have been asked, as [`calls_made`](Self::calls_made) does.
    pub(crate) async fn replays_asked(&self, count: usize) {
        for _ in 0..60_000 {
            if self.replays().len() >= count {
                return;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        panic!(
            "the gateway did not ask {count} replays: {:?}",
            self.calls()
        );
    }
}

#[async_trait]
impl EventHistory for FakeHistory {
    async fn last_id(&self, user: UserId) -> Result<Option<EventId>, PortError> {
        let answer = {
            let mut state = self.state.lock().unwrap();
            state.calls.push(HistoryCall::LastId(user));
            state.times.push(tokio::time::Instant::now());
            if state.failing {
                return Err(PortError::unavailable(NoAnswer));
            }
            state.streams.get(&user).map(|stream| stream.last)
        };
        self.wait_if_held().await;
        Ok(answer)
    }

    async fn replay(
        &self,
        user: UserId,
        start: ReplayStart,
        max: NonZeroUsize,
    ) -> Result<Replay, PortError> {
        let answer = {
            let mut state = self.state.lock().unwrap();
            state.calls.push(HistoryCall::Replay {
                user,
                start,
                max: max.get(),
            });
            state.times.push(tokio::time::Instant::now());
            if state.failing {
                return Err(PortError::unavailable(NoAnswer));
            }
            replay_of(state.streams.get(&user), start, max.get())
        };
        self.wait_if_held().await;
        Ok(answer)
    }
}

/// What a replay of `stream` from `start` answers, as the Valkey adapter's script does.
fn replay_of(stream: Option<&Stream>, start: ReplayStart, max: usize) -> Replay {
    let Some(stream) = stream else {
        return match start {
            ReplayStart::First => Replay::Events {
                events: Vec::new(),
                last: None,
            },
            ReplayStart::After(_) => Replay::Resync { last: None },
        };
    };
    let last = Some(stream.last);
    let trimmed = stream.added > stream.entries.len();
    let from = match start {
        ReplayStart::First if trimmed => return Replay::Resync { last },
        ReplayStart::First => 0,
        ReplayStart::After(id) => {
            let first = stream.entries.first().map(|event| event.id);
            if id > stream.last || first.is_none_or(|first| id < first) {
                return Replay::Resync { last };
            }
            match stream.entries.iter().position(|event| event.id == id) {
                Some(at) => at + 1,
                None => return Replay::Resync { last },
            }
        }
    };
    let events = stream.entries[from..].iter().take(max).cloned().collect();
    Replay::Events { events, last }
}

/// The latest quotes of the instruments a test gives them, which can fail as told, and remember
/// each call.
pub(crate) struct FakeQuotes {
    known: Mutex<Vec<Tick>>,
    failing: Mutex<bool>,
    calls: Mutex<Vec<Vec<String>>>,
}

impl FakeQuotes {
    /// Quotes of no instrument.
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self {
            known: Mutex::new(Vec::new()),
            failing: Mutex::new(false),
            calls: Mutex::new(Vec::new()),
        })
    }

    /// Makes `tick` its instrument's latest quote.
    pub(crate) fn know(&self, tick: Tick) {
        let mut known = self.known.lock().unwrap();
        known.retain(|held| held.symbol != tick.symbol);
        known.push(tick);
    }

    /// Makes every call fail as Valkey being down does.
    pub(crate) fn fail(&self) {
        *self.failing.lock().unwrap() = true;
    }

    /// The symbols of each call, in order.
    pub(crate) fn calls(&self) -> Vec<Vec<String>> {
        self.calls.lock().unwrap().clone()
    }
}

#[async_trait]
impl Quotes for FakeQuotes {
    async fn quotes(&self, symbols: &[&str]) -> Result<Vec<Option<Tick>>, PortError> {
        let asked = symbols.iter().map(|symbol| (*symbol).to_owned()).collect();
        self.calls.lock().unwrap().push(asked);
        if *self.failing.lock().unwrap() {
            return Err(PortError::unavailable(NoAnswer));
        }
        let known = self.known.lock().unwrap();
        Ok(symbols
            .iter()
            .map(|symbol| known.iter().find(|tick| tick.symbol == *symbol).cloned())
            .collect())
    }
}

/// A tick of `symbol` at `price`, made at [`now`] and `after` later.
pub(crate) fn tick(symbol: &str, price: &str, after: Duration) -> Tick {
    Tick {
        symbol: symbol.to_owned(),
        at: now() + after,
        data: serde_json::json!({ "price": price }),
    }
}

/// A feed that yields what the test sends it, and ends once the test drops its sender.
pub(crate) struct FakeFeed {
    events: mpsc::UnboundedReceiver<FeedEvent>,
    /// How many times the gateway asked for an event: once more than the events it has read.
    asked: Arc<AtomicUsize>,
}

impl FakeFeed {
    /// The feed, as the gateway takes it, and the sender of its events.
    pub(crate) fn open() -> (Box<dyn EventFeed>, FeedSender) {
        let (sender, events) = mpsc::unbounded_channel();
        let asked = Arc::new(AtomicUsize::new(0));
        let feed = Self {
            events,
            asked: asked.clone(),
        };
        let sender = FeedSender {
            sender,
            sent: AtomicUsize::new(0),
            asked,
        };
        (Box::new(feed), sender)
    }
}

#[async_trait]
impl EventFeed for FakeFeed {
    async fn next(&mut self) -> Option<FeedEvent> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        self.events.recv().await
    }
}

/// The test's end of a [`FakeFeed`]: dropping it ends the feed.
pub(crate) struct FeedSender {
    sender: mpsc::UnboundedSender<FeedEvent>,
    sent: AtomicUsize,
    asked: Arc<AtomicUsize>,
}

impl FeedSender {
    pub(crate) fn send(&self, event: FeedEvent) -> Result<(), SendError<FeedEvent>> {
        self.sender.send(event)?;
        self.sent.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    /// Waits until the gateway has read every event sent so far, and dealt with each: it asks
    /// for the next one only then.
    pub(crate) async fn read(&self) {
        for _ in 0..10_000 {
            if self.asked.load(Ordering::SeqCst) > self.sent.load(Ordering::SeqCst) {
                return;
            }
            tokio::task::yield_now().await;
        }
        panic!("the gateway did not read the feed's events");
    }
}

/// A gateway on fakes: what each test can change about it.
pub(crate) struct Fixture {
    /// Where the gateway's metrics are recorded.
    pub(crate) registry: Registry,
    pub(crate) clock: Arc<FixedClock>,
    pub(crate) limiter: Arc<FakeLimiter>,
    pub(crate) quotes: Arc<FakeQuotes>,
    pub(crate) history: Arc<FakeHistory>,
    /// The users [`ALICE`] and [`BOB`] stand for.
    pub(crate) alice: UserId,
    pub(crate) bob: UserId,
    pub(crate) gateway: Gateway,
    /// Sends the feed's events; the feed has said `Subscribed` already.
    pub(crate) feed: FeedSender,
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

    /// A gateway with `timings` and `limits`, Alice's first token expiring in
    /// [`ALICE_EXPIRES_IN`], whose subscription is up.
    pub(crate) async fn with_limits(timings: Timings, limits: Limits) -> Self {
        let fixture = Self::built(timings, limits, ALICE_EXPIRES_IN);
        fixture.feed.send(FeedEvent::Subscribed).unwrap();
        fixture.subscribed().await;
        fixture
    }

    /// A gateway whose feed runs and has not said `Subscribed` yet.
    pub(crate) fn unsubscribed(timings: Timings, alice_expires_in: Duration) -> Self {
        Self::built(timings, Limits::SPEC, alice_expires_in)
    }

    fn built(timings: Timings, limits: Limits, alice_expires_in: Duration) -> Self {
        let users = Users::new();
        let clock = Arc::new(FixedClock::new(now()));
        let limiter = FakeLimiter::new(LimiterAnswer::Allow);
        let quotes = FakeQuotes::new();
        let history = FakeHistory::new();
        let ports = Ports {
            verifier: Arc::new(users.verifier(alice_expires_in)),
            clock: clock.clone(),
            history: history.clone(),
            quotes: quotes.clone(),
            limiter: limiter.clone(),
        };
        let registry = Registry::new();
        let gateway = Gateway::with_settings(ports, timings, limits, &registry).unwrap();
        let (feed, sender) = FakeFeed::open();
        let running = gateway.clone();
        tokio::spawn(async move { running.run_feed(feed).await });
        Self {
            registry,
            clock,
            limiter,
            quotes,
            history,
            alice: users.alice,
            bob: users.bob,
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

    /// How many events of `kind` the metrics count as sent.
    pub(crate) fn sent(&self, kind: &str) -> u64 {
        let series = format!(r#"realtime_events_sent_total{{type="{kind}"}}"#);
        self.sample(&series).parse().unwrap()
    }

    /// How many ticks the metrics count as superseded before a connection was sent them.
    pub(crate) fn ticks_dropped(&self) -> u64 {
        self.sample("realtime_ticks_dropped_total").parse().unwrap()
    }

    /// Hands `event` to the gateway's feed, and waits until the gateway has dealt with it.
    pub(crate) async fn publish(&self, event: FeedEvent) {
        self.feed.send(event).unwrap();
        self.feed.read().await;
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
