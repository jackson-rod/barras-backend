//! Each user's events on this node (spec §6.6): a hub for each user with a connection here,
//! which alone reads the user's history, one call at a time, and hands each of the user's
//! connections what it has not had, through a queue of 256 that its session drains.
//!
//! A connection joins its hub before anything is read for it, so that no event appended
//! meanwhile is missed (spec §15, risk 4). One with a `lastEventId` replays after it, a page at a
//! time, the next page read once its session has sent the last: a replay never fills the queue,
//! however much the client missed. One without starts at the history's last id, its baseline.
//! Then the connection is live: each notification makes the hub read once after where the live
//! connections stand, and hand what came to every one of them; a live connection whose queue is
//! full is dropped, and its session closes with 4008, though it counts among its user's
//! connections until the session ends, which may wait on a client that reads nothing. The live
//! connections share where they stand, so one that comes live past it is handed again events its
//! replay sent: its session drops every id at or below the last it sent. When the node's
//! subscription comes back, every live connection replays again from where it stood, since what
//! was published meanwhile never reached the node.

use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use axum::extract::ws::Utf8Bytes;
use barras_kernel::UserId;
use tokio::sync::{Notify, mpsc};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::events::{RESERVED_EVENT_TYPES, UserEventFrame, sendable};
use crate::pace::{Sampler, WARN_EVERY, backoff, up_to};
use crate::ports::{EventHistory, EventId, Replay, ReplayStart, StoredEvent};

/// How many deliveries wait for a session at most (spec §6.6).
pub(crate) const QUEUE: usize = 256;

/// The most events one read of the history asks for: a page and its end fit the queue.
pub(crate) const PAGE: NonZeroUsize = match NonZeroUsize::new(100) {
    Some(page) => page,
    None => NonZeroUsize::MIN,
};

/// How long a hub waits after a read that failed before it reads again: each failure in a row
/// doubles it, up to [`MOST_RETRY`], each wait drawn from the upper half of its step (ADR-0012).
const FIRST_RETRY: Duration = Duration::from_secs(1);
const MOST_RETRY: Duration = Duration::from_secs(30);

/// How far apart the hubs make their first read once the node subscribes again: every hub has
/// something to read then, and Valkey has just come back.
const RESUBSCRIBE_SPREAD: Duration = Duration::from_secs(1);

/// Where a connection stands in its user's history: after an id, or before the first event when
/// the user had no history.
pub(crate) type Position = Option<EventId>;

/// What a session's queue carries, in order.
#[derive(Debug)]
pub(crate) enum Delivery {
    /// An event of the user's history, its frame written once for all of the user's connections.
    Event { id: EventId, text: Utf8Bytes },
    /// Where a connection that joined without a `lastEventId` starts: the history's last id.
    Baseline(Position),
    /// The history no longer holds every event after where the connection stood: the client
    /// refetches what it shows, and the connection stands at the history's last id.
    Resync(Position),
    /// A page of the connection's replay ends here; the next is read once the session asks.
    More,
}

/// Where a joining connection starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum JoinStart {
    /// After the client's `lastEventId`.
    After(EventId),
    /// At the history's last id: the events from now on.
    Now,
}

/// The hubs of the users with a connection on this node.
pub(crate) struct UserEvents {
    hubs: Mutex<HashMap<UserId, Arc<Hub>>>,
    history: Arc<dyn EventHistory>,
    /// How many connections of one user the node takes at once.
    per_user: usize,
    /// Ends every hub when the node shuts down.
    shutdown: CancellationToken,
    next_member: AtomicU64,
    /// The warnings of reads that failed, which every hub meets at once while Valkey is down.
    read_failures: Sampler,
}

impl UserEvents {
    pub(crate) fn new(
        history: Arc<dyn EventHistory>,
        per_user: usize,
        shutdown: CancellationToken,
    ) -> Arc<Self> {
        Arc::new(Self {
            hubs: Mutex::new(HashMap::new()),
            history,
            per_user,
            shutdown,
            next_member: AtomicU64::new(0),
            read_failures: Sampler::new(WARN_EVERY),
        })
    }

