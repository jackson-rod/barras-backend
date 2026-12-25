//! The realtime gateway of `barras-api` on a real socket (BAR-5 spec §9), each test with a Valkey
//! container of its own, and every event published through the Valkey adapter, as a producer
//! publishes it. The app is the one `build_app` wires and `serve` serves, as the binary does, in
//! the test's process on ports of `127.0.0.1`, with a verifier of the test's own, so that a
//! session can authenticate; two such nodes share one Valkey, as a deployment's do. And the
//! binary itself, as a real process, which lets in a token signed with its keys, refuses any
//! other, and closes every socket with 1001 on SIGTERM. Behind proxies, the limit on upgrades counts the address their `X-Forwarded-For`
//! gives, not the last proxy's (BAR-12 spec §3.5).
//!
//! The gateway closes every socket with 1013 until the node's subscription is up (plan,
//! refinement 3), so a client tries again until it is let in. A client that joins without a
//! `lastEventId` is answered `ready` once its baseline, the history's last id, is read, so every
//! event published after its `ready` reaches it.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // integration test crate: every item is test code

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use barras_adapter_crypto::testing::TestKeys;
use barras_adapter_crypto::{AccessTokenKeys, AccessTokens};
use barras_adapter_http::{ProxyHops, bind};
use barras_adapter_redis::{EventId, EventLog, Tick, Trend, UserEvent, Valkey, ValkeyUrl};
use barras_api::{Dependencies, RunError, build_app, serve};
use barras_identity::ports::AccessTokenIssuer;
use barras_kernel::{Entitlements, FixedTokens, Principal, Role, SessionId, UserId};
use barras_testkit::process::{
    RunningBinary, address_in, describe, is_listening, json_lines, text, with_example_values,
};
use barras_testkit::{
    Close, ConnectError, Received, Refusal, ValkeyContainer, WebSocketClient, closed_port,
};
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::macros::datetime;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio::time::Instant;

const BINARY: &str = env!("CARGO_BIN_EXE_barras-api");

/// Long enough for anything the gateway sends at once, on a busy machine.
const SOON: Duration = Duration::from_secs(10);

/// How long the binary may take to start or to stop before the test fails: far longer than either
/// takes, for an instrumented build on a busy machine.
const PATIENCE: Duration = Duration::from_secs(30);

/// The token the test's verifier knows, as the token of the user the test acts as.
const TOKEN: &str = "token-of-alice";

/// A free port of the loopback interface, which the system picks.
const ANY_PORT: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);

/// Two clients behind the test's proxy, as its `X-Forwarded-For` gives them.
const FIRST_CLIENT: &str = "203.0.113.7";
const SECOND_CLIENT: &str = "198.51.100.9";

/// A client of the container's Valkey, which the node and the test's producer share.
fn valkey_of(container: &ValkeyContainer) -> Valkey {
    Valkey::new(&ValkeyUrl::parse(container.url()).unwrap()).unwrap()
}

/// The app `build_app` wires on a test's Valkey, served by `serve` on two ports of `127.0.0.1`
/// until [`stop`](Self::stop).
struct Node {
    /// The gateway's `ws://` URL.
    url: String,
    stop: oneshot::Sender<()>,
    serving: JoinHandle<Result<(), RunError>>,
}

impl Node {
    /// Serves the app on `valkey`, with a verifier that knows [`TOKEN`] as `user`'s, for an hour.
    async fn start(valkey: &Valkey, user: UserId) -> Self {
        Self::start_behind(valkey, user, ProxyHops::NONE).await
    }

