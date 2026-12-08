//! What keeps a session honest (spec §6.4, §6.7, §6.8; plan, refinement 4), on a fake socket and
//! tokio's paused clock: the pings and the close of a silent socket, a frame over the limit,
//! frames the session cannot read, and the channels a client asks for.

use std::time::Duration;

use axum::extract::ws::Message;
use serde_json::{Value, json};
use tokio::time::Instant;
use tokio_tungstenite::tungstenite;
use tokio_tungstenite::tungstenite::error::{CapacityError, ProtocolError};

use crate::close::CloseReason;
use crate::session::{Admission, Ending, Timings};
use crate::tests::fake_socket::{FakeClient, start_session};
use crate::tests::fakes::{ALICE, Fixture, tick};

const PING_EVERY: Duration = Timings::SPEC.ping_every;
const IDLE: Duration = Timings::SPEC.idle;

/// The `data.code` of an error event, after checking it is one.
fn error_code(event: &Value) -> String {
    assert_eq!(event["type"], "error", "{event}");
    event["data"]["code"].as_str().unwrap().to_owned()
}

/// A session of `fixture`'s gateway, authenticated as Alice: the client's end, its task, and
/// the instant it was authenticated.
async fn authenticated(
    fixture: &Fixture,
) -> (FakeClient, tokio::task::JoinHandle<Ending>, Instant) {
    let (mut client, session) = start_session(fixture, Admission::Open);
    client.send_json(json!({ "type": "auth", "token": ALICE }));
    assert_eq!(client.next_json().await["type"], "ready");
    (client, session, Instant::now())
}

/// Sends a frame the session cannot read and returns what it answered: a probe that nothing
/// else was sent before.
async fn probe(client: &mut FakeClient) -> String {
    client.send(Message::text("{"));
    error_code(&client.next_json().await)
}

#[tokio::test(start_paused = true)]
async fn a_ping_goes_out_every_25_seconds() {
    let fixture = Fixture::new().await;
    let (mut client, _session, start) = authenticated(&fixture).await;

    for round in 1..=3 {
        let ping = client.next().await;

        assert!(matches!(ping, Some(Message::Ping(_))), "{ping:?}");
        assert_eq!(start.elapsed(), PING_EVERY * round);
        client.send(Message::Pong(Default::default()));
    }
}

#[tokio::test(start_paused = true)]
async fn a_client_silent_for_60_seconds_is_closed_with_4408() {
    let fixture = Fixture::new().await;
    let (mut client, session, start) = authenticated(&fixture).await;

    assert!(matches!(client.next().await, Some(Message::Ping(_))));
    assert!(matches!(client.next().await, Some(Message::Ping(_))));
    let (code, reason) = client.next_close().await;

    assert_eq!(start.elapsed(), IDLE);
    assert_eq!(code, 4408);
    assert_eq!(reason, CloseReason::Silent.meaning());
    client.answer_close();
    assert_eq!(session.await.unwrap(), Ending::Closed(CloseReason::Silent));
}

#[tokio::test(start_paused = true)]
async fn a_pong_counts_as_a_frame_from_the_client() {
    let fixture = Fixture::new().await;
    let (mut client, _session, start) = authenticated(&fixture).await;
    assert!(matches!(client.next().await, Some(Message::Ping(_))));
    client.send(Message::Pong(Default::default()));
    let ponged_at = start.elapsed();

    assert!(matches!(client.next().await, Some(Message::Ping(_))));
    assert!(matches!(client.next().await, Some(Message::Ping(_))));
    let (code, _) = client.next_close().await;

    assert_eq!(code, 4408);
    assert_eq!(start.elapsed(), ponged_at + IDLE);
}