    /// Joins a connection of `user`, starting at `start`, before anything is read for it: the
    /// session's end of its queue, and the membership, which leaves the hub once dropped. `None`
    /// when the user has as many connections on the node as it takes, each counted until its
    /// membership is dropped, even once the hub has dropped it for falling behind.
    pub(crate) fn join(
        self: &Arc<Self>,
        user: UserId,
        start: JoinStart,
    ) -> Option<(mpsc::Receiver<Delivery>, Membership)> {
        let mut hubs = self.lock();
        if hubs
            .get(&user)
            .is_some_and(|hub| hub.memberships() >= self.per_user)
        {
            return None;
        }
        let (sender, receiver) = mpsc::channel(QUEUE);
        let id = self.next_member.fetch_add(1, Ordering::Relaxed);
        let hub = hubs
            .entry(user)
            .or_insert_with(|| {
                let hub = Arc::new(Hub::new(user));
                let running = hub.clone();
                let users = self.clone();
                tokio::spawn(async move { running.run(&users).await });
                hub
            })
            .clone();
        // Under the registry's lock, so that no leave closes the hub meanwhile.
        hub.add(id, sender, start);
        drop(hubs);
        let membership = Membership {
            users: self.clone(),
            user,
            hub,
            id,
        };
        Some((receiver, membership))
    }

    /// Tells `user`'s hub, if the user has a connection here, that their history gave `id`.
    pub(crate) fn notify(&self, user: UserId, id: EventId) {
        let hub = self.lock().get(&user).cloned();
        if let Some(hub) = hub {
            hub.notify(id);
        }
    }

    /// Replays every connection from where it stands: the node's subscription came back, and
    /// what was published while it was down never reached the node (spec §6.6; plan,
    /// refinement 1).
    pub(crate) fn resubscribed(&self) {
        let hubs: Vec<Arc<Hub>> = self.lock().values().cloned().collect();
        for hub in hubs {
            hub.resubscribed();
        }
    }

    /// Takes member `id` out of `hub`, and closes the hub once it has no membership left.
    fn leave(&self, user: UserId, hub: &Arc<Hub>, id: u64) {
        let mut hubs = self.lock();
        if hub.leave(id) {
            if hubs.get(&user).is_some_and(|held| Arc::ptr_eq(held, hub)) {
                hubs.remove(&user);
            }
            hub.close();
        }
    }

    /// The hubs. A panic while they were held left the map whole, since each change is one
    /// step, so a poisoned lock is taken as it is.
    fn lock(&self) -> MutexGuard<'_, HashMap<UserId, Arc<Hub>>> {
        self.hubs.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A connection's place in its user's hub: dropping it leaves the hub.
pub(crate) struct Membership {
    users: Arc<UserEvents>,
    user: UserId,
    hub: Arc<Hub>,
    id: u64,
}

impl Membership {
    /// Asks for the next page of the connection's replay: its session sent the last.
    pub(crate) fn more(&self) {
        self.hub.ask_more(self.id);
    }
}

impl Drop for Membership {
    fn drop(&mut self) {
        self.users.leave(self.user, &self.hub, self.id);
    }
}

/// One user's hub.
struct Hub {
    user: UserId,
    state: Mutex<HubState>,
    /// Wakes the hub's task when there is something to read.
    wake: Notify,
}

#[derive(Default)]
struct HubState {
    members: HashMap<u64, Member>,
    /// The memberships alive: the members, and those the hub dropped for falling behind whose
    /// sessions have not ended yet. Each counts against the user's connections until its
    /// session ends.
    memberships: usize,
    /// Where the live members stand: they have been handed every event up to it, or stand at
    /// it. `None` while no member is live.
    cursor: Option<Position>,
    /// A notification came that the live members may not have been handed yet.
    behind: bool,
    /// No member is left: the hub's task ends.
    closed: bool,
    /// No read is made before this: after a read that failed, or once the node subscribes again.
    hold_until: Option<Instant>,
    /// The reads that failed in a row.
    failures: u32,
}

struct Member {
    queue: mpsc::Sender<Delivery>,
    stage: Stage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    /// Waits for its baseline, the history's last id.
    Joining,
    /// Replays from `from`; `asked` once its session wants the next page.
    Replaying { from: Position, asked: bool },
    /// Has been handed every event up to the hub's cursor.
    Live,
}

/// What the hub's task does next.
enum Next {
    Read(Read),
    Wait,
    WaitUntil(Instant),
    End,
}

/// One read of the history.
enum Read {
    /// The history's last id, the baseline of `member`.
    Baseline { member: u64 },
    /// The next page of `member`'s replay: from `from`, `max` events at most.
    Page {
        member: u64,
        from: Position,
        max: NonZeroUsize,
    },
    /// What came after where the live members stand.
    Live { from: Position },
}

impl Hub {
    fn new(user: UserId) -> Self {
        Self {
            user,
            state: Mutex::new(HubState::default()),
            wake: Notify::new(),
        }
    }

