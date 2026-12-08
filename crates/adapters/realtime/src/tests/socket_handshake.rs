//! The upgrade and the handshake on a real socket, as a client meets them (spec §6.1 to §6.3;
//! plan, refinement 3): the rate limit's 429 before the upgrade, the close with 1013 of a node
//! that cannot serve or holds as many websockets as it takes, and the first frame's
//! authentication, its renewal and its expiry.

use std::net::{IpAddr, Ipv4Addr};
use std::time::Duration;

use barras_testkit::{ConnectError, WebSocketClient};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::Instant;

use crate::session::{Limits, Timings};
use crate::tests::fakes::{ALICE, ALICE_LATER, BOB, Fixture, LimiterAnswer};
use crate::tests::served::serve;

/// Long enough for anything the gateway sends at once.
const SOON: Duration = Duration::from_secs(5);

/// How long Alice's first token lives in the tests that wait for its expiry.
const SHORT_LIFE: Duration = Duration::from_millis(400);

fn auth(token: &str) -> Value {
    json!({ "type": "auth", "token": token })
}

/// The `data.code` of an error event, after checking it is one.
fn error_code(event: &Value) -> &str {
    assert_eq!(event["type"], "error", "{event}");
    event["data"]["code"].as_str().unwrap()
}

#[tokio::test]
async fn an_accepted_first_frame_is_answered_ready() {
    let fixture = Fixture::new().await;
    let url = serve(&fixture.gateway).await;
    let mut client = WebSocketClient::connect(&url).await;

    client.send_json(&auth(ALICE)).await;

    let ready = client.next_json(SOON).await;
    assert_eq!(ready["type"], "ready");
    assert_eq!(ready["data"]["expiresAt"], "2027-01-15T08:15:00.000Z");
    assert_eq!(fixture.limiter.asked(), [IpAddr::V4(Ipv4Addr::LOCALHOST)]);
    client.close().await;
}

#[tokio::test]
async fn a_refused_token_is_answered_unauthenticated_then_closed_with_4401() {
    let fixture = Fixture::new().await;
    let url = serve(&fixture.gateway).await;
    let mut client = WebSocketClient::connect(&url).await;

    client.send_json(&auth("token-of-nobody")).await;

    assert_eq!(error_code(&client.next_json(SOON).await), "UNAUTHENTICATED");
    let close = client.next_close(SOON).await;
    assert_eq!(close.code, 4401);
}

#[tokio::test]
async fn a_client_silent_past_the_handshake_is_answered_unauthenticated_then_closed_with_4401() {
    let handshake = Duration::from_millis(200);
    let timings = Timings {
        handshake,
        ..Timings::SPEC
    };
    let fixture = Fixture::with(timings, SHORT_LIFE).await;
    let url = serve(&fixture.gateway).await;
    let start = Instant::now();
    let mut client = WebSocketClient::connect(&url).await;

    let refusal = client.next_json(SOON).await;

    assert!(start.elapsed() >= handshake, "{:?}", start.elapsed());
    assert_eq!(error_code(&refusal), "UNAUTHENTICATED");
    assert_eq!(client.next_close(SOON).await.code, 4401);
}

#[tokio::test]
async fn the_token_expires_with_token_expired_then_a_close_with_4401() {
    let fixture = Fixture::with(Timings::SPEC, SHORT_LIFE).await;
    let url = serve(&fixture.gateway).await;
    let mut client = WebSocketClient::connect(&url).await;
    let start = Instant::now();
    client.send_json(&auth(ALICE)).await;
    let _ready = client.next_json(SOON).await;

    let expired = client.next_json(SOON).await;

    assert!(start.elapsed() >= SHORT_LIFE, "{:?}", start.elapsed());
    assert_eq!(error_code(&expired), "TOKEN_EXPIRED");
    assert_eq!(client.next_close(SOON).await.code, 4401);
}

