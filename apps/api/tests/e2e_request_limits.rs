//! What one person may ask of a node (BAR-108 spec): past the reads and the writes of a minute,
//! every signed-in route answers 429; and one person whose requests are all stuck on a lock leaves
//! connections for another, even when they hang up.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration test crate: every item is test code

mod support;

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use barras_adapter_http::testing::{TestClient, TestResponse};
use barras_api::{Dependencies, build_app};
use barras_kernel::{Entitlements, FixedTokens, Plan, Principal, Role, SessionId, UserId};
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use tokio::task::{JoinHandle, JoinSet};

use support::{ANA, App, BEA, assert_error, signed_in};

const READS: usize = 300;
const WRITES: usize = 120;

const TOKEN: &str = "token-of-ana";
const ANOTHER_S: &str = "token-of-bea";

/// A trader on Pro, so that no route refuses them for their role or their plan.
fn on_pro(now: OffsetDateTime) -> Principal {
    Principal {
        user_id: UserId::generate(),
        session_id: SessionId::generate(),
        role: Role::Trader,
        entitlements: Entitlements::new(Plan::Pro, None),
        expires_at: now + time::Duration::HOUR,
        signed_in_at: Some(now),
    }
}

/// Every signed-in operation of `openapi.json`, its method and its path with an id in each place.
fn signed_in_operations(document: &Value) -> Vec<(String, String)> {
    let mut operations = Vec::new();
    for (path, methods) in document["paths"].as_object().unwrap() {
        for (method, operation) in methods.as_object().unwrap() {
            if operation["x-permission"]
                .as_str()
                .is_some_and(|of| of != "public")
            {
                let parts = path.split('/').map(|part| match part.starts_with('{') {
                    true => "0193a5b8-7c2e-7d4f-8a1b-000000000001",
                    false => part,
                });
                let path = parts.collect::<Vec<_>>().join("/");
                operations.push((method.to_uppercase(), path));
            }
        }
    }
    operations
}

async fn ask(client: &TestClient, token: &str, method: &str, path: &str) -> TestResponse {
    signed_in(
        client,
        method,
        path.trim_start_matches("/api/v1"),
        token,
        None,
    )
    .await
}

#[tokio::test]
async fn every_signed_in_route_answers_429_past_the_reads_or_the_writes_of_a_minute() {
    let now = OffsetDateTime::now_utc();
    let tokens = FixedTokens::new()
        .with(TOKEN, on_pro(now))
        .with(ANOTHER_S, on_pro(now));
    let mut dependencies = Dependencies::offline().unwrap();
    dependencies.verifier = Arc::new(tokens);
    let app = build_app(dependencies).unwrap();
    let client = TestClient::new(app.http());
    let document = serde_json::to_value(app.http().openapi()).unwrap();
    let operations = signed_in_operations(&document);
    let methods: BTreeSet<&str> = operations
        .iter()
        .map(|(method, _)| method.as_str())
        .collect();
    assert_eq!(methods, BTreeSet::from(["DELETE", "GET", "POST", "PUT"]));

    // Without a database each of these fails, and counts all the same.
    for (method, times) in [("GET", READS), ("POST", WRITES)] {
        for _ in 0..times {
            let answer = ask(&client, TOKEN, method, "/api/v1/accounts").await;
            assert_ne!(answer.status, 429, "{method}");
        }
    }

    for (method, path) in &operations {
        let refused = ask(&client, TOKEN, method, path).await;
        assert_eq!(refused.status, 429, "{method} {path}: {}", refused.json());
        assert_error(&refused, 429, "RATE_LIMITED");
        let wait: u64 = refused.header("retry-after").unwrap().parse().unwrap();
        assert!((1..=60).contains(&wait), "{method} {path}: {wait}");
    }
    let another = ask(&client, ANOTHER_S, "GET", "/api/v1/accounts").await;
    assert_ne!(another.status, 429);
}

fn an_account() -> Value {
    json!({
        "name": "Cuenta", "kind": "cash", "institution": null, "currency": "COP", "balance": "1"
    })
}

/// The session that keeps the table of accounts from the requests of a test.
struct Hold {
    app: Arc<App>,
    session: JoinHandle<String>,
}

impl Hold {
    async fn take(app: &Arc<App>) -> Self {
        let holder = Arc::clone(app);
        let hold =
            "BEGIN; LOCK TABLE barras.accounts IN ACCESS EXCLUSIVE MODE; SELECT pg_sleep(60)";
        let session = tokio::task::spawn_blocking(move || holder.postgres.psql(hold));
        let held = "SELECT count(*) FROM pg_locks WHERE relation = 'barras.accounts'::regclass \
                    AND mode = 'AccessExclusiveLock' AND granted";
        until(app, held, 1).await;
        let app = Arc::clone(app);
        Self { app, session }
    }