    /// Reads the history for the hub's members, one call at a time, until the hub closes or the
    /// node shuts down. A read that fails is made again after a backoff.
    async fn run(&self, users: &UserEvents) {
        let shutdown = &users.shutdown;
        loop {
            let read = match self.next() {
                Next::Read(read) => read,
                Next::Wait => {
                    tokio::select! {
                        biased;
                        () = shutdown.cancelled() => return,
                        () = self.wake.notified() => continue,
                    }
                }
                Next::WaitUntil(until) => {
                    tokio::select! {
                        biased;
                        () = shutdown.cancelled() => return,
                        () = self.wake.notified() => continue,
                        () = tokio::time::sleep_until(until) => continue,
                    }
                }
                Next::End => return,
            };
            tokio::select! {
                biased;
                () = shutdown.cancelled() => return,
                () = self.read(users, read) => {}
            }
        }
    }

    /// Makes `read`, and hands its answer to the members; when the history gives none, holds
    /// the hub's next read back.
    async fn read(&self, users: &UserEvents, read: Read) {
        let history = users.history.as_ref();
        let user = self.user;
        let (error, message) = match read {
            Read::Baseline { member } => match history.last_id(user).await {
                Ok(last) => {
                    let mut state = self.lock();
                    state.failures = 0;
                    state.come_live(member, Delivery::Baseline(last), last);
                    return;
                }
                Err(error) => (error, "a user's last event id could not be read"),
            },
            Read::Page { member, from, max } => {
                match history.replay(user, start_of(from), max).await {
                    Ok(replay) => {
                        let mut state = self.lock();
                        state.failures = 0;
                        state.hand_page(member, from, max, replay);
                        return;
                    }
                    Err(error) => (error, "a user's events could not be replayed"),
                }
            }
            Read::Live { from } => match history.replay(user, start_of(from), PAGE).await {
                Ok(replay) => {
                    let mut state = self.lock();
                    state.failures = 0;
                    state.hand_live(from, replay);
                    return;
                }
                Err(error) => {
                    self.lock().behind = true;
                    (error, "a user's new events could not be read")
                }
            },
        };
        error.log(message, &users.read_failures);
        let mut state = self.lock();
        let wait = backoff(state.failures, FIRST_RETRY, MOST_RETRY);
        state.failures = state.failures.saturating_add(1);
        state.hold_until = Some(Instant::now() + wait);
    }