    /// The same, behind `hops` proxies.
    async fn start_behind(valkey: &Valkey, user: UserId, hops: ProxyHops) -> Self {
        let principal = Principal {
            user_id: user,
            session_id: SessionId::parse("0193a5b8-7c2e-7d4f-8a1b-000000000001").unwrap(),
            role: Role::Trader,
            entitlements: Entitlements::lite(),
            expires_at: OffsetDateTime::now_utc() + time::Duration::hours(1),
            signed_in_at: None,
        };
        let dependencies = Dependencies {
            verifier: Arc::new(FixedTokens::new().with(TOKEN, principal)),
            valkey: Some(valkey.clone()),
            proxy_hops: hops,
            ..Dependencies::offline().unwrap()
        };
        let app = build_app(dependencies).unwrap();
        let public = bind("public", ANY_PORT).await.unwrap();
        let internal = bind("internal", ANY_PORT).await.unwrap();
        let url = format!("ws://{}/api/v1/realtime", public.local_addr().unwrap());
        let (stop, stopped) = oneshot::channel::<()>();
        let shutdown = async move {
            // The sender is dropped only once the test is over.
            let _ = stopped.await;
        };
        let serving = tokio::spawn(serve(app, public, internal, shutdown));
        Self { url, stop, serving }
    }

    /// Shuts the node down, as SIGTERM does, and waits until it has stopped.
    async fn stop(self) {
        self.stop.send(()).unwrap();
        self.serving.await.unwrap().unwrap();
    }
}

/// A client of the gateway at `url` that sent `auth`, and the first frame the gateway answered it
/// with, once the node's subscription is up: until then the gateway closes every new socket with
/// 1013, so the client tries again, less and less often, since the limit on upgrades counts
/// each try.
async fn admitted(url: &str, auth: &Value) -> (WebSocketClient, Value) {
    let deadline = Instant::now() + SOON;
    let mut pause = Duration::from_millis(20);
    loop {
        let mut client = WebSocketClient::connect(url).await;
        client.send_json(auth).await;
        match client.next_json_or_close(SOON).await {
            Received::Json(answer) => return (client, answer),
            Received::Close(close) => {
                assert_eq!(close.code, 1013, "{close:?}");
                assert!(
                    Instant::now() < deadline,
                    "the node's subscription was not up within {SOON:?}"
                );
                tokio::time::sleep(pause).await;
                pause = (pause * 2).min(Duration::from_secs(1));
            }
        }
    }
}

/// A client of `node`, authenticated with [`TOKEN`] and resuming after `last_event_id`.
async fn connect(node: &Node, last_event_id: Option<EventId>) -> WebSocketClient {
    let mut auth = json!({ "type": "auth", "token": TOKEN });
    if let Some(id) = last_event_id {
        auth["lastEventId"] = json!(id.to_string());
    }
    let (client, ready) = admitted(&node.url, &auth).await;
    assert_eq!(ready["type"], "ready", "{ready}");
    client
}

/// Appends an event of `kind` to `user`'s history through the adapter, which tells every node;
/// answers its id.
async fn publish(events: &EventLog, user: UserId, kind: &str) -> EventId {
    let event = UserEvent {
        kind: kind.to_owned(),
        at: OffsetDateTime::now_utc(),
        data: json!({ "goalId": "goal-1" }),
    };
    events.append(user, &event).await.unwrap()
}

fn id_of(event: &Value) -> &str {
    event["id"].as_str().unwrap()
}

#[tokio::test]
async fn an_event_reaches_each_client_of_its_user_on_each_node_and_a_reconnect_gets_what_it_missed()
{
    let container = ValkeyContainer::start().await;
    let events = valkey_of(&container).event_log();
    let alice = UserId::generate();
    // Two nodes on one Valkey, as behind a load balancer, each with a client of its own.
    let east = Node::start(&valkey_of(&container), alice).await;
    let west = Node::start(&valkey_of(&container), alice).await;
    // Alice's first login: she has no history yet, so each client starts at none, and her first
    // event is read from the start of her stream.
    let mut phone = connect(&east, None).await;
    let mut tablet = connect(&east, None).await;
    let mut laptop = connect(&west, None).await;

    let first = publish(&events, alice, "plan.changed").await;

    for client in [&mut phone, &mut tablet, &mut laptop] {
        let received = client.next_json(SOON).await;
        assert_eq!(id_of(&received), first.to_string());
        assert_eq!(received["type"], "plan.changed");
        assert_eq!(received["data"], json!({ "goalId": "goal-1" }));
    }
    phone.close().await;
    let missed = [
        publish(&events, alice, "goal.updated").await,
        publish(&events, alice, "budget.updated").await,
    ];
    // Back on the other node, which never had it.
    let mut resumed = connect(&west, Some(first)).await;
    for id in missed {
        assert_eq!(id_of(&resumed.next_json(SOON).await), id.to_string());
    }
    let live = publish(&events, alice, "goal.created").await;
    assert_eq!(id_of(&resumed.next_json(SOON).await), live.to_string());
    for client in [&mut tablet, &mut laptop] {
        for id in [missed[0], missed[1], live] {
            assert_eq!(id_of(&client.next_json(SOON).await), id.to_string());
        }
    }
    for client in [resumed, tablet, laptop] {
        client.close().await;
    }
    east.stop().await;
    west.stop().await;
}