#[tokio::test]
async fn a_later_token_of_the_same_user_keeps_the_socket_past_the_first_expiry() {
    let fixture = Fixture::with(Timings::SPEC, SHORT_LIFE).await;
    let url = serve(&fixture.gateway).await;
    let mut client = WebSocketClient::connect(&url).await;
    client.send_json(&auth(ALICE)).await;
    let _ready = client.next_json(SOON).await;

    client.send_json(&auth(ALICE_LATER)).await;

    let renewed = client.next_json(SOON).await;
    assert_eq!(renewed["type"], "ready");
    assert_eq!(renewed["data"]["expiresAt"], "2027-01-15T08:30:00.000Z");
    tokio::time::sleep(SHORT_LIFE * 2).await;
    client.send_json(&auth(ALICE_LATER)).await;
    let alive = client.next_json(SOON).await;
    assert_eq!(alive["type"], "ready", "{alive}");
    client.close().await;
}

#[tokio::test]
async fn a_later_token_of_another_user_is_refused_and_the_old_expiry_stands() {
    let fixture = Fixture::with(Timings::SPEC, SHORT_LIFE).await;
    let url = serve(&fixture.gateway).await;
    let mut client = WebSocketClient::connect(&url).await;
    let start = Instant::now();
    client.send_json(&auth(ALICE)).await;
    let _ready = client.next_json(SOON).await;

    client.send_json(&auth(BOB)).await;

    assert_eq!(error_code(&client.next_json(SOON).await), "UNAUTHENTICATED");
    let expired = client.next_json(SOON).await;
    assert!(start.elapsed() >= SHORT_LIFE, "{:?}", start.elapsed());
    assert_eq!(error_code(&expired), "TOKEN_EXPIRED");
    assert_eq!(client.next_close(SOON).await.code, 4401);
}

#[tokio::test]
async fn a_peer_over_the_limit_gets_a_bare_429_with_retry_after_in_whole_seconds() {
    for (retry_after, header) in [
        (Duration::from_millis(1500), "2"),
        (Duration::from_secs(30), "30"),
    ] {
        let fixture = Fixture::new().await;
        fixture.limiter.answer(LimiterAnswer::Limit(retry_after));
        let url = serve(&fixture.gateway).await;

        let refused = WebSocketClient::try_connect(&url).await;

        let Err(ConnectError::Refused(refusal)) = refused else {
            panic!("not refused: {:?}", refused.err());
        };
        assert_eq!(refusal.status, 429);
        assert_eq!(refusal.header("retry-after"), Some(header));
        assert!(refusal.body.is_empty(), "{:?}", refusal.body);
    }
}

#[tokio::test]
async fn a_limit_that_cannot_be_checked_lets_the_upgrade_through_and_closes_with_1013() {
    for answer in [LimiterAnswer::Unavailable, LimiterAnswer::Failed] {
        let fixture = Fixture::new().await;
        fixture.limiter.answer(answer);
        let url = serve(&fixture.gateway).await;
        let mut client = WebSocketClient::connect(&url).await;

        let close = client.next_close(SOON).await;

        assert_eq!(close.code, 1013, "{answer:?}");
    }
}

#[tokio::test]
async fn a_node_whose_subscription_is_not_up_closes_with_1013_until_it_is() {
    let fixture = Fixture::unsubscribed(Timings::SPEC, SHORT_LIFE);
    let url = serve(&fixture.gateway).await;
    let mut early = WebSocketClient::connect(&url).await;
    assert_eq!(early.next_close(SOON).await.code, 1013);

    fixture
        .feed
        .send(crate::ports::FeedEvent::Subscribed)
        .unwrap();
    fixture.subscribed().await;

    let mut client = WebSocketClient::connect(&url).await;
    client.send_json(&auth(ALICE)).await;
    assert_eq!(client.next_json(SOON).await["type"], "ready");
    client.close().await;
}

#[tokio::test]
async fn a_node_whose_feed_ended_closes_with_1013() {
    let Fixture { gateway, feed, .. } = Fixture::new().await;
    let mut subscribed = gateway.shared().subscribed.subscribe();
    drop(feed);
    subscribed.wait_for(|up| !*up).await.unwrap();
    let url = serve(&gateway).await;

    let mut client = WebSocketClient::connect(&url).await;

    assert_eq!(client.next_close(SOON).await.code, 1013);
}