#[tokio::test(start_paused = true)]
async fn any_frame_from_the_client_counts() {
    let fixture = Fixture::new().await;
    let (mut client, _session, start) = authenticated(&fixture).await;
    assert!(matches!(client.next().await, Some(Message::Ping(_))));
    assert!(matches!(client.next().await, Some(Message::Ping(_))));
    tokio::time::advance(IDLE - PING_EVERY * 2 - Duration::from_secs(1)).await;

    client.send_json(json!({ "type": "subscribe", "channels": ["trends"] }));

    assert_eq!(probe(&mut client).await, "MALFORMED_FRAME");
    let next = client.next().await;
    assert!(matches!(next, Some(Message::Ping(_))), "{next:?}");
    assert_eq!(start.elapsed(), PING_EVERY * 3);
}

#[tokio::test(start_paused = true)]
async fn a_frame_over_the_limit_is_closed_with_1009() {
    let fixture = Fixture::new().await;
    let (mut client, session, _start) = authenticated(&fixture).await;
    let too_long = CapacityError::MessageTooLong {
        size: 16 * 1024 + 1,
        max_size: 16 * 1024,
    };

    client.fail(axum::Error::new(tungstenite::Error::Capacity(too_long)));

    let (code, reason) = client.next_close().await;
    assert_eq!(code, 1009);
    assert_eq!(reason, CloseReason::TooBig.meaning());
    client.answer_close();
    assert_eq!(session.await.unwrap(), Ending::Closed(CloseReason::TooBig));
}

#[tokio::test(start_paused = true)]
async fn any_other_failure_to_read_ends_the_session_without_a_close() {
    let failures = [
        axum::Error::new(tungstenite::Error::Protocol(
            ProtocolError::ResetWithoutClosingHandshake,
        )),
        axum::Error::new(tungstenite::Error::Utf8("not UTF-8".to_owned())),
        axum::Error::new("something else"),
    ];
    for failure in failures {
        let fixture = Fixture::new().await;
        let (mut client, session, _start) = authenticated(&fixture).await;
        let shown = failure.to_string();

        client.fail(failure);

        assert_eq!(session.await.unwrap(), Ending::Lost, "{shown}");
        assert_eq!(client.next().await, None, "{shown}");
    }
}