#[tokio::test]
async fn a_last_event_id_the_history_no_longer_holds_gets_resync_then_the_events_after_it() {
    let container = ValkeyContainer::start().await;
    let valkey = valkey_of(&container);
    let events = valkey.event_log();
    let alice = UserId::generate();
    let node = Node::start(&valkey, alice).await;
    let stale = publish(&events, alice, "goal.updated").await;
    publish(&events, alice, "budget.updated").await;
    // What `XADD … MAXLEN ~ 1000` does once a thousand more events have come: the oldest go.
    container.cli(&["XTRIM", &format!("barras:rt:user:{alice}"), "MAXLEN", "1"]);

    let mut client = connect(&node, Some(stale)).await;

    assert_eq!(client.next_json(SOON).await["type"], "resync");
    let next = publish(&events, alice, "plan.changed").await;
    assert_eq!(id_of(&client.next_json(SOON).await), next.to_string());
    client.close().await;
    node.stop().await;
}

/// A tick of `BTC-COP` at `price`, now.
fn tick(price: &str) -> Tick {
    Tick {
        symbol: "BTC-COP".to_owned(),
        at: OffsetDateTime::now_utc(),
        data: json!({ "price": price }),
    }
}

/// The price a tick event of `BTC-COP` carries, after checking it is one.
fn price(event: &Value) -> &str {
    assert_eq!(event["type"], "tick", "{event}");
    assert_eq!(event["data"]["symbol"], "BTC-COP", "{event}");
    event["data"]["quote"]["price"].as_str().unwrap()
}

#[tokio::test]
async fn ticks_reach_a_subscriber_at_most_one_a_second_and_always_the_newest() {
    let container = ValkeyContainer::start().await;
    let valkey = valkey_of(&container);
    let node = Node::start(&valkey, UserId::generate()).await;
    let quotes = valkey.latest_values();
    quotes
        .set_quote(&tick("400"), Duration::from_secs(60))
        .await
        .unwrap();
    let mut client = connect(&node, None).await;
    let subscribe = json!({ "type": "subscribe", "channels": ["market:BTC-COP"] });

    client.send_json(&subscribe).await;

    // The current quote first, then nothing for a second however many ticks come: the newest.
    // Each second's rest begins as a tick goes out, a moment before it arrives here, which a busy
    // machine stretches: the newest values alone show the coalescing, and the bounds below that
    // each tick was held back.
    assert_eq!(price(&client.next_json(SOON).await), "400");
    let current_at = Instant::now();
    for price in ["401", "402", "403", "404", "405"] {
        valkey.publish_tick(&tick(price)).await.unwrap();
    }
    assert_eq!(price(&client.next_json(SOON).await), "405");
    let newest_at = Instant::now();
    assert!(
        newest_at - current_at >= Duration::from_millis(500),
        "{:?}",
        newest_at - current_at
    );
    valkey.publish_tick(&tick("406")).await.unwrap();
    assert_eq!(price(&client.next_json(SOON).await), "406");
    assert!(
        newest_at.elapsed() >= Duration::from_millis(500),
        "{:?}",
        newest_at.elapsed()
    );
    client.close().await;
    node.stop().await;
}

