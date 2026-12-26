//! Every read of goals for the person who keeps the most there may be, 1,000 goals and 10,000
//! contributions, beside a hundred others with rows of their own: each statement finds its rows by an
//! index, and the slowest read stays far under the 150 ms of a request (ADR-0014). The plans are those
//! of the store's own statements, which Postgres sends back with `auto_explain`.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

mod goals;
mod ledger;

use std::io::{self, Write};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use barras_goals::domain::contribution::{ContributionId, ContributionKey};
use barras_goals::domain::errors::GoalsError;
use barras_goals::domain::goal::{GoalId, GoalKey, GoalState};
use barras_goals::ports::GoalStore;
use barras_kernel::PageLimit;
use serde_json::Value;

use goals::{Stored, add, contribution_attempt, uuid_of};
use ledger::at;

/// The most that the quickest run of a read may take here, in a build with no optimization and with
/// every plan timed. The quickest, since a machine busy with other tests holds up any one of them.
const MOST: Duration = Duration::from_millis(100);

/// Every line a subscriber wrote, shared with the test that reads them.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        kept.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Captured {
    /// The plans that Postgres sent since the last call, of the statements that read a table of goals.
    fn plans(&self) -> Vec<String> {
        let bytes = std::mem::take(&mut *self.0.lock().unwrap());
        let text = String::from_utf8(bytes).unwrap();
        text.lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .filter(|line| line["target"] == "sqlx::postgres::notice")
            .filter_map(|line| line["fields"]["message"].as_str().map(str::to_owned))
            .filter(|plan| plan.contains("barras.goal"))
            .collect()
    }
}

/// `$1` is the person, their account and their investment. The active goals are the oldest, so that a
/// page of them passes over every other; each goal has ten contributions, two of them take-backs.
const FILL: &str = "
WITH made AS (
    INSERT INTO barras.goals (id, user_id, name, target, currency, achieved_at, achieved_by_hand,
                              closed_at, created_at, updated_at)
    SELECT uuidv7(), ($1)[1], 'Meta ' || n, 1000, 'COP', CASE WHEN n > 50 THEN now() END, n > 50,
           CASE WHEN n > 950 THEN now() END, now() + n * interval '1 second', now()
    FROM generate_series(1, 1000) n
    RETURNING id
)
INSERT INTO barras.goal_contributions (id, user_id, goal_id, kind, amount, account_id, investment_id,
                                       place_amount, occurred_at, created_at)
SELECT uuidv7(), ($1)[1], made.id, CASE WHEN n > 8 THEN 'take_back' ELSE 'add' END, 5,
       CASE WHEN n % 2 = 0 THEN ($1)[2] END, CASE WHEN n % 2 = 1 THEN ($1)[3] END,
       CASE WHEN n % 2 = 1 THEN 1 END, now() - n * interval '1 day', now()
FROM made CROSS JOIN generate_series(1, 10) n";

/// `$1` is a goal, its person and their account: all that a person may keep, in one goal.
const FILL_ONE: &str = "
INSERT INTO barras.goal_contributions (id, goal_id, user_id, account_id, kind, amount, occurred_at,
                                       created_at)
SELECT uuidv7(), ($1)[1], ($1)[2], ($1)[3], 'add', 0.01, now() - n * interval '1 minute', now()
FROM generate_series(1, 9999) n";

/// A hundred others, with 100 goals each and ten contributions to each of them.
const OTHERS: &str = "
WITH people AS (
    INSERT INTO barras.users (id, email, role, created_at)
    SELECT uuidv7(), 'other' || n || '@example.com', 'trader', now()
    FROM generate_series(1, 100) n RETURNING id
), kept AS (
    INSERT INTO barras.accounts (id, user_id, name, kind, currency, balance, created_at, updated_at)
    SELECT uuidv7(), id, 'Ahorros', 'cash', 'COP', 0, now(), now() FROM people
    RETURNING id, user_id
), made AS (
    INSERT INTO barras.goals (id, user_id, name, target, currency, achieved_by_hand, created_at,
                              updated_at)
    SELECT uuidv7(), id, 'Meta', 1000, 'COP', false, now(), now()
    FROM people CROSS JOIN generate_series(1, 100)
    RETURNING id, user_id
)
INSERT INTO barras.goal_contributions (id, user_id, goal_id, kind, amount, account_id, occurred_at,
                                       created_at)
