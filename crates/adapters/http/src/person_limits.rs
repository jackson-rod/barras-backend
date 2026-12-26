//! What one signed-in person may ask of this node: a few requests at once, so that nobody takes
//! every database connection, and a number of them a minute (ADR-0062; BAR-108 spec §3).

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::http::Method;
use barras_kernel::{AppError, ErrorKind, UserId};
use tokio::runtime::Handle;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::{Instant, sleep, timeout};

use crate::error::ApiError;

/// The numbers of the limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Allowance {
    /// The requests of one person that run at the same time. The heaviest route takes 4 database
    /// connections at once and a node has 10, so 2 leave some to the others.
    at_once: usize,
    /// How long one more waits for its turn, as long as a request waits for a connection.
    patience: Duration,
    reads: u32,
    writes: u32,
}

const ALLOWANCE: Allowance = Allowance {
    at_once: 2,
    patience: Duration::from_secs(2),
    reads: 300,
    writes: 120,
};

/// How long a count lasts.
const WINDOW: Duration = Duration::from_secs(60);

/// How long to wait before asking again for a turn that did not come.
const BUSY: Duration = Duration::from_secs(1);

/// How long the turn of a request that was dropped stays taken: the longest a statement of a
/// serving pool runs. Nobody tells Postgres of the drop, so the statement goes on, and its
/// connection with it.
const ABANDONED: Duration = Duration::from_secs(5);

/// The person asked for too much: too often, or too much at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TooManyRequests {
    retry_after: Duration,
}

impl fmt::Display for TooManyRequests {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("too many requests: wait before trying again")
    }
}

impl std::error::Error for TooManyRequests {}

impl AppError for TooManyRequests {
    fn code(&self) -> &'static str {
        ApiError::RATE_LIMITED
    }

    fn kind(&self) -> ErrorKind {
        ErrorKind::RateLimited
    }

    fn retry_after(&self) -> Option<Duration> {
        Some(self.retry_after)
    }
}

/// The turn of one request. It ends with [`Turn::answered`]; dropped before that, because the
/// phone hung up or the time ran out, it ends once no statement of the request can be running.
#[derive(Debug)]
pub(crate) struct Turn {
    permit: Option<OwnedSemaphorePermit>,
}

impl Turn {
    /// The handler answered, so it holds no connection.
    pub(crate) fn answered(mut self) {
        self.permit = None;
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        let Some(permit) = self.permit.take() else {
            return;
        };
        if let Ok(runtime) = Handle::try_current() {
            runtime.spawn(async move {
                sleep(ABANDONED).await;
                drop(permit);
            });
        }
    }
}

/// The limits of everyone on this node. In memory: the connections they protect are the node's
/// own, and the API answers without Valkey.
pub(crate) struct PersonLimits {
    allowance: Allowance,
    minute: Mutex<Minute>,
}

/// Who asked for something since `started`.
struct Minute {
    started: Instant,
    people: HashMap<UserId, Person>,
}

struct Person {
    turns: Arc<Semaphore>,
    reads: u32,
    writes: u32,
}

impl Person {
    fn new(at_once: usize) -> Self {
        Self {
            turns: Arc::new(Semaphore::new(at_once)),
            reads: 0,
            writes: 0,
        }
    }

    /// Whether a request of theirs runs or waits: each holds its own handle on the turns.
    fn is_busy(&self) -> bool {
        Arc::strong_count(&self.turns) > 1
    }
}

impl PersonLimits {
    pub(crate) fn new() -> Self {
        Self::of(ALLOWANCE)
    }

    fn of(allowance: Allowance) -> Self {
        Self {
            allowance,
            minute: Mutex::new(Minute {
                started: Instant::now(),
                people: HashMap::new(),
            }),
        }
    }

    /// Counts a request of `user`, then waits for its turn.
    pub(crate) async fn enter(
        &self,
        user: UserId,
        method: &Method,
    ) -> Result<Turn, TooManyRequests> {
        let turns = self.count(user, method)?;
        match timeout(self.allowance.patience, turns.acquire_owned()).await {
            Ok(Ok(permit)) => Ok(Turn {
                permit: Some(permit),
            }),
            // Nobody closes the turns, so in practice only the wait ends here.
            Ok(Err(_)) | Err(_) => Err(TooManyRequests { retry_after: BUSY }),
        }
    }