#[tokio::test]
async fn a_new_top_of_the_trends_reaches_its_subscribers_as_its_producer_wrote_it() {
    let container = ValkeyContainer::start().await;
    let valkey = valkey_of(&container);
    let node = Node::start(&valkey, UserId::generate()).await;
    let mut client = connect(&node, None).await;
    let subscribe = json!({ "type": "subscribe", "channels": ["trends"] });
    client.send_json(&subscribe).await;
    // What `barras-ingest` publishes, whose own test pins these fields.
    let top = json!({
        "computedAt": "2026-12-23T20:05:00.123Z",
        "items": [{
            "instrumentId": "01a295e5-e000-7000-8000-0000000a0001",
            "symbol": "BTC-USD",
            "score": 87,
            "rank": 1,
        }],
    });

    // Before or after the node reads the subscription: a new subscriber gets the newest top.
    let trend = Trend {
        at: datetime!(2026-12-23 20:05:00.123 UTC),
        data: top.clone(),
    };
    valkey.publish_trend(&trend).await.unwrap();

    let mut frame = client.next_json(SOON).await;
    assert!(frame["id"].take().is_string());
    assert_eq!(
        frame,
        json!({ "id": null, "type": "trend", "ts": "2026-12-23T20:05:00.123Z", "data": top })
    );
    client.close().await;
    node.stop().await;
}

/// Upgrades to `url` until one is refused, the `n`-th forwarded for the address
/// `forwarded_for(n)` gives, if any: the clients let in, and the refusal. 30 upgrades a minute are
/// let in, counted in windows of Valkey's clock, so the refusal comes by the 31st, or by the 61st
/// when a window ends during the storm.
async fn storm(
    url: &str,
    forwarded_for: impl Fn(usize) -> Option<String>,
) -> (Vec<WebSocketClient>, Refusal) {
    let mut opened = Vec::new();
    let refusal = loop {
        match upgrade(url, forwarded_for(opened.len()).as_deref()).await {
            Ok(client) => opened.push(client),
            Err(ConnectError::Refused(refusal)) => break refusal,
            Err(ConnectError::Failed(error)) => panic!("an upgrade failed: {error}"),
        }
        assert!(opened.len() <= 60, "{} upgrades were let in", opened.len());
    };
    assert!(opened.len() >= 30, "{} upgrades were let in", opened.len());
    (opened, refusal)
}

/// An upgrade to `url`, forwarded for `client` when there is one.
async fn upgrade(url: &str, client: Option<&str>) -> Result<WebSocketClient, ConnectError> {
    let forwarded: Vec<_> = client
        .map(|client| ("x-forwarded-for", client))
        .into_iter()
        .collect();
    WebSocketClient::try_connect_with_headers(url, &forwarded).await
}

/// Whether `refusal` is the limit's: 429 `RATE_LIMITED`.
fn is_rate_limited(refusal: &Refusal) -> bool {
    let envelope: Value = serde_json::from_slice(&refusal.body).unwrap();
    refusal.status == 429 && envelope["error"]["code"] == "RATE_LIMITED"
}

/// The status an upgrade got: 101 when it was let in.
fn status_of(upgrade: &Result<WebSocketClient, ConnectError>) -> u16 {
    match upgrade {
        Ok(_) => 101,
        Err(ConnectError::Refused(refusal)) => refusal.status,
        Err(ConnectError::Failed(error)) => panic!("an upgrade failed: {error}"),
    }
}

#[tokio::test]
async fn an_upgrade_storm_from_one_address_is_answered_429_rate_limited_with_retry_after() {
    let container = ValkeyContainer::start().await;
    let valkey = valkey_of(&container);
    let node = Node::start(&valkey, UserId::generate()).await;

    let (opened, refusal) = storm(&node.url, |_| None).await;

    assert_eq!(refusal.status, 429);
    let retry_after: u64 = refusal.header("retry-after").unwrap().parse().unwrap();
    assert!((1..=60).contains(&retry_after), "{retry_after}");
    assert!(refusal.header("x-request-id").is_some(), "{refusal:?}");
    let envelope: Value = serde_json::from_slice(&refusal.body).unwrap();
    assert_eq!(
        envelope,
        json!({
            "success": false,
            "message": "Too many requests",
            "data": null,
            "code": 429,
            "error": { "code": "RATE_LIMITED" },
        })
    );
    // Gone at once, so that their sessions do not wait for a close the test would not answer.
    drop(opened);
    node.stop().await;
}