SELECT uuidv7(), made.user_id, made.id, 'add', 1, kept.id, now(), now()
FROM made JOIN kept USING (user_id) CROSS JOIN generate_series(1, 10);
VACUUM (ANALYZE) barras.goals, barras.goal_contributions;
ALTER DATABASE barras SET session_preload_libraries = 'auto_explain';
ALTER DATABASE barras SET auto_explain.log_min_duration = 0;
ALTER DATABASE barras SET auto_explain.log_analyze = on;
ALTER DATABASE barras SET auto_explain.log_level = 'notice';
-- Only a new session loads it, so the ones the store has open end here.
SELECT pg_terminate_backend(pid) FROM pg_stat_activity
WHERE datname = 'barras' AND pid <> pg_backend_pid();";

/// Runs a read ten times, and answers the least and the most it took.
async fn timed<T, R: Future<Output = Result<T, GoalsError>>>(
    read: impl Fn() -> R,
) -> (Duration, Duration) {
    let (mut quickest, mut slowest) = (Duration::MAX, Duration::ZERO);
    for _ in 0..10 {
        let started = Instant::now();
        read().await.unwrap();
        let took = started.elapsed();
        (quickest, slowest) = (quickest.min(took), slowest.max(took));
    }
    (quickest, slowest)
}

#[tokio::test]
async fn every_read_of_the_largest_person_uses_an_index_and_is_far_under_150_ms() {
    let stored = Stored::start().await;
    let (user, single) = (stored.ledger.user().await, stored.ledger.user().await);
    let (account, coins) = (stored.account(user).await, stored.investment(user).await);
    let ids = [user.as_uuid(), uuid_of(account), uuid_of(coins)];
    stored.ledger.run(FILL, &ids).await;
    let (place, full) = (
        stored.account(single).await,
        stored.goal(single, "1000").await,
    );
    let ids = [full.as_uuid(), single.as_uuid(), uuid_of(place)];
    stored.ledger.run(FILL_ONE, &ids).await;
    stored.ledger.script(OTHERS);

    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .json()
        .with_max_level(tracing::Level::INFO)
        .with_writer(move || writer.clone())
        .finish();
    let _default = tracing::subscriber::set_default(subscriber);

    let store = &stored.goals;
    let most = PageLimit::new(PageLimit::MAX).unwrap();
    let page = |state, after| store.list(user, state, most, after);
    let first = page(GoalState::Achieved, None).await.unwrap();
    let next = GoalKey::decode(first.next.unwrap().as_str()).unwrap();
    let first = store.contributions(single, full, most, None).await.unwrap();
    let after = ContributionKey::decode(first.next.unwrap().as_str()).unwrap();
    let active = page(GoalState::Active, None).await.unwrap().items;
    assert_eq!(active.len(), 50);
    let one: GoalId = active[0].goal.id;
    captured.plans();

    let mut told = vec![];
    let mut tell = |name, took| told.push((name, took, captured.plans()));
    tell("find", timed(|| store.find(user, one)).await);
    tell(
        "find, 9,999 of one goal",
        timed(|| store.find(single, full)).await,
    );
    tell(
        "list, active",
        timed(|| page(GoalState::Active, None)).await,
    );
    tell(
        "list, achieved",
        timed(|| page(GoalState::Achieved, None)).await,
    );
    tell(
        "list, achieved, next",
        timed(|| page(GoalState::Achieved, Some(next))).await,
    );
    tell(
        "list, closed",
        timed(|| page(GoalState::Closed, None)).await,
    );
    tell("active", timed(|| store.active(user)).await);
    let both = [account, coins];
    tell(
        "set aside, both places",
        timed(|| store.set_aside(user, &both)).await,
    );
    let contributions = |after| store.contributions(single, full, most, after);
    tell("contributions", timed(|| contributions(None)).await);
    tell(
        "contributions, next",
        timed(|| contributions(Some(after))).await,
    );
    // The writes read too: what the person keeps, over every goal.
    let write = || {
        let attempt = contribution_attempt(one, ContributionId::generate(), add(account, "0.01"));
        store.contribute(user, one, attempt, at(0))
    };
    let started = Instant::now();
    let refused = write().await;
    assert_eq!(goals::code(&refused), Some("CONTRIBUTION_LIMIT_REACHED"));
    let took = started.elapsed();
    tell("contribute, refused at 10,000", (took, took));

    for (name, (quickest, slowest), plans) in told {
        println!("{name}: {quickest:?} to {slowest:?}");
        assert!(!plans.is_empty(), "{name} sent no plan");
        // The last run's, once the statement is prepared.
        println!("{}", plans[plans.len().saturating_sub(2)..].join("\n"));
        for plan in &plans {
            assert!(!plan.contains("Seq Scan"), "{name}: {plan}");
            assert!(plan.contains("Index"), "{name}: {plan}");
        }
        assert!(quickest < MOST, "{name} took {quickest:?}");
    }
}