    /// The next read, by priority: a baseline, the live members' events, a page.
    fn next(&self) -> Next {
        let mut state = self.lock();
        if state.closed {
            return Next::End;
        }
        match state.hold_until {
            Some(until) if Instant::now() < until => return Next::WaitUntil(until),
            _ => state.hold_until = None,
        }
        loop {
            let joining = state
                .members
                .iter()
                .find(|(_, member)| member.stage == Stage::Joining)
                .map(|(id, _)| *id);
            if let Some(member) = joining {
                return Next::Read(Read::Baseline { member });
            }
            if let (true, Some(from)) = (state.behind, state.cursor) {
                state.behind = false;
                return Next::Read(Read::Live { from });
            }
            let asking = state
                .members
                .iter()
                .find_map(|(id, member)| match member.stage {
                    Stage::Replaying { from, asked: true } => {
                        Some((*id, from, member.queue.capacity()))
                    }
                    _ => None,
                });
            let Some((member, from, room)) = asking else {
                return Next::Wait;
            };
            // A page and its end must fit the room left in the queue: a member without room for
            // the end alone has not kept up.
            match NonZeroUsize::new(room.saturating_sub(1)) {
                Some(room) => {
                    let max = room.min(PAGE);
                    return Next::Read(Read::Page { member, from, max });
                }
                None => state.remove(member),
            }
        }
    }

    fn add(&self, id: u64, queue: mpsc::Sender<Delivery>, start: JoinStart) {
        let stage = match start {
            JoinStart::After(last) => Stage::Replaying {
                from: Some(last),
                asked: true,
            },
            JoinStart::Now => Stage::Joining,
        };
        let mut state = self.lock();
        state.members.insert(id, Member { queue, stage });
        state.memberships += 1;
        drop(state);
        self.wake.notify_one();
    }

    /// How many memberships of the hub are alive.
    fn memberships(&self) -> usize {
        self.lock().memberships
    }

    /// Takes member `id` out, if the hub has not already, and its membership with it; `true` once
    /// no membership is left.
    fn leave(&self, id: u64) -> bool {
        let mut state = self.lock();
        state.remove(id);
        state.memberships = state.memberships.saturating_sub(1);
        state.memberships == 0
    }

    fn close(&self) {
        self.lock().closed = true;
        self.wake.notify_one();
    }

    fn notify(&self, id: EventId) {
        let mut state = self.lock();
        if matches!(state.cursor, Some(Some(at)) if id <= at) {
            return;
        }
        state.behind = true;
        drop(state);
        self.wake.notify_one();
    }

    /// Makes every live member replay from where the live members stand, a page at a time, as a
    /// member that joins with its `lastEventId` does. A read already in flight answers what the
    /// history held before the subscription came back, and makes its member live there: so the
    /// live members are read again once there are some, past what that read missed. Valkey is
    /// back, so the backoff of the reads that failed while it was down starts over: the next read
    /// waits only a random moment of up to a second, which spreads the hubs' reads apart.
    fn resubscribed(&self) {
        let mut state = self.lock();
        if let Some(from) = state.cursor.take() {
            for member in state.members.values_mut() {
                if member.stage == Stage::Live {
                    member.stage = Stage::Replaying { from, asked: true };
                }
            }
        }
        state.behind = true;
        state.failures = 0;
        state.hold_until = Some(Instant::now() + up_to(RESUBSCRIBE_SPREAD));
        drop(state);
        self.wake.notify_one();
    }

    fn ask_more(&self, id: u64) {
        let mut state = self.lock();
        if let Some(member) = state.members.get_mut(&id)
            && let Stage::Replaying { from, .. } = member.stage
        {
            member.stage = Stage::Replaying { from, asked: true };
            drop(state);
            self.wake.notify_one();
        }
    }

    /// The hub's state. A panic while it was held left it whole enough: at worst a member is
    /// handed an event twice, which its session drops by id.
    fn lock(&self) -> MutexGuard<'_, HubState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl HubState {
    /// Takes member `id` out, if it is still in. Once no member is live, no position is shared.
    fn remove(&mut self, id: u64) {
        self.members.remove(&id);
        if !self
            .members
            .values()
            .any(|member| member.stage == Stage::Live)
        {
            self.cursor = None;
        }
    }