/// Asserts that the gateway at `url`, behind one proxy, gives each forwarded address a budget of
/// its own. The first client is refused before and after the second is let in, so that a window
/// ending in between cannot pass for the second client's own budget.
async fn assert_each_forwarded_address_has_a_budget_of_its_own(url: &str) {
    let (_opened, refusal) = storm(url, |_| Some(FIRST_CLIENT.to_owned())).await;
    let second = upgrade(url, Some(SECOND_CLIENT)).await;
    let first_again = upgrade(url, Some(FIRST_CLIENT)).await;

    assert!(is_rate_limited(&refusal), "{refusal:?}");
    assert_eq!(status_of(&second), 101);
    assert_eq!(status_of(&first_again), 429);
}

#[tokio::test]
async fn behind_a_proxy_each_forwarded_address_has_a_budget_of_its_own() {
    let container = ValkeyContainer::start().await;
    let hops = ProxyHops::new(1).unwrap();
    let node = Node::start_behind(&valkey_of(&container), UserId::generate(), hops).await;

    assert_each_forwarded_address_has_a_budget_of_its_own(&node.url).await;

    node.stop().await;
}

// Each upgrade is forwarded for an address of its own: were the header read, none would be
// refused.
#[tokio::test]
async fn with_no_proxy_upgrades_forwarded_for_other_addresses_share_their_peer_s_budget() {
    let container = ValkeyContainer::start().await;
    let node = Node::start(&valkey_of(&container), UserId::generate()).await;

    let (opened, refusal) = storm(&node.url, |n| Some(format!("10.0.0.{n}"))).await;

    assert!(is_rate_limited(&refusal), "{refusal:?}");
    drop(opened);
    node.stop().await;
}

/// The binary with the values of `.env.example`, Valkey at `valkey`, both databases, the mail
/// server and the key sets of Apple and Google at ports where nothing listens, `keys`, `proxy_hops` proxies in front, its logs in
/// JSON and any free port for both addresses, once it logs where it listens; with its gateway's
/// `ws://` URL. No test reaches the local services the file names.
fn start_binary(valkey: &str, proxy_hops: u8, keys: &TestKeys) -> (RunningBinary, String) {
    let database = format!(
        "postgres://barras:barras@127.0.0.1:{}/barras",
        closed_port()
    );
    let binary = with_example_values(BINARY)
        .env("APP_ENV", "staging")
        .env("API_DATABASE_URL", &database)
        .env("API_DATABASE_READ_URL", &database)
        .env("API_VALKEY_URL", valkey)
        .env("API_PROXY_HOPS", proxy_hops.to_string())
        .env("API_ACCESS_TOKEN_KEYS", &keys.access_token_keys)
        .env("API_HMAC_KEY", &keys.hmac_key)
        .env("API_RETENTION_KEY", &keys.retention_key)
        .env("API_DRAFT_KEY", &keys.draft_key)
        .env(
            "API_SMTP_URL",
            format!("smtp://127.0.0.1:{}", closed_port()),
        )
        .env(
            "API_APPLE_KEYS_URL",
            format!("http://127.0.0.1:{}/keys", closed_port()),
        )
        .env(
            "API_GOOGLE_KEYS_URL",
            format!("http://127.0.0.1:{}/keys", closed_port()),
        )
        .env("API_BIND_ADDR", "127.0.0.1:0")
        .env("API_INTERNAL_BIND_ADDR", "127.0.0.1:0")
        .spawn();
    let Some(listening) = binary.wait_for_line(is_listening, PATIENCE) else {
        let output = binary.terminate(PATIENCE);
        panic!(
            "the binary did not log where it listens: {}",
            describe(&output)
        );
    };
    let public = address_in(&listening, "public_addr");
    (binary, format!("ws://{public}/api/v1/realtime"))
}

/// What the gateway at `url` answers a first frame with `token`, once the node's subscription is
/// up, when it refuses it: the event it sends, then its close.
async fn refused(url: &str, token: &str) -> (Value, Close) {
    let auth = json!({ "type": "auth", "token": token });
    let (mut client, refusal) = admitted(url, &auth).await;
    let close = client.next_close(SOON).await;
    (refusal, close)
}

