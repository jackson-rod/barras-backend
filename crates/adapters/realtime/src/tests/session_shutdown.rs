//! The close on shutdown (spec §6.9; plan, appendix A.4) and the sessions' metrics, on a fake
//! socket and tokio's paused clock.

use std::time::Duration;

use prometheus::Registry;
use serde_json::json;
use tokio::task::JoinHandle;
use tokio::time::Instant;

use crate::close::CloseReason;
use crate::gateway::{Gateway, Ports};
use crate::ports::FeedEvent;
use crate::session::{Admission, Ending, Timings};
use crate::tests::fake_socket::{FakeClient, start_session};
use crate::tests::fakes::{
    ALICE, ALICE_EXPIRES_IN, FakeFeed, FakeHistory, FakeLimiter, FakeQuotes, Fixture,
    LimiterAnswer, Users, now,
};

const CLOSE_GRACE: Duration = Timings::SPEC.close_grace;

/// A session of `fixture`'s gateway, authenticated as Alice.
async fn authenticated(fixture: &Fixture) -> (FakeClient, JoinHandle<Ending>) {
    let (mut client, session) = start_session(fixture, Admission::Open);
    client.send_json(json!({ "type": "auth", "token": ALICE }));
    assert_eq!(client.next_json().await["type"], "ready");
    (client, session)
}

/// `gateway`'s shutdown, running.
fn shut_down(gateway: &Gateway) -> JoinHandle<()> {
    let gateway = gateway.clone();
    tokio::spawn(async move { gateway.shutdown().await })
}

#[tokio::test(start_paused = true)]
async fn the_shutdown_closes_each_session_with_1001_and_returns_once_they_end() {
    let fixture = Fixture::new().await;
    let (mut alice, alice_session) = authenticated(&fixture).await;
    let (mut early, early_session) = start_session(&fixture, Admission::Open);
    let start = Instant::now();

    let shutdown = shut_down(&fixture.gateway);

    for client in [&mut alice, &mut early] {
        let (code, reason) = client.next_close().await;
        assert_eq!(code, 1001);
        assert_eq!(reason, CloseReason::GoingAway.meaning());
        client.answer_close();
    }
    shutdown.await.unwrap();
    assert_eq!(start.elapsed(), Duration::ZERO);
    for session in [alice_session, early_session] {
        assert!(session.is_finished());
        assert_eq!(
            session.await.unwrap(),
            Ending::Closed(CloseReason::GoingAway)
        );
    }
}

#[tokio::test(start_paused = true)]
async fn a_client_that_never_answers_holds_the_shutdown_2_seconds_at_most() {
    let fixture = Fixture::new().await;
    let (mut client, session) = authenticated(&fixture).await;
    let start = Instant::now();

    let shutdown = shut_down(&fixture.gateway);

    assert_eq!(client.next_close().await.0, 1001);
    shutdown.await.unwrap();
    assert_eq!(start.elapsed(), CLOSE_GRACE);
    assert_eq!(
        session.await.unwrap(),
        Ending::Closed(CloseReason::GoingAway)
    );
}

#[tokio::test(start_paused = true)]
async fn a_frame_stuck_behind_a_client_that_reads_nothing_never_holds_the_shutdown() {
    let fixture = Fixture::new().await;
    let (client, session) = authenticated(&fixture).await;
    client.stall();
    // Past the first ping, which the session is then stuck sending.
    tokio::time::sleep(Timings::SPEC.ping_every + Duration::from_secs(1)).await;
    let start = Instant::now();

    fixture.gateway.shutdown().await;

    assert_eq!(start.elapsed(), CLOSE_GRACE);
    assert_eq!(
        session.await.unwrap(),
        Ending::Closed(CloseReason::GoingAway)
    );
}

#[tokio::test(start_paused = true)]
async fn a_session_that_starts_after_the_shutdown_is_closed_with_1001_at_once() {
    let fixture = Fixture::new().await;
    let start = Instant::now();
    fixture.gateway.shutdown().await;
    assert_eq!(start.elapsed(), Duration::ZERO);

    let (mut client, session) = start_session(&fixture, Admission::Open);

    assert_eq!(client.next_close().await.0, 1001);
    client.answer_close();
    assert_eq!(
        session.await.unwrap(),
        Ending::Closed(CloseReason::GoingAway)
    );
    assert_eq!(start.elapsed(), Duration::ZERO);
}

#[tokio::test(start_paused = true)]
async fn the_feed_stops_being_read_at_the_shutdown_and_the_node_stays_subscribed() {
    let fixture = Fixture::new().await;
    let (feed, events) = FakeFeed::open();
    let gateway = fixture.gateway.clone();
    let reading = tokio::spawn(async move { gateway.run_feed(feed).await });
    events.send(FeedEvent::Subscribed).unwrap();

    fixture.gateway.shutdown().await;

    reading.await.unwrap();
    assert!(*fixture.gateway.shared().subscribed.borrow());
}

