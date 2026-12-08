//! The handshake, the re-authentication and the expiry of a session (spec §6.2, §6.3), on a fake
//! socket and tokio's paused clock, so that each deadline is checked to the instant.

use std::time::Duration;

use axum::extract::ws::Message;
use serde_json::{Value, json};
use tokio::time::Instant;

use crate::close::CloseReason;
use crate::session::{Admission, Ending, Timings};
use crate::tests::fake_socket::start_session;
use crate::tests::fakes::{ALICE, ALICE_EXPIRED, ALICE_EXPIRES_IN, ALICE_LATER, BOB, Fixture};

/// What the wall clock of the tests reads, as an envelope writes it.
const NOW: &str = "2027-01-15T08:00:00.000Z";
/// [`ALICE_EXPIRES_IN`] after it.
const ALICE_EXPIRY: &str = "2027-01-15T08:15:00.000Z";
/// [`crate::tests::fakes::ALICE_LATER_EXPIRES_IN`] after it.
const ALICE_LATER_EXPIRY: &str = "2027-01-15T08:30:00.000Z";

fn auth(token: &str) -> Value {
    json!({ "type": "auth", "token": token })
}

/// The spec's times, but with no ping and no silence limit within the hour, so that a test can
/// wait for a token's expiry with a client that answers nothing.
fn patient() -> Timings {
    Timings {
        ping_every: Duration::from_secs(3600),
        idle: Duration::from_secs(3600),
        ..Timings::SPEC
    }
}

/// The `data.code` of an error event, after checking it is one.
fn error_code(event: &Value) -> &str {
    assert_eq!(event["type"], "error", "{event}");
    event["data"]["code"].as_str().unwrap()
}

#[tokio::test(start_paused = true)]
async fn an_accepted_first_frame_is_answered_ready_with_the_tokens_expiry() {
    let fixture = Fixture::new().await;
    let (mut client, _session) = start_session(&fixture, Admission::Open);

    client.send_json(json!({ "type": "auth", "token": ALICE, "lastEventId": "17-0" }));

    let ready = client.next_json().await;
    assert_eq!(ready["type"], "ready");
    assert_eq!(ready["ts"], NOW);
    assert_eq!(ready["data"], json!({ "expiresAt": ALICE_EXPIRY }));
}

#[tokio::test(start_paused = true)]
async fn no_first_frame_within_5_seconds_is_refused_then_closed_with_4401() {
    let fixture = Fixture::new().await;
    let (mut client, session) = start_session(&fixture, Admission::Open);
    let start = Instant::now();

    let refusal = client.next_json().await;

    assert_eq!(start.elapsed(), Duration::from_secs(5));
    assert_eq!(error_code(&refusal), "UNAUTHENTICATED");
    let (code, reason) = client.next_close().await;
    assert_eq!(code, 4401);
    assert_eq!(reason, CloseReason::Unauthenticated.meaning());
    client.answer_close();
    let ending = session.await.unwrap();
    assert_eq!(ending, Ending::Closed(CloseReason::Unauthenticated));
    assert_eq!(start.elapsed(), Duration::from_secs(5));
}

#[tokio::test(start_paused = true)]
async fn pings_and_pongs_are_no_first_frame() {
    let fixture = Fixture::new().await;
    let (mut client, _session) = start_session(&fixture, Admission::Open);
    let start = Instant::now();

    client.send(Message::Ping("p".into()));
    client.send(Message::Pong("p".into()));

    let refusal = client.next_json().await;
    assert_eq!(start.elapsed(), Duration::from_secs(5));
    assert_eq!(error_code(&refusal), "UNAUTHENTICATED");
}

#[tokio::test(start_paused = true)]
async fn a_first_frame_whose_token_is_refused_is_refused_then_closed_with_4401() {
    for token in ["", "token-of-nobody", ALICE_EXPIRED] {
        let fixture = Fixture::new().await;
        let (mut client, session) = start_session(&fixture, Admission::Open);
        let start = Instant::now();

        client.send_json(auth(token));

        assert_eq!(
            error_code(&client.next_json().await),
            "UNAUTHENTICATED",
            "{token:?}"
        );
        assert_eq!(client.next_close().await.0, 4401, "{token:?}");
        assert_eq!(start.elapsed(), Duration::ZERO, "{token:?}");
        client.answer_close();
        assert_eq!(
            session.await.unwrap(),
            Ending::Closed(CloseReason::Unauthenticated)
        );
    }
}