    /// Hands `member` `delivery`, and makes it live at `position`: the shared position, when no
    /// member was live yet.
    fn come_live(&mut self, member: u64, delivery: Delivery, position: Position) {
        if self.hand(member, delivery) {
            if let Some(held) = self.members.get_mut(&member) {
                held.stage = Stage::Live;
            }
            self.cursor.get_or_insert(position);
        }
    }

    /// Hands `member` the page its replay from `from` answered.
    fn hand_page(&mut self, member: u64, from: Position, max: NonZeroUsize, replay: Replay) {
        let replaying = self.members.get(&member).map(|held| held.stage);
        if replaying != Some(Stage::Replaying { from, asked: true }) {
            return;
        }
        let (events, last) = match replay {
            Replay::Events { events, last } => (events, last),
            Replay::Resync { last } => return self.come_live(member, Delivery::Resync(last), last),
        };
        let complete = events.len() < max.get();
        let mut position = from;
        for event in &events {
            if let Some(text) = written(event)
                && !self.hand(member, Delivery::Event { id: event.id, text })
            {
                return;
            }
            position = Some(event.id);
        }
        if complete {
            if let Some(held) = self.members.get_mut(&member) {
                held.stage = Stage::Live;
            }
            self.cursor.get_or_insert(last);
        } else if self.hand(member, Delivery::More)
            && let Some(held) = self.members.get_mut(&member)
        {
            held.stage = Stage::Replaying {
                from: position,
                asked: false,
            };
        }
    }

    /// Hands every live member what came after `from`, where they stood.
    fn hand_live(&mut self, from: Position, replay: Replay) {
        if self.cursor != Some(from) {
            return;
        }
        let (deliveries, position) = match replay {
            Replay::Events { events, last } => {
                let full = events.len() >= PAGE.get();
                let position = match events.last() {
                    Some(event) if full => Some(event.id),
                    _ => last,
                };
                if full {
                    self.behind = true;
                }
                let deliveries: Vec<(EventId, Utf8Bytes)> = events
                    .iter()
                    .filter_map(|event| written(event).map(|text| (event.id, text)))
                    .collect();
                (Ok(deliveries), position)
            }
            Replay::Resync { last } => (Err(last), last),
        };
        let live: Vec<u64> = self
            .members
            .iter()
            .filter(|(_, member)| member.stage == Stage::Live)
            .map(|(id, _)| *id)
            .collect();
        self.cursor = Some(position);
        for member in live {
            match &deliveries {
                Ok(events) => {
                    for (id, text) in events {
                        let event = Delivery::Event {
                            id: *id,
                            text: text.clone(),
                        };
                        if !self.hand(member, event) {
                            break;
                        }
                    }
                }
                Err(last) => {
                    self.hand(member, Delivery::Resync(*last));
                }
            }
        }
    }

    /// Hands `member` `delivery`; `false` when its queue is full or its session is gone, which
    /// takes it out: its session closes with 4008, and its client resumes with its
    /// `lastEventId`.
    fn hand(&mut self, member: u64, delivery: Delivery) -> bool {
        let handed = self
            .members
            .get(&member)
            .is_some_and(|held| held.queue.try_send(delivery).is_ok());
        if !handed {
            self.remove(member);
        }
        handed
    }
}

/// Where a replay from `position` starts.
fn start_of(position: Position) -> ReplayStart {
    position.map_or(ReplayStart::First, ReplayStart::After)
}

/// The frame of `event`, or `None`, logged, when it takes a type the gateway sends itself, cannot
/// be written, or is too large to send: its id still counts as handed, since writing it again
/// would fail the same way.
fn written(event: &StoredEvent) -> Option<Utf8Bytes> {
    let kind = event.event.kind.as_str();
    if RESERVED_EVENT_TYPES.contains(&kind) {
        tracing::warn!(
            kind,
            "a user's event of a type the gateway sends itself was dropped"
        );
        return None;
    }
    match UserEventFrame::of(event).encode() {
        Ok(text) => sendable(text),
        Err(error) => {
            tracing::error!(error = %error, "a user's event could not be written");
            None
        }
    }
}
