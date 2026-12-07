//! A user's events on a real socket, as a client meets them (spec §6.6): an event reaches the
//! client, and a client that comes back with its `lastEventId` gets what it missed, or `resync`
//! when the history no longer holds it.

use std::time::Duration;

use barras_testkit::WebSocketClient;
use serde_json::{Value, json};

use crate::ports::{EventId, FeedEvent};
use crate::tests::fakes::{ALICE, Fixture};
use crate::tests::served::serve;

/// Long enough for anything the gateway sends at once.
const SOON: Duration = Duration::from_secs(5);

/// A client of the gateway at `url`, authenticated as Alice, resuming after `last_event_id`.
async fn connect(url: &str, last_event_id: Option<&str>) -> WebSocketClient {
    let mut client = WebSocketClient::connect(url).await;
    let mut auth = json!({ "type": "auth", "token": ALICE });
    if let Some(id) = last_event_id {
        auth["lastEventId"] = json!(id);
    }
    client.send_json(&auth).await;
    assert_eq!(client.next_json(SOON).await["type"], "ready");
    client
}

/// Appends an event of `kind` to Alice's history and tells the gateway; answers its id.
async fn appended(fixture: &Fixture, kind: &str) -> EventId {
    let id = fixture.history.append(fixture.alice, kind);
    fixture
        .publish(FeedEvent::UserEvent {
            user: fixture.alice,
            id,
        })
        .await;
    id
}

fn id_of(event: &Value) -> String {
    event["id"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn an_event_reaches_the_client_and_a_reconnect_gets_what_it_missed() {
    let fixture = Fixture::new().await;
    let url = serve(&fixture.gateway).await;
    let mut client = connect(&url, None).await;

    let first = appended(&fixture, "plan.changed").await;
    let received = client.next_json(SOON).await;
    assert_eq!(id_of(&received), first.to_string());
    assert_eq!(received["type"], "plan.changed");
    client.close().await;

    let missed = [
        appended(&fixture, "goal.updated").await,
        appended(&fixture, "budget.updated").await,
    ];
    let mut resumed = connect(&url, Some(&first.to_string())).await;

    for id in missed {
        assert_eq!(id_of(&resumed.next_json(SOON).await), id.to_string());
    }
    let live = appended(&fixture, "goal.created").await;
    assert_eq!(id_of(&resumed.next_json(SOON).await), live.to_string());
    resumed.close().await;
}

#[tokio::test]
async fn a_last_event_id_the_history_no_longer_holds_gets_resync() {
    let fixture = Fixture::new().await;
    let url = serve(&fixture.gateway).await;
    let stale = fixture.history.append(fixture.alice, "e0");
    for n in 1..5 {
        fixture.history.append(fixture.alice, &format!("e{n}"));
    }
    fixture.history.trim(fixture.alice, 2);

    let mut client = connect(&url, Some(&stale.to_string())).await;

    let answer = client.next_json(SOON).await;
    assert_eq!(answer["type"], "resync");
    let next = appended(&fixture, "e5").await;
    assert_eq!(id_of(&client.next_json(SOON).await), next.to_string());
    client.close().await;
}

#[tokio::test]
async fn the_events_published_while_the_nodes_subscription_was_down_come_once_it_is_back() {
    let fixture = Fixture::new().await;
    let url = serve(&fixture.gateway).await;
    let mut client = connect(&url, None).await;
    let first = appended(&fixture, "e0").await;
    assert_eq!(id_of(&client.next_json(SOON).await), first.to_string());

    let missed = [
        fixture.history.append(fixture.alice, "e1"),
        fixture.history.append(fixture.alice, "e2"),
    ];
    fixture.publish(FeedEvent::Subscribed).await;

    for id in missed {
        assert_eq!(id_of(&client.next_json(SOON).await), id.to_string());
    }
    client.close().await;
}
