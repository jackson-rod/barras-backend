//! The job that fires the price alerts, run in process against a Postgres container of each test's
//! own, a clock the test sets and Expo's push service recorded (BAR-57 plan R6 to R10): who is told,
//! what is kept and what is logged of a run, of two at once, of one while Expo is down, and the code
//! of one without its database. Which minutes reach an alert is the repository's tests', and the
//! batches the use case's.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // integration test crate: every item is test code

mod support;

use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::{Duration, Instant};

use barras_adapter_jobs::{Job, JobError};
use barras_adapter_postgres::{DatabaseUrl, Pools, migrate};
use barras_adapter_providers::{ExpoPushSender, ProviderMetrics, SourceUrl, UserAgent};
use barras_ingest::Dependencies;
use barras_ingest::price_alerts::{CheckAlerts, PUSH_CLIENT};
use barras_kernel::FixedClock;
use barras_testkit::{PostgresContainer, RecordedSource, closed_port};
use serde_json::{Value, json};
use time::macros::datetime;
use tokio_util::sync::CancellationToken;

use crate::support::logged;

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/expo_push");
const ACCESS_TOKEN: &str = "e2e-alerts-robot-token";

/// On Pro, and on Lite, each with a phone and an alert of Bitcoin.
const ANA: &str = "01900000-0000-7000-8000-00000000000a";
const LUIS: &str = "01900000-0000-7000-8000-00000000000b";

const ANAS_SESSION: &str = "01900000-0000-7000-8000-0000000000a1";

/// Both alerts reached 5 minutes ago, Luis's first; nobody else has any.
async fn database() -> (PostgresContainer, Pools) {
    let database = PostgresContainer::start().await;
    let url = DatabaseUrl::parse(database.url()).unwrap();
    migrate(&url).await.unwrap();
    database.psql(&format!(
        "INSERT INTO barras.users (id, email, role, created_at) \
             VALUES ('{ANA}', 'ana@example.com', 'trader', now()), \
                    ('{LUIS}', 'luis@example.com', 'trader', now()); \
         INSERT INTO barras.sessions (id, user_id, created_at, last_used_at) \
             SELECT ('01900000-0000-7000-8000-0000000000' || right(id::text, 1) || '1')::uuid, id, \
                    TIMESTAMPTZ '2027-01-01 11:00:00Z', TIMESTAMPTZ '2027-01-01 11:00:00Z' \
             FROM barras.users; \
         INSERT INTO barras.device_tokens (session_id, user_id, token, updated_at) \
             SELECT id, user_id, 'ExponentPushToken[e2e-' || right(user_id::text, 1) || ']', now() \
             FROM barras.sessions; \
         INSERT INTO barras.billing_customers (user_id, customer_id, created_at, read_at) \
             VALUES ('{ANA}', gen_random_uuid(), now(), TIMESTAMPTZ '2027-01-01 10:00:00Z'); \
         INSERT INTO barras.subscriptions \
             (user_id, subscription_id, gives_access, ends_at, renews, state, store, environment) \
             VALUES ('{ANA}', 'sub-1', true, TIMESTAMPTZ '2027-02-01 00:00:00Z', true, 'active', \
                     'app_store', 'production'); \
         INSERT INTO barras.price_alerts (id, user_id, instrument_id, price, direction, state, \
                                          turned_on_at, created_at, updated_at) \
             SELECT id, id, '01a295e5-e000-7000-8000-0000000a0001', 100000, 'above', 'waiting', \
                    CASE id WHEN '{LUIS}' THEN TIMESTAMPTZ '2027-01-01 11:40:00Z' \
                            ELSE TIMESTAMPTZ '2027-01-01 11:50:00Z' END, now(), now() \
             FROM barras.users; \
         INSERT INTO barras.market_bars \
             (instrument_id, interval, starts_at, open, high, low, close, volume) \
             VALUES ('01a295e5-e000-7000-8000-0000000a0001', '1m', \
                     TIMESTAMPTZ '2027-01-01 11:55:00Z', 99000, 100001, 98000, 99500, 1)"
    ));
    let pools = Pools::new("e2e_price_alerts", &url, &url, NonZeroU32::new(4).unwrap());
    (database, pools)
}