#[tokio::test]
async fn a_request_that_is_no_upgrade_is_refused_before_the_limit_counts_it() {
    let fixture = Fixture::new().await;
    let url = serve(&fixture.gateway).await;
    let address = url.trim_start_matches("ws://").split('/').next().unwrap();
    let mut stream = TcpStream::connect(address).await.unwrap();

    stream
        .write_all(b"GET /api/v1/realtime HTTP/1.1\r\nHost: barras\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();

    let mut answer = String::new();
    stream.read_to_string(&mut answer).await.unwrap();
    assert!(answer.starts_with("HTTP/1.1 400 "), "{answer}");
    assert_eq!(fixture.limiter.asked(), Vec::<IpAddr>::new());
}

#[tokio::test]
async fn a_node_whose_subscription_dropped_refuses_new_sockets_until_it_is_back_and_keeps_the_open_ones()
 {
    let fixture = Fixture::new().await;
    let url = serve(&fixture.gateway).await;
    let mut open = WebSocketClient::connect(&url).await;
    open.send_json(&auth(ALICE)).await;
    assert_eq!(open.next_json(SOON).await["type"], "ready");

    fixture.publish(crate::ports::FeedEvent::Dropped).await;

    let mut refused = WebSocketClient::connect(&url).await;
    assert_eq!(refused.next_close(SOON).await.code, 1013);
    open.send_json(&auth(ALICE_LATER)).await;
    assert_eq!(open.next_json(SOON).await["type"], "ready");
    fixture.publish(crate::ports::FeedEvent::Subscribed).await;
    let mut admitted = WebSocketClient::connect(&url).await;
    admitted.send_json(&auth(BOB)).await;
    assert_eq!(admitted.next_json(SOON).await["type"], "ready");
    admitted.close().await;
    open.close().await;
}

#[tokio::test]
async fn a_node_whose_feed_ended_closes_its_open_sockets_with_1013() {
    let Fixture { gateway, feed, .. } = Fixture::new().await;
    let url = serve(&gateway).await;
    let mut open = WebSocketClient::connect(&url).await;
    open.send_json(&auth(ALICE)).await;
    assert_eq!(open.next_json(SOON).await["type"], "ready");

    drop(feed);

    assert_eq!(open.next_close(SOON).await.code, 1013);
}

#[tokio::test]
async fn past_the_nodes_ceiling_an_upgrade_is_closed_with_1013_until_a_place_is_free() {
    let limits = Limits {
        sockets: 2,
        ..Limits::SPEC
    };
    let fixture = Fixture::with_limits(Timings::SPEC, limits).await;
    let url = serve(&fixture.gateway).await;
    // Neither authenticates, as the sockets of a flood would not: each holds a place all the same.
    let first = WebSocketClient::connect(&url).await;
    let _second = WebSocketClient::connect(&url).await;

    let mut past = WebSocketClient::connect(&url).await;

    assert_eq!(past.next_close(SOON).await.code, 1013);
    first.close().await;
    let deadline = Instant::now() + SOON;
    while fixture.open_sessions() > 1 {
        assert!(Instant::now() < deadline, "the first session did not end");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let mut admitted = WebSocketClient::connect(&url).await;
    admitted.send_json(&auth(ALICE)).await;
    assert_eq!(admitted.next_json(SOON).await["type"], "ready");
    admitted.close().await;
}

#[tokio::test]
async fn a_limit_that_cannot_be_checked_falls_back_to_one_counted_on_the_node() {
    let fixture = Fixture::new().await;
    fixture.limiter.answer(LimiterAnswer::Unavailable);
    let url = serve(&fixture.gateway).await;

    for _ in 0..30 {
        let mut client = WebSocketClient::connect(&url).await;
        assert_eq!(client.next_close(SOON).await.code, 1013);
    }

    let refused = WebSocketClient::try_connect(&url).await;
    let Err(ConnectError::Refused(refusal)) = refused else {
        panic!("not refused: {:?}", refused.err());
    };
    assert_eq!(refusal.status, 429);
    let retry_after: u64 = refusal.header("retry-after").unwrap().parse().unwrap();
    assert!((1..=60).contains(&retry_after), "{retry_after}");
}