#[tokio::test(start_paused = true)]
async fn a_session_is_counted_open_while_it_lasts() {
    let fixture = Fixture::new().await;
    assert_eq!(fixture.open_sessions(), 0);
    let (alice, alice_session) = authenticated(&fixture).await;
    let (mut bob, bob_session) = authenticated(&fixture).await;
    assert_eq!(fixture.open_sessions(), 2);

    drop(alice);
    alice_session.await.unwrap();
    assert_eq!(fixture.open_sessions(), 1);
    bob.hang_up();
    bob_session.await.unwrap();

    assert_eq!(fixture.open_sessions(), 0);
}

#[tokio::test(start_paused = true)]
async fn every_end_is_counted_under_its_code_and_each_series_is_there_from_the_start() {
    let fixture = Fixture::new().await;
    for code in [
        "1001", "1008", "1009", "1013", "4008", "4401", "4408", "client", "lost", "aborted",
    ] {
        assert_eq!(fixture.closes(code), 0, "{code}");
    }

    let (mut refused, session) = start_session(&fixture, Admission::Open);
    refused.send_json(json!({ "type": "auth", "token": "token-of-nobody" }));
    let _ = refused.next_json().await;
    refused.answer_close();
    session.await.unwrap();
    let (later, session) = start_session(&fixture, Admission::TryAgainLater);
    later.answer_close();
    session.await.unwrap();
    let (client, session) = authenticated(&fixture).await;
    client.send(axum::extract::ws::Message::Close(None));
    drop(client);
    session.await.unwrap();
    let (broken, session) = authenticated(&fixture).await;
    broken.fail(axum::Error::new("connection reset"));
    session.await.unwrap();
    let (mut going, session) = authenticated(&fixture).await;
    let shutdown = shut_down(&fixture.gateway);
    assert_eq!(going.next_close().await.0, 1001);
    going.answer_close();
    session.await.unwrap();
    shutdown.await.unwrap();

    for (code, count) in [
        ("4401", 1),
        ("1013", 1),
        ("client", 1),
        ("lost", 1),
        ("1001", 1),
        ("1008", 0),
        ("4408", 0),
        ("aborted", 0),
    ] {
        assert_eq!(fixture.closes(code), count, "{code}");
    }
    assert_eq!(fixture.open_sessions(), 0);
}

#[tokio::test(start_paused = true)]
async fn a_registry_that_holds_the_metrics_already_refuses_a_second_gateway() {
    let registry = Registry::new();
    let ports = || {
        let users = Users::new();
        Ports {
            verifier: std::sync::Arc::new(users.verifier(ALICE_EXPIRES_IN)),
            clock: std::sync::Arc::new(barras_kernel::FixedClock::new(now())),
            history: FakeHistory::new(),
            quotes: FakeQuotes::new(),
            limiter: FakeLimiter::new(LimiterAnswer::Allow),
        }
    };
    assert!(Gateway::new(ports(), &registry).is_ok());

    let refused = Gateway::new(ports(), &registry);

    let Err(error) = refused else {
        panic!("a second gateway took the same registry");
    };
    let source = std::error::Error::source(&error).unwrap();
    assert!(
        source.downcast_ref::<prometheus::Error>().is_some(),
        "{source}"
    );
    assert!(!error.to_string().contains(&source.to_string()), "{error}");
}

#[tokio::test(start_paused = true)]
async fn the_shutdown_waits_at_most_the_close_grace_and_a_margin_then_aborts_what_is_left() {
    let fixture = Fixture::new().await;
    let shared = fixture.gateway.shared();
    // A session that would never end, and an upgrade whose 101 never leaves.
    let stuck = shared.spawn_session(std::future::pending());
    let pending_upgrade = shared.sessions.token();
    let start = Instant::now();

    fixture.gateway.shutdown().await;

    assert_eq!(
        start.elapsed(),
        CLOSE_GRACE + crate::gateway::SHUTDOWN_MARGIN
    );
    assert!(stuck.await.unwrap_err().is_cancelled());
    drop(pending_upgrade);
}

#[tokio::test(start_paused = true)]
async fn a_session_the_shutdown_aborts_is_counted_as_aborted_and_no_longer_open() {
    let fixture = Fixture::new().await;
    let shared = fixture.gateway.shared();
    // A session, counted open as each is, that would never end.
    let open = shared.metrics.opened();
    let stuck = shared.spawn_session(async move {
        let _open = open;
        std::future::pending::<()>().await;
    });
    assert_eq!(fixture.open_sessions(), 1);

    fixture.gateway.shutdown().await;

    assert!(stuck.await.unwrap_err().is_cancelled());
    assert_eq!(fixture.closes("aborted"), 1);
    assert_eq!(fixture.open_sessions(), 0);
}