/// The job at half past the minute of noon, so that it waits for nothing, on the service at `base`.
fn job(pools: &Pools, base: &str) -> CheckAlerts {
    let metrics = Dependencies::new(pools.clone()).unwrap().metrics;
    let expo = ExpoPushSender::new(
        &SourceUrl::parse(&format!("{base}/--/api/v2/push/send")).unwrap(),
        ACCESS_TOKEN.to_owned(),
        &UserAgent::new("barras-ingest", "1.2.3").unwrap(),
        PUSH_CLIENT,
        &ProviderMetrics::register(metrics.registry()).unwrap(),
    )
    .unwrap();
    let clock = Arc::new(FixedClock::new(datetime!(2027-01-01 12:00:30 UTC)));
    CheckAlerts::new(pools, Arc::new(expo), clock)
}

async fn run(job: &CheckAlerts) -> Result<(), JobError> {
    job.run(CancellationToken::new()).await
}

fn fields(lines: &[Value]) -> Vec<&Value> {
    lines.iter().map(|line| &line["fields"]).collect()
}

fn assert_says_nobody(lines: &[Value]) {
    let logged = format!("{lines:?}");
    for secret in [
        ANA,
        LUIS,
        ACCESS_TOKEN,
        "ExponentPushToken",
        "example.com",
        "Bitcoin",
        "100000",
        "0193f6a0",
    ] {
        assert!(!logged.contains(secret), "{secret} logged: {logged}");
    }
}

/// The state of each alert, Ana's and then Luis's.
fn states(database: &PostgresContainer) -> String {
    database.psql("SELECT string_agg(state, ' ' ORDER BY id) FROM barras.price_alerts")
}

// The service is asked once, with the notice in Spanish: a second request, of a second run or for
// the person on Lite, would fail the test as the service is dropped.
#[tokio::test]
async fn whoever_is_on_pro_is_told_once_by_two_runs_at_once_and_one_more() {
    let (database, pools) = database().await;
    let service = RecordedSource::start(format!("{FIXTURES}/price_alert.json")).await;
    let job = job(&pools, &service.url());

    let (one, other) = tokio::join!(run(&job), run(&job));
    let (last, lines) = logged(run(&job)).await;

    for run in [one, other, last] {
        run.unwrap();
    }
    assert_eq!(states(&database), "fired waiting");
    assert_eq!(
        database.psql(
            "SELECT fired_at = '2027-01-01 12:00:30Z' FROM barras.price_alerts \
                       WHERE state = 'fired'"
        ),
        "t"
    );
    assert_eq!(
        database
            .psql("SELECT session_id, sent_at = '2027-01-01 12:00:30Z' FROM barras.push_tickets"),
        format!("{ANAS_SESSION}|t")
    );
    // Luis's is still past its price: it comes back every minute, and is never told of.
    let left = json!({"message": "the price alerts reached were fired", "reached": 1,
                      "without_plan": 1, "fired": 0, "sent": 0, "silent": 0, "left": 0});
    assert_eq!(fields(&lines), [&left]);
}

#[tokio::test]
async fn a_run_logs_what_it_fired_and_nobody_it_told() {
    let (_database, pools) = database().await;
    let service = RecordedSource::start(format!("{FIXTURES}/price_alert.json")).await;

    let (run, lines) = logged(run(&job(&pools, &service.url()))).await;

    run.unwrap();
    let expected = json!({"message": "the price alerts reached were fired", "reached": 2,
                          "without_plan": 1, "fired": 1, "sent": 1, "silent": 0, "left": 0});
    assert_eq!(fields(&lines), [&expected]);
    assert_says_nobody(&lines);
}

// A minute that reaches nothing is the common one.
#[tokio::test]
async fn a_run_that_finds_nothing_logs_nothing() {
    let (database, pools) = database().await;
    database.psql("DELETE FROM barras.price_alerts");
    let nowhere = format!("http://127.0.0.1:{}", closed_port());

    let (run, lines) = logged(run(&job(&pools, &nowhere))).await;

    run.unwrap();
    assert!(lines.is_empty(), "{lines:?}");
}

#[tokio::test]
async fn a_notice_whose_receipt_will_not_be_read_is_sent_and_counted() {
    let (database, pools) = database().await;
    database.psql("DROP TABLE barras.push_tickets");
    let service = RecordedSource::start(format!("{FIXTURES}/price_alert.json")).await;

    let (run, lines) = logged(run(&job(&pools, &service.url()))).await;

    run.unwrap();
    let fired = json!({"message": "the price alerts reached were fired", "reached": 2,
                       "without_plan": 1, "fired": 1, "sent": 1, "silent": 0, "left": 0});
    let untold = json!({"message": "the receipts of notices sent will not be read", "count": 1});
    assert_eq!(fields(&lines), [&untold, &fired]);
    assert_says_nobody(&lines);
}