    /// Adds one to the reads or the writes of `user`, and hands over their turns, unless the
    /// minute has no more of its kind.
    fn count(&self, user: UserId, method: &Method) -> Result<Arc<Semaphore>, TooManyRequests> {
        let now = Instant::now();
        // Every change below is whole at each step, so a panic elsewhere leaves nothing half made.
        let mut minute = self.minute.lock().unwrap_or_else(PoisonError::into_inner);
        if now.duration_since(minute.started) >= WINDOW {
            minute.begin(now);
        }
        let retry_after = WINDOW.saturating_sub(now.duration_since(minute.started));
        let person = minute
            .people
            .entry(user)
            .or_insert_with(|| Person::new(self.allowance.at_once));
        let (count, most) = if is_read(method) {
            (&mut person.reads, self.allowance.reads)
        } else {
            (&mut person.writes, self.allowance.writes)
        };
        if *count >= most {
            return Err(TooManyRequests { retry_after });
        }
        *count += 1;
        Ok(Arc::clone(&person.turns))
    }
}

impl Minute {
    /// Starts the counts again at `now`. Who has a request running keeps their turns, or they
    /// would get twice as many.
    fn begin(&mut self, now: Instant) {
        self.started = now;
        self.people.retain(|_, person| person.is_busy());
        for person in self.people.values_mut() {
            person.reads = 0;
            person.writes = 0;
        }
    }
}

fn is_read(method: &Method) -> bool {
    method == Method::GET || method == Method::HEAD
}

#[cfg(test)]
mod tests {
    use super::*;

    const SMALL: Allowance = Allowance {
        at_once: 2,
        patience: Duration::from_secs(2),
        reads: 3,
        writes: 2,
    };

    fn refused_for(seconds: u64) -> TooManyRequests {
        TooManyRequests {
            retry_after: Duration::from_secs(seconds),
        }
    }

    async fn times(limits: &PersonLimits, user: UserId, method: Method, times: u32) {
        for _ in 0..times {
            limits.enter(user, &method).await.unwrap().answered();
        }
    }

    fn known(limits: &PersonLimits) -> usize {
        limits.minute.lock().unwrap().people.len()
    }

    #[test]
    fn the_numbers_are_those_of_the_spec() {
        let numbers = (ALLOWANCE.at_once, ALLOWANCE.reads, ALLOWANCE.writes);
        assert_eq!(numbers, (2, 300, 120));
        assert_eq!(ALLOWANCE.patience, Duration::from_secs(2));
        assert_eq!(PersonLimits::new().allowance, ALLOWANCE);
    }

    #[tokio::test(start_paused = true)]
    async fn reads_and_writes_are_counted_apart_until_the_minute_ends() {
        let limits = PersonLimits::of(SMALL);
        let user = UserId::generate();

        times(&limits, user, Method::GET, 2).await;
        times(&limits, user, Method::HEAD, 1).await;
        tokio::time::advance(Duration::from_secs(20)).await;
        let read = limits.enter(user, &Method::GET).await;
        assert_eq!(read.unwrap_err(), refused_for(40));

        times(&limits, user, Method::POST, 1).await;
        times(&limits, user, Method::DELETE, 1).await;
        let write = limits.enter(user, &Method::PUT).await;
        assert_eq!(write.unwrap_err(), refused_for(40));

        tokio::time::advance(Duration::from_secs(39)).await;
        let read = limits.enter(user, &Method::GET).await;
        assert_eq!(read.unwrap_err(), refused_for(1));
        tokio::time::advance(Duration::from_secs(1)).await;
        times(&limits, user, Method::GET, 3).await;
        times(&limits, user, Method::POST, 2).await;
    }