// The binary verifies with the keys of its configuration (BAR-15 plan, task 22).
#[tokio::test]
async fn the_binary_lets_in_a_token_signed_with_its_keys() {
    let container = ValkeyContainer::start().await;
    let keys = TestKeys::generate();
    let (binary, url) = start_binary(container.url(), 0, &keys);
    let tokens = AccessTokens::new(AccessTokenKeys::parse(&keys.access_token_keys).unwrap());
    let now = OffsetDateTime::now_utc();
    let issued = tokens
        .issue(
            UserId::generate(),
            SessionId::generate(),
            Role::Trader,
            Entitlements::lite(),
            now,
            now,
        )
        .unwrap();

    let (client, ready) = admitted(&url, &json!({ "type": "auth", "token": issued.token })).await;
    drop(client);
    let output = binary.terminate(PATIENCE);

    assert_eq!(ready["type"], "ready", "{ready}");
    assert_eq!(output.status.code(), Some(0), "{}", describe(&output));
    assert!(
        !text(&output.stdout).contains(&issued.token),
        "{}",
        describe(&output)
    );
}

#[tokio::test]
async fn the_binary_refuses_a_token_not_signed_with_its_keys_with_close_4401() {
    let container = ValkeyContainer::start().await;
    let (binary, url) = start_binary(container.url(), 0, &TestKeys::generate());

    let (refusal, close) = refused(&url, TOKEN).await;
    let output = binary.terminate(PATIENCE);

    assert_eq!(refusal["type"], "error", "{refusal}");
    assert_eq!(refusal["data"], json!({ "code": "UNAUTHENTICATED" }));
    assert_eq!(close.code, 4401);
    assert_eq!(output.status.code(), Some(0), "{}", describe(&output));
    assert!(
        !text(&output.stdout).contains(TOKEN),
        "{}",
        describe(&output)
    );
}

// The binary reads the number of proxies from its configuration, as the wiring hands it in.
#[tokio::test]
async fn the_binary_behind_a_proxy_gives_each_forwarded_address_a_budget_of_its_own() {
    let container = ValkeyContainer::start().await;
    let (binary, url) = start_binary(container.url(), 1, &TestKeys::generate());

    assert_each_forwarded_address_has_a_budget_of_its_own(&url).await;

    let output = binary.terminate(PATIENCE);
    assert_eq!(output.status.code(), Some(0), "{}", describe(&output));
}

#[tokio::test]
async fn sigterm_closes_every_socket_of_the_binary_with_1001_and_it_exits_with_status_0() {
    const SOCKETS: usize = 5;
    let container = ValkeyContainer::start().await;
    let (binary, url) = start_binary(container.url(), 0, &TestKeys::generate());
    // A refusal says the node's subscription is up, so the sockets after it are let in, and wait
    // for their first frame.
    let (_, close) = refused(&url, TOKEN).await;
    assert_eq!(close.code, 4401);
    let mut clients = Vec::new();
    for _ in 0..SOCKETS {
        clients.push(WebSocketClient::connect(&url).await);
    }

    // On a thread of its own, so that each client answers its close meanwhile, as a client does.
    let signalled_at = Instant::now();
    let stopping = tokio::task::spawn_blocking(move || binary.terminate(PATIENCE));
    let mut codes = Vec::new();
    for client in &mut clients {
        codes.push(client.next_close(SOON).await.code);
    }
    let output = stopping.await.unwrap();
    let stopped_in = signalled_at.elapsed();

    assert_eq!(codes, [1001; SOCKETS]);
    assert_eq!(output.status.code(), Some(0), "{}", describe(&output));
    // Within the drain's 10 seconds.
    assert!(stopped_in < Duration::from_secs(10), "{stopped_in:?}");
    let lines = json_lines(&output.stdout);
    let messages: Vec<&str> = lines
        .iter()
        .map(|line| line["fields"]["message"].as_str().unwrap())
        .collect();
    assert!(
        messages.ends_with(&["shutting down", "stopped"]),
        "{messages:?}"
    );
}