#[tokio::test(start_paused = true)]
async fn a_first_frame_that_is_not_an_auth_frame_is_refused_then_closed_with_4401() {
    let others = [
        Message::text(r#"{"type":"subscribe","channels":["trends"]}"#),
        Message::text(r#"{"type":"auth"}"#),
        Message::text("{not json"),
        Message::text(r#"{"type":"hello"}"#),
        Message::binary(vec![1, 2, 3]),
    ];
    for frame in others {
        let fixture = Fixture::new().await;
        let (mut client, _session) = start_session(&fixture, Admission::Open);
        let shown = format!("{frame:?}");

        client.send(frame);

        assert_eq!(
            error_code(&client.next_json().await),
            "UNAUTHENTICATED",
            "{shown}"
        );
        assert_eq!(client.next_close().await.0, 4401, "{shown}");
    }
}

#[tokio::test(start_paused = true)]
async fn the_close_waits_2_seconds_for_the_clients_answer_at_most() {
    let fixture = Fixture::new().await;
    let (mut client, session) = start_session(&fixture, Admission::Open);
    client.send_json(auth("token-of-nobody"));
    let _refusal = client.next_json().await;
    let _close = client.next_close().await;
    let closed_at = Instant::now();

    let ending = session.await.unwrap();

    assert_eq!(ending, Ending::Closed(CloseReason::Unauthenticated));
    assert_eq!(closed_at.elapsed(), Timings::SPEC.close_grace);
}

#[tokio::test(start_paused = true)]
async fn the_token_expires_with_token_expired_then_a_close_with_4401() {
    let fixture = Fixture::with(patient(), ALICE_EXPIRES_IN).await;
    let (mut client, session) = start_session(&fixture, Admission::Open);
    client.send_json(auth(ALICE));
    let _ready = client.next_json().await;
    let authenticated_at = Instant::now();

    let expired = client.next_json().await;

    assert_eq!(authenticated_at.elapsed(), ALICE_EXPIRES_IN);
    assert_eq!(error_code(&expired), "TOKEN_EXPIRED");
    assert_eq!(client.next_close().await.0, 4401);
    client.answer_close();
    assert_eq!(
        session.await.unwrap(),
        Ending::Closed(CloseReason::Unauthenticated)
    );
}

#[tokio::test(start_paused = true)]
async fn a_later_token_of_the_same_user_moves_the_expiry_and_is_answered_ready() {
    let fixture = Fixture::with(patient(), ALICE_EXPIRES_IN).await;
    let (mut client, _session) = start_session(&fixture, Admission::Open);
    client.send_json(auth(ALICE));
    let _ready = client.next_json().await;
    let start = Instant::now();
    let ten_minutes = Duration::from_secs(10 * 60);
    tokio::time::advance(ten_minutes).await;
    fixture.clock.advance(time::Duration::minutes(10));

    client.send_json(auth(ALICE_LATER));

    let ready = client.next_json().await;
    assert_eq!(ready["type"], "ready");
    assert_eq!(ready["data"]["expiresAt"], ALICE_LATER_EXPIRY);
    let expired = client.next_json().await;
    assert_eq!(error_code(&expired), "TOKEN_EXPIRED");
    assert_eq!(start.elapsed(), Duration::from_secs(30 * 60));
}

#[tokio::test(start_paused = true)]
async fn a_refused_later_token_is_answered_unauthenticated_and_the_old_expiry_stands() {
    for token in ["token-of-nobody", BOB, ALICE_EXPIRED] {
        let fixture = Fixture::with(patient(), ALICE_EXPIRES_IN).await;
        let (mut client, _session) = start_session(&fixture, Admission::Open);
        client.send_json(auth(ALICE));
        let _ready = client.next_json().await;
        let start = Instant::now();

        client.send_json(auth(token));

        assert_eq!(
            error_code(&client.next_json().await),
            "UNAUTHENTICATED",
            "{token}"
        );
        assert_eq!(start.elapsed(), Duration::ZERO, "{token}");
        let expired = client.next_json().await;
        assert_eq!(error_code(&expired), "TOKEN_EXPIRED", "{token}");
        assert_eq!(start.elapsed(), ALICE_EXPIRES_IN, "{token}");
        assert_eq!(client.next_close().await.0, 4401, "{token}");
    }
}

#[tokio::test(start_paused = true)]
async fn no_frame_the_session_sends_holds_the_token() {
    let secret = "secret-token-7f3a";
    for first in [secret, ALICE] {
        let fixture = Fixture::new().await;
        let (mut client, session) = start_session(&fixture, Admission::Open);
        client.send_json(auth(first));
        client.send_json(auth(secret));
        client.send_json(auth(ALICE));

        let mut sent = Vec::new();
        while let Some(message) = client.next().await {
            if matches!(message, Message::Close(_)) {
                client.answer_close();
            }
            sent.push(format!("{message:?}"));
            if sent.len() == 3 {
                client.hang_up();
            }
        }

        let _ = session.await.unwrap();
        for message in &sent {
            assert!(
                !message.contains(secret) && !message.contains(ALICE),
                "{message}"
            );
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_session_the_node_cannot_serve_is_closed_with_1013_at_once() {
    let fixture = Fixture::new().await;
    let (mut client, session) = start_session(&fixture, Admission::TryAgainLater);

    let (code, reason) = client.next_close().await;

    assert_eq!(code, 1013);
    assert_eq!(reason, CloseReason::TryAgainLater.meaning());
    client.answer_close();
    assert_eq!(
        session.await.unwrap(),
        Ending::Closed(CloseReason::TryAgainLater)
    );
}

#[tokio::test(start_paused = true)]
async fn a_client_that_closes_first_ends_the_session_as_closed_by_the_client() {
    let fixture = Fixture::new().await;
    let (mut client, session) = start_session(&fixture, Admission::Open);
    client.send_json(auth(ALICE));
    let _ready = client.next_json().await;

    client.send(Message::Close(None));
    client.hang_up();

    assert_eq!(session.await.unwrap(), Ending::ClientClosed);
}

#[tokio::test(start_paused = true)]
async fn a_connection_that_breaks_ends_the_session_as_lost() {
    for breaks in [true, false] {
        let fixture = Fixture::new().await;
        let (mut client, session) = start_session(&fixture, Admission::Open);
        client.send_json(auth(ALICE));
        let _ready = client.next_json().await;

        if breaks {
            client.fail(axum::Error::new("connection reset"));
        } else {
            client.hang_up();
        }

        assert_eq!(session.await.unwrap(), Ending::Lost, "breaks: {breaks}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_refusal_that_cannot_be_written_ends_the_session_by_the_deadline_and_the_grace() {
    let fixture = Fixture::new().await;
    let (client, session) = start_session(&fixture, Admission::Open);
    client.stall();
    let start = Instant::now();

    let ending = session.await.unwrap();

    assert_eq!(ending, Ending::Lost);
    assert_eq!(
        start.elapsed(),
        Timings::SPEC.handshake + Timings::SPEC.close_grace
    );
}

#[tokio::test(start_paused = true)]
async fn an_answer_to_a_refused_token_that_cannot_be_written_keeps_to_the_handshakes_time() {
    let fixture = Fixture::new().await;
    let (client, session) = start_session(&fixture, Admission::Open);
    client.stall();
    let start = Instant::now();

    client.send_json(auth("token-of-nobody"));

    assert_eq!(session.await.unwrap(), Ending::Lost);
    assert_eq!(
        start.elapsed(),
        Timings::SPEC.handshake + Timings::SPEC.close_grace
    );
}

#[tokio::test(start_paused = true)]
async fn a_session_the_node_cannot_serve_waits_for_no_answer_to_its_1013() {
    let fixture = Fixture::new().await;
    let (mut client, session) = start_session(&fixture, Admission::TryAgainLater);
    let start = Instant::now();

    assert_eq!(client.next_close().await.0, 1013);

    assert_eq!(
        session.await.unwrap(),
        Ending::Closed(CloseReason::TryAgainLater)
    );
    assert_eq!(start.elapsed(), Duration::ZERO);
}