    #[tokio::test(start_paused = true)]
    async fn one_person_s_count_is_not_another_s() {
        let limits = PersonLimits::of(SMALL);
        let user = UserId::generate();
        times(&limits, user, Method::GET, 3).await;
        assert!(limits.enter(user, &Method::GET).await.is_err());
        times(&limits, UserId::generate(), Method::GET, 3).await;
    }

    #[tokio::test(start_paused = true)]
    async fn the_third_at_once_waits_for_a_turn_and_another_person_does_not() {
        let limits = Arc::new(PersonLimits::of(SMALL));
        let user = UserId::generate();
        let first = limits.enter(user, &Method::GET).await.unwrap();
        let _second = limits.enter(user, &Method::POST).await.unwrap();

        let waiting = Arc::clone(&limits);
        let third = tokio::spawn(async move { waiting.enter(user, &Method::GET).await });
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert!(!third.is_finished());
        let asked = Instant::now();
        let _other = limits
            .enter(UserId::generate(), &Method::GET)
            .await
            .unwrap();
        assert_eq!(asked.elapsed(), Duration::ZERO);

        first.answered();
        third.await.unwrap().unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn one_that_gets_no_turn_in_two_seconds_is_refused() {
        let limits = PersonLimits::of(SMALL);
        let user = UserId::generate();
        let _first = limits.enter(user, &Method::GET).await.unwrap();
        let _second = limits.enter(user, &Method::GET).await.unwrap();

        let asked = Instant::now();
        let third = limits.enter(user, &Method::GET).await;
        assert_eq!(third.unwrap_err(), refused_for(1));
        assert_eq!(asked.elapsed(), Duration::from_secs(2));
    }

    #[tokio::test(start_paused = true)]
    async fn a_request_dropped_while_it_waits_takes_no_turn() {
        let limits = PersonLimits::of(SMALL);
        let user = UserId::generate();
        let first = limits.enter(user, &Method::GET).await.unwrap();
        let _second = limits.enter(user, &Method::GET).await.unwrap();
        let waiting = timeout(Duration::from_secs(1), limits.enter(user, &Method::POST));
        assert!(waiting.await.is_err());

        first.answered();
        let asked = Instant::now();
        limits.enter(user, &Method::POST).await.unwrap();
        assert_eq!(asked.elapsed(), Duration::ZERO);
    }

    #[tokio::test(start_paused = true)]
    async fn the_turn_of_a_dropped_request_ends_when_its_statements_must_have() {
        let limits = PersonLimits::of(SMALL);
        let user = UserId::generate();
        drop(limits.enter(user, &Method::GET).await.unwrap());
        drop(limits.enter(user, &Method::GET).await.unwrap());
        let dropped = Instant::now();

        let third = limits.enter(user, &Method::GET).await;
        assert_eq!(third.unwrap_err(), refused_for(1));
        sleep(Duration::from_secs(2)).await;
        limits.enter(user, &Method::POST).await.unwrap().answered();
        assert_eq!(dropped.elapsed(), Duration::from_secs(5));
    }

    #[tokio::test(start_paused = true)]
    async fn who_has_a_request_running_when_the_minute_ends_starts_their_counts_again_too() {
        let limits = PersonLimits::of(SMALL);
        let user = UserId::generate();
        let _running = limits.enter(user, &Method::GET).await.unwrap();

        tokio::time::advance(WINDOW).await;
        times(&limits, user, Method::GET, 3).await;
        times(&limits, user, Method::POST, 2).await;
        assert!(limits.enter(user, &Method::GET).await.is_err());
        assert!(limits.enter(user, &Method::POST).await.is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn a_new_minute_forgets_who_has_nothing_running_and_adds_no_turn() {
        let limits = PersonLimits::of(SMALL);
        let user = UserId::generate();
        times(&limits, UserId::generate(), Method::GET, 1).await;
        let _first = limits.enter(user, &Method::GET).await.unwrap();
        let _second = limits.enter(user, &Method::GET).await.unwrap();
        assert_eq!(known(&limits), 2);

        tokio::time::advance(WINDOW).await;
        let third = limits.enter(user, &Method::GET).await;
        assert_eq!(third.unwrap_err(), refused_for(1));
        assert_eq!(known(&limits), 1);
    }
}
