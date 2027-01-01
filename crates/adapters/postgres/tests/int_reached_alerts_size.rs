//! How long the job of the price alerts takes to find those reached, with 100,000 that wait, in a
//! Postgres that holds 30 days of minutes (BAR-57 plan R7). It times them, so it runs alone
//! (`.config/nextest.toml`).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)] // an integration test: a step that fails must fail the test, and it prints what it measured

mod ledger;

use std::collections::HashSet;
use std::num::NonZeroU32;
use std::time::{Duration, Instant};

use barras_adapter_postgres::{
    DatabaseUrl, MarketsReachedAlertRepository, Pools, SubscriptionRepository, migrate,
};
use barras_billing::ports::SubscriptionStore;
use barras_kernel::UserId;
use barras_markets::ports::ReachedAlertStore;
use barras_testkit::PostgresContainer;
use ledger::at;
use sqlx::{Connection, PgConnection};

/// Of the 20 seconds a run has before it must stop beginning batches, half of a pool's 5.
const LIMIT: Duration = Duration::from_millis(2_500);

/// The minutes of 30 days and the hours of 2 years of every crypto of the catalog, each at 100, but
/// for a peak of 1,000 and a fall to 1 in the minute 900 back; 2,000 people read by billing, with a
/// subscription each; and the 50 alerts each may have waiting, of every crypto, turned on over the
/// 800 minutes after the extreme, so that no whole-window extreme can rule one out.
const FILL: &str = "
    INSERT INTO barras.market_bars
        (instrument_id, interval, starts_at, open, high, low, close, volume)
    SELECT i.id, '1m', $1 - n * interval '1 minute', 100,
           CASE n WHEN 900 THEN 1000 ELSE 100 + n % 7 END, CASE n WHEN 900 THEN 1 ELSE 99 END, 100, 1
    FROM barras.instruments i, generate_series(1, 43200) AS n WHERE i.class = 'crypto';
    INSERT INTO barras.market_bars
        (instrument_id, interval, starts_at, open, high, low, close, volume)
    SELECT i.id, '1h', $1 - n * interval '1 hour', 100, 1000, 1, 100, 1
    FROM barras.instruments i, generate_series(0, 17520) AS n WHERE i.class = 'crypto';
    INSERT INTO barras.users (id, email, role, created_at)
    SELECT uuidv7(), n || '@example.com', 'trader', now() FROM generate_series(1, 2000) AS n;
    INSERT INTO barras.billing_customers (user_id, customer_id, created_at, read_at)
    SELECT id, gen_random_uuid(), now(), now() FROM barras.users;
    INSERT INTO barras.subscriptions
        (user_id, subscription_id, gives_access, ends_at, renews, state, store, environment)
    SELECT id, 'sub-1', false, now(), false, 'expired', 'app_store', 'production' FROM barras.users;
    WITH crypto AS (
        SELECT id, row_number() OVER (ORDER BY id) - 1 AS place, count(*) OVER () AS size
        FROM barras.instruments WHERE class = 'crypto'
    )
    INSERT INTO barras.price_alerts (id, user_id, instrument_id, price, direction, state,
        turned_on_at, created_at, updated_at)
    SELECT uuidv7(), person.id, crypto.id, CASE n % 2 WHEN 0 THEN 500 ELSE 50 END,
           CASE n % 2 WHEN 0 THEN 'above' ELSE 'below' END, 'waiting',
           $1 - random() * interval '800 minutes' - interval '1 minute', now(), now()
    FROM barras.users AS person, generate_series(1, 50) AS n
    JOIN crypto ON crypto.place = n % crypto.size;
    VACUUM (ANALYZE)";

/// The most that one of seven reads takes, and how many alerts each found: seven, since Postgres may
/// plan a statement anew for each of the first five alone.
async fn slowest_read(url: &DatabaseUrl) -> (Duration, usize) {
    let pools = Pools::new("barras-ingest", url, url, NonZeroU32::MIN);
    let alerts = MarketsReachedAlertRepository::new(&pools);
    let (mut slowest, mut found) = (Duration::ZERO, 0);
    for _ in 0..7 {
        let reading = Instant::now();
        found = alerts.reached(at(0)).await.unwrap().len();
        slowest = slowest.max(reading.elapsed());
    }
    // Its connection ends, which hands in what it counted of its scans.
    pools.close().await;
    (slowest, found)
}

/// How many times anything has gone through every bar, this connection's own statements included.
async fn scans_of_the_bars(connection: &mut PgConnection) -> i64 {
    let count = "SELECT seq_scan FROM pg_stat_user_tables WHERE relname = 'market_bars'";
    sqlx::raw_sql("SELECT pg_stat_force_next_flush()")
        .execute(&mut *connection)
        .await
        .unwrap();
    sqlx::query_scalar(count)
        .fetch_one(connection)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_hundred_thousand_waiting_alerts_are_read_well_within_their_minute() {
    let container = PostgresContainer::start().await;
    let url = DatabaseUrl::parse(container.url()).unwrap();
    migrate(&url).await.unwrap();
    let mut connection = PgConnection::connect(container.url()).await.unwrap();
    for statement in FILL.split(';') {
        let statement = statement.replace("$1", &format!("timestamptz '{}'", at(0)));
        sqlx::raw_sql(sqlx::AssertSqlSafe(statement))
            .execute(&mut connection)
            .await
            .unwrap();
    }
    let before = scans_of_the_bars(&mut connection).await;

    let (none, found) = slowest_read(&url).await;
    assert_eq!(found, 0);
    sqlx::raw_sql("ALTER ROLE barras SET plan_cache_mode = 'force_generic_plan'")
        .execute(&mut connection)
        .await
        .unwrap();
    let (one_plan, found) = slowest_read(&url).await;
    assert_eq!(found, 0);
    let read = scans_of_the_bars(&mut connection).await;
    // What a crash does: the price passes all of them, and they come back every minute while nobody
    // who made them is on Pro.
    let crash = "UPDATE barras.market_bars SET high = 600, low = 40 \
                 WHERE interval = '1m' AND starts_at = (SELECT max(starts_at) \
                     FROM barras.market_bars WHERE interval = '1m')";
    sqlx::raw_sql(crash).execute(&mut connection).await.unwrap();
    let crashed = scans_of_the_bars(&mut connection).await;
    let (all, found) = slowest_read(&url).await;
    assert_eq!(found, 100_000);
    let after = scans_of_the_bars(&mut connection).await;

    let pools = Pools::new("barras-ingest", &url, &url, NonZeroU32::MIN);
    let reached = MarketsReachedAlertRepository::new(&pools)
        .reached(at(0))
        .await;
    let people: HashSet<UserId> = reached.unwrap().iter().map(|alert| alert.user).collect();
    let people: Vec<UserId> = people.into_iter().collect();
    let asking = Instant::now();
    let plans = SubscriptionRepository::new(&pools).readings(&people).await;
    let asked = asking.elapsed();
    assert_eq!(plans.unwrap().len(), 2_000);

    println!("none {none:?}, by one plan {one_plan:?}, all {all:?}, the plans {asked:?}");
    for measured in [none, one_plan, all, asked] {
        assert!(measured < LIMIT, "{measured:?}");
    }
    let scanned = (read - before, after - crashed);
    assert_eq!(scanned, (0, 0), "a read went through every bar");
}