#[tokio::test(start_paused = true)]
async fn frames_it_cannot_read_are_answered_malformed_frame_and_the_third_in_a_row_closes_with_1008()
 {
    let fixture = Fixture::new().await;
    let (mut client, session, _start) = authenticated(&fixture).await;

    client.send(Message::text("{not json"));
    assert_eq!(error_code(&client.next_json().await), "MALFORMED_FRAME");
    client.send(Message::binary(vec![0x7b, 0x7d]));
    assert_eq!(error_code(&client.next_json().await), "MALFORMED_FRAME");
    client.send(Message::text(r#"{"type":"hello"}"#));
    let third = client.next_json().await;

    assert_eq!(error_code(&third), "MALFORMED_FRAME");
    assert_eq!(third["data"], json!({ "code": "MALFORMED_FRAME" }));
    let (code, reason) = client.next_close().await;
    assert_eq!(code, 1008);
    assert_eq!(reason, CloseReason::Unreadable.meaning());
    client.answer_close();
    assert_eq!(
        session.await.unwrap(),
        Ending::Closed(CloseReason::Unreadable)
    );
}

#[tokio::test(start_paused = true)]
async fn a_frame_it_can_read_starts_the_count_again() {
    let fixture = Fixture::new().await;
    let (mut client, session, _start) = authenticated(&fixture).await;
    for (readable, answer) in [
        (
            json!({ "type": "subscribe", "channels": ["market:"] }),
            "UNKNOWN_CHANNEL",
        ),
        (
            json!({ "type": "unsubscribe", "channels": ["nope"] }),
            "UNKNOWN_CHANNEL",
        ),
        (
            json!({ "type": "auth", "token": "token-of-nobody" }),
            "UNAUTHENTICATED",
        ),
    ] {
        assert_eq!(probe(&mut client).await, "MALFORMED_FRAME");
        assert_eq!(probe(&mut client).await, "MALFORMED_FRAME");

        client.send_json(readable);

        assert_eq!(error_code(&client.next_json().await), answer);
    }
    assert_eq!(probe(&mut client).await, "MALFORMED_FRAME");
    assert_eq!(probe(&mut client).await, "MALFORMED_FRAME");
    client.send_json(json!({ "type": "subscribe", "channels": ["trends"] }));
    assert_eq!(probe(&mut client).await, "MALFORMED_FRAME");
    assert_eq!(probe(&mut client).await, "MALFORMED_FRAME");
    assert!(!session.is_finished());
}

#[tokio::test(start_paused = true)]
async fn a_channel_it_cannot_join_is_answered_with_its_code_and_the_socket_stays() {
    let fixture = Fixture::new().await;
    fixture.quotes.know(tick("BTC-COP", "412", Duration::ZERO));
    let (mut client, session, _start) = authenticated(&fixture).await;
    let fifty_one: Vec<String> = (0..51).map(|n| format!("market:S{n}")).collect();

    client.send_json(json!({ "type": "subscribe", "channels": ["market:BTC-COP", "user:{id}"] }));
    assert_eq!(error_code(&client.next_json().await), "UNKNOWN_CHANNEL");
    client.send_json(json!({ "type": "unsubscribe", "channels": ["nope"] }));
    assert_eq!(error_code(&client.next_json().await), "UNKNOWN_CHANNEL");
    client.send_json(json!({ "type": "subscribe", "channels": fifty_one }));
    assert_eq!(error_code(&client.next_json().await), "TOO_MANY_CHANNELS");

    client.send_json(json!({ "type": "subscribe", "channels": ["market:BTC-COP", "trends"] }));
    assert_eq!(client.next_json().await["type"], "tick");
    client.send_json(json!({ "type": "unsubscribe", "channels": ["trends"] }));

    assert_eq!(probe(&mut client).await, "MALFORMED_FRAME");
    assert!(!session.is_finished());
}

#[tokio::test(start_paused = true)]
async fn a_frame_that_cannot_leave_within_60_seconds_ends_the_session_as_lost() {
    let fixture = Fixture::new().await;
    let (client, session, start) = authenticated(&fixture).await;

    client.stall();

    assert_eq!(session.await.unwrap(), Ending::Lost);
    assert_eq!(start.elapsed(), PING_EVERY + IDLE);
}

#[tokio::test(start_paused = true)]
async fn a_client_may_send_a_burst_of_64_messages_and_the_65th_closes_with_1008() {
    let fixture = Fixture::new().await;
    // Its auth frame was the first.
    let (mut client, session, _start) = authenticated(&fixture).await;
    for _ in 0..62 {
        client.send(Message::Pong(Default::default()));
    }
    assert_eq!(probe(&mut client).await, "MALFORMED_FRAME");

    client.send(Message::Pong(Default::default()));

    let (code, reason) = client.next_close().await;
    assert_eq!(code, 1008);
    assert_eq!(reason, CloseReason::TooManyMessages.meaning());
    client.answer_close();
    assert_eq!(
        session.await.unwrap(),
        Ending::Closed(CloseReason::TooManyMessages)
    );
}

#[tokio::test(start_paused = true)]
async fn the_message_budget_refills_by_one_message_a_second() {
    let fixture = Fixture::new().await;
    let (mut client, _session, _start) = authenticated(&fixture).await;
    for _ in 0..62 {
        client.send(Message::Pong(Default::default()));
    }
    assert_eq!(probe(&mut client).await, "MALFORMED_FRAME");

    tokio::time::advance(Duration::from_secs(3)).await;

    client.send(Message::Pong(Default::default()));
    client.send(Message::Pong(Default::default()));
    assert_eq!(probe(&mut client).await, "MALFORMED_FRAME");
    client.send(Message::Pong(Default::default()));
    assert_eq!(client.next_close().await.0, 1008);
}