    async fn end(self) {
        self.app.postgres.psql(
            "SELECT count(pg_terminate_backend(pid)) FROM pg_stat_activity \
             WHERE query LIKE '%pg_sleep(60)' AND pid <> pg_backend_pid()",
        );
        assert!(self.session.await.is_err(), "its session was ended");
    }
}

/// The statements that wait for the table.
const WAITING: &str = "SELECT count(*) FROM pg_stat_activity \
                       WHERE application_name = 'barras-api' AND wait_event_type = 'Lock'";

fn count(app: &App, sql: &str) -> usize {
    app.postgres.psql(sql).trim().parse().unwrap()
}

/// Returns once `sql`, a count, answers `at_least`.
async fn until(app: &App, sql: &str, at_least: usize) {
    let started = Instant::now();
    while count(app, sql) < at_least {
        assert!(started.elapsed() < Duration::from_secs(10), "{sql}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// At most `connections` of the app's wait for the table, and a read that does not need it finds
/// one of the others. With none free it would be a 503.
async fn assert_leaves_some(app: &App, connections: usize, token: &str) {
    assert!(count(app, WAITING) <= connections);
    let answer = app.send("GET", "/onboarding", token, None).await;
    assert_eq!(answer.status, 200, "{}", answer.json());
}

/// Sends `method` on `path` as the bearer of `token`, `times` at once.
fn send(
    app: &Arc<App>,
    token: &str,
    (method, path): (&'static str, &'static str),
    times: usize,
) -> JoinSet<u16> {
    let mut sent = JoinSet::new();
    for _ in 0..times {
        let (app, token) = (Arc::clone(app), token.to_owned());
        let body = (method == "POST").then(|| app.identified(an_account()));
        sent.spawn(async move { app.send(method, path, &token, body).await.status });
    }
    sent
}

// Each of these requests that waits for the table keeps a connection of the app's 10.
#[tokio::test(flavor = "multi_thread")]
async fn a_person_with_every_write_stuck_leaves_connections_for_another() {
    let app = Arc::new(App::start().await);
    let (ana, bea) = (app.sign_in(ANA).await, app.sign_in(BEA).await);
    let hold = Hold::take(&app).await;

    let stuck = send(&app, &ana, ("POST", "/accounts"), 12);
    until(&app, WAITING, 2).await;
    assert_leaves_some(&app, 2, &bea).await;

    hold.end().await;
    // Every request lets go of the app before its containers end.
    stuck.join_all().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_who_hangs_up_again_and_again_leaves_connections_for_another() {
    let app = Arc::new(App::start().await);
    let (ana, bea) = (app.sign_in(ANA).await, app.sign_in(BEA).await);
    let hold = Hold::take(&app).await;

    for _ in 0..6 {
        let mut stuck = send(&app, &ana, ("POST", "/accounts"), 2);
        tokio::time::sleep(Duration::from_millis(300)).await;
        stuck.shutdown().await;
    }
    assert_leaves_some(&app, 2, &bea).await;

    hold.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_s_lists_of_goals_leave_connections_for_another() {
    let app = Arc::new(App::start().await);
    let (ana, bea) = (app.sign_in(ANA).await, app.sign_in(BEA).await);
    let account = app.record(&ana, "/accounts", an_account()).await;
    let due_on = app.now.date() + time::Duration::weeks(20);
    let goal = json!({
        "name": "Viaje", "target": "100", "currency": "COP", "dueOn": due_on.to_string()
    });
    let goal = app.record(&ana, "/goals", goal).await;
    let contribution = json!({
        "kind": "add", "amount": "1", "place": { "accountId": account["id"] },
        "occurredAt": app.now.format(&Rfc3339).unwrap()
    });
    let contributions = format!("/goals/{}/contributions", goal["id"].as_str().unwrap());
    app.record(&ana, &contributions, contribution).await;
    let hold = Hold::take(&app).await;

    let stuck = send(&app, &ana, ("GET", "/goals"), 12);
    until(&app, WAITING, 2).await;
    assert_leaves_some(&app, 8, &bea).await;

    hold.end().await;
    // Every request lets go of the app before its containers end.
    stuck.join_all().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn ten_reads_at_once_are_all_answered() {
    let app = Arc::new(App::start().await);
    let ana = app.sign_in(ANA).await;
    let reads = send(&app, &ana, ("GET", "/accounts"), 10);
    assert_eq!(reads.join_all().await, [200; 10]);
}