#[tokio::test]
async fn while_expo_is_down_a_notice_is_lost_and_counted_by_its_code() {
    let (database, pools) = database().await;
    let nowhere = format!("http://127.0.0.1:{}", closed_port());

    let (run, lines) = logged(run(&job(&pools, &nowhere))).await;

    // Sent once or not at all: it is not tried again, and the run did what it had to.
    run.unwrap();
    assert_eq!(states(&database), "fired waiting");
    let ours: Vec<&Value> = lines
        .iter()
        .filter(|line| line["target"] == "barras_ingest::price_alerts")
        .map(|line| &line["fields"])
        .collect();
    assert_eq!(
        ours,
        [
            &json!({"message": "the price alerts reached were fired", "reached": 2,
                    "without_plan": 1, "fired": 1, "sent": 0, "silent": 0, "left": 0}),
            &json!({"message": "notices of price alerts were not sent",
                    "code": "PUSH_UNAVAILABLE", "count": 1}),
        ]
    );
    assert_says_nobody(&lines);
}

// Nothing was sent, so nothing is lost: the alert waits for a token that Expo takes.
#[tokio::test]
async fn an_access_token_refused_fires_nothing_and_the_next_run_tells() {
    let (database, pools) = database().await;
    let service = RecordedSource::start(format!("{FIXTURES}/price_alert_refused.json")).await;

    let (refused, lines) = logged(run(&job(&pools, &service.url()))).await;

    assert_eq!(refused.unwrap_err().code(), "PUSH_REFUSED");
    assert_eq!(states(&database), "waiting waiting");
    assert_says_nobody(&lines);
    let service = RecordedSource::start(format!("{FIXTURES}/price_alert.json")).await;
    run(&job(&pools, &service.url())).await.unwrap();
    assert_eq!(states(&database), "fired waiting");
}

// Expo may have taken it: twice is worse than never.
#[tokio::test]
async fn a_notice_with_no_answer_in_time_is_not_put_back() {
    let (database, pools) = database().await;
    let service = RecordedSource::start(format!("{FIXTURES}/price_alert_slow.json")).await;

    run(&job(&pools, &service.url())).await.unwrap();

    assert_eq!(states(&database), "fired waiting");
}

#[tokio::test]
async fn a_long_wait_that_expo_asks_for_is_not_waited_for() {
    let (database, pools) = database().await;
    let service = RecordedSource::start(format!("{FIXTURES}/price_alert_limited.json")).await;
    let began = Instant::now();

    run(&job(&pools, &service.url())).await.unwrap();

    assert!(began.elapsed() < Duration::from_secs(10));
    assert_eq!(states(&database), "fired waiting");
}

#[tokio::test]
async fn a_subscription_that_cannot_be_read_keeps_its_person_s_alert_alone_waiting() {
    let (database, pools) = database().await;
    database.psql(&format!(
        "INSERT INTO barras.billing_customers (user_id, customer_id, created_at, read_at) \
             VALUES ('{LUIS}', gen_random_uuid(), now(), TIMESTAMPTZ '2027-01-01 10:00:00Z'); \
         INSERT INTO barras.subscriptions \
             (user_id, subscription_id, gives_access, ends_at, renews, state, store, environment) \
             VALUES ('{LUIS}', 'sub-2', true, TIMESTAMPTZ '2027-02-01 00:00:00Z', true, 'new', \
                     'app_store', 'production')"
    ));
    let service = RecordedSource::start(format!("{FIXTURES}/price_alert.json")).await;

    let (run, lines) = logged(run(&job(&pools, &service.url()))).await;

    run.unwrap();
    assert_eq!(states(&database), "fired waiting");
    let unread =
        json!({"message": "the subscriptions of some people could not be read", "count": 1});
    assert_eq!(fields(&lines)[0], &unread);
    assert_says_nobody(&lines);
}

#[tokio::test]
async fn without_its_database_a_run_fails_by_its_code_and_says_nothing_of_it() {
    let url = format!(
        "postgres://barras:secret@127.0.0.1:{}/barras",
        closed_port()
    );
    let url = DatabaseUrl::parse(&url).unwrap();
    let pools = Pools::new("e2e_price_alerts", &url, &url, NonZeroU32::MIN);
    let nowhere = format!("http://127.0.0.1:{}", closed_port());

    let error = run(&job(&pools, &nowhere)).await.unwrap_err();

    assert_eq!(error.code(), "PRICE_ALERTS_FAILED");
}
