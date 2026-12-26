//! What one person may ask of a node (BAR-108 spec): past the reads and the writes of a minute,
//! every signed-in route answers 429; and one person whose requests are all stuck on a lock leaves
//! connections for another.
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
use tokio::task::JoinSet;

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

/// Holds every write of an account until the session is ended.
const HOLD: &str = "BEGIN; LOCK TABLE barras.accounts IN EXCLUSIVE MODE; SELECT pg_sleep(30)";

const END_THE_HOLD: &str = "SELECT count(pg_terminate_backend(pid)) FROM pg_stat_activity \
                            WHERE query LIKE '%pg_sleep(30)' AND pid <> pg_backend_pid()";

/// Returns once `sql`, a count, answers `at_least`.
async fn until(app: &App, sql: &str, at_least: usize) {
    let started = Instant::now();
    while app.postgres.psql(sql).trim().parse::<usize>().unwrap() < at_least {
        assert!(started.elapsed() < Duration::from_secs(10), "{sql}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

// The app of the tests has 4 connections, and each write that waits for the table keeps one: ten of
// them would take all four.
#[tokio::test(flavor = "multi_thread")]
async fn a_person_with_every_write_stuck_leaves_connections_for_another() {
    let app = Arc::new(App::start().await);
    let ana = app.sign_in(ANA).await;
    let bea = app.sign_in(BEA).await;
    let holder = Arc::clone(&app);
    let hold = tokio::task::spawn_blocking(move || holder.postgres.psql(HOLD));
    let held = "SELECT count(*) FROM pg_locks WHERE relation = 'barras.accounts'::regclass \
                AND mode = 'ExclusiveLock' AND granted";
    until(&app, held, 1).await;

    let mut stuck = JoinSet::new();
    for _ in 0..10 {
        let (app, ana) = (Arc::clone(&app), ana.clone());
        stuck.spawn(async move {
            let account = app.identified(an_account());
            app.send("POST", "/accounts", &ana, Some(account))
                .await
                .status
        });
    }
    let waiting = "SELECT count(*) FROM pg_stat_activity WHERE wait_event_type = 'Lock'";
    until(&app, waiting, 2).await;

    let asked = Instant::now();
    assert_eq!(app.get(&bea, "/accounts").await["accounts"], json!([]));
    let answered = asked.elapsed();

    app.postgres.psql(END_THE_HOLD);
    assert!(hold.await.is_err(), "its session was ended");
    assert!(answered < Duration::from_secs(1), "{answered:?}");
    let answers = stuck.join_all().await;
    let made = answers.iter().filter(|status| **status == 201).count();
    assert!(made >= 2, "{answers:?}");
    assert!(
        answers.iter().all(|status| [201, 429].contains(status)),
        "{answers:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn ten_reads_at_once_are_all_answered() {
    let app = Arc::new(App::start().await);
    let ana = app.sign_in(ANA).await;
    let mut reads = JoinSet::new();
    for _ in 0..10 {
        let (app, ana) = (Arc::clone(&app), ana.clone());
        reads.spawn(async move { app.send("GET", "/accounts", &ana, None).await.status });
    }
    assert_eq!(reads.join_all().await, [200; 10]);
}
