//! The close on shutdown on real sockets (spec §6.9; plan, appendix A.4): every socket gets
//! `Close(1001)`, the shutdown returns once every session has ended, and a socket opened later is
//! closed with 1001 at once.

use std::time::Duration;

use barras_testkit::WebSocketClient;
use serde_json::json;

use crate::tests::fakes::{ALICE, Fixture};
use crate::tests::served::serve;

/// Long enough for anything the gateway sends at once.
const SOON: Duration = Duration::from_secs(5);

#[tokio::test]
async fn every_socket_is_closed_with_1001_on_shutdown() {
    let fixture = Fixture::new().await;
    let url = serve(&fixture.gateway).await;
    let mut clients = Vec::new();
    for _ in 0..5 {
        let mut client = WebSocketClient::connect(&url).await;
        client
            .send_json(&json!({ "type": "auth", "token": ALICE }))
            .await;
        assert_eq!(client.next_json(SOON).await["type"], "ready");
        clients.push(client);
    }
    clients.push(WebSocketClient::connect(&url).await);
    assert_eq!(fixture.open_sessions(), 6);
    let gateway = fixture.gateway.clone();

    let shutdown = tokio::spawn(async move { gateway.shutdown().await });

    for client in &mut clients {
        assert_eq!(client.next_close(SOON).await.code, 1001);
    }
    tokio::time::timeout(SOON, shutdown).await.unwrap().unwrap();
    assert_eq!(fixture.closes("1001"), 6);
    assert_eq!(fixture.open_sessions(), 0);
}

#[tokio::test]
async fn a_socket_opened_after_the_shutdown_is_closed_with_1001() {
    let fixture = Fixture::new().await;
    let url = serve(&fixture.gateway).await;
    fixture.gateway.shutdown().await;

    let mut client = WebSocketClient::connect(&url).await;

    assert_eq!(client.next_close(SOON).await.code, 1001);
}

#[tokio::test]
async fn the_shutdown_waits_for_an_upgrade_whose_limit_is_being_checked() {
    let fixture = Fixture::new().await;
    fixture.limiter.hold();
    let url = serve(&fixture.gateway).await;
    let connecting = tokio::spawn(async move { WebSocketClient::connect(&url).await });
    while fixture.limiter.asked().is_empty() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let gateway = fixture.gateway.clone();
    let shutdown = tokio::spawn(async move { gateway.shutdown().await });
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!shutdown.is_finished());

    fixture.limiter.release();

    let mut client = connecting.await.unwrap();
    assert_eq!(client.next_close(SOON).await.code, 1001);
    tokio::time::timeout(SOON, shutdown).await.unwrap().unwrap();
}
