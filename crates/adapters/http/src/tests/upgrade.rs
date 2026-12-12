//! The realtime route (spec §4.4, §6.1): one route beside the documented ones, which no
//! operation describes, served through every layer of the stack at the path of its description.
//! On a real socket, written by hand as a websocket client writes it: the 101 carries the request
//! id, is logged and counted under the route's path, and survives the request's time limit, even
//! when `Accept-Encoding` refuses every encoding (plan, refinement 2). In process: what is not an
//! upgrade gets an envelope, only GET and HEAD reach the route, and the route guard lets it
//! through. On a socket and in process, its handler is handed the client's address: the peer's,
//! or behind proxies the one their `X-Forwarded-For` gives (BAR-12 spec §3.5). And `build`
//! refuses an app that cannot serve it as one route under `/api/v1`, with no parameter, beside the
//! documented ones.

use std::net::SocketAddr;
use std::time::Duration;

use axum::body::Body;
use axum::extract::{ConnectInfo, Request};
use axum::http::header::{CONNECTION, SEC_WEBSOCKET_KEY, SEC_WEBSOCKET_VERSION, UPGRADE};
use axum::http::{HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get};
use hyper::upgrade::OnUpgrade;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::Instant;
use tracing::Level;

use super::support::{assert_error, fixture_metrics, fixture_routes, logged_json};
use crate::middleware::REQUEST_TIME_LIMIT;
use crate::testing::{TestClient, TestRequest};
use crate::{ApiError, HttpApp, Metrics, ProxyHops, RealtimeDescription, bind, serve_api};

/// Where the realtime gateway's route is served.
const DOOR: &str = "/api/v1/realtime";

/// The header with which the door of [`reached`] answers.
const REACHED: &str = "x-fixture-reached";

/// The header with which the door of [`peer`] answers.
const PEER: &str = "x-fixture-peer";

/// The headers with which a client asks for a websocket upgrade.
const ASKS_FOR_WEBSOCKET: &str = "Connection: Upgrade\r\nUpgrade: websocket\r\n";

/// The status with which axum 0.8.9's websocket extractor (`WebSocketUpgrade`) refuses
/// `request`; `None` for a request it takes. It takes a GET whose first `Connection` value holds
/// `upgrade` anywhere, in any case, as `Upgraded` and `x-upgrade` do; whose first `Upgrade` value
/// is `websocket`, in any case; with a `Sec-WebSocket-Key`, a first `Sec-WebSocket-Version` of
/// `13`, and the connection's `OnUpgrade`, which only hyper gives.
fn refusal_of(request: &Request) -> Option<StatusCode> {
    let first = |name| request.headers().get(name).map(HeaderValue::as_bytes);
    let is = |name, expected: &str| {
        first(name).is_some_and(|value| value.eq_ignore_ascii_case(expected.as_bytes()))
    };
    let lists_upgrade = first(CONNECTION)
        .and_then(|value| std::str::from_utf8(value).ok())
        .is_some_and(|value| value.to_ascii_lowercase().contains("upgrade"));
    let handshake = lists_upgrade
        && is(UPGRADE, "websocket")
        && first(SEC_WEBSOCKET_KEY).is_some()
        && is(SEC_WEBSOCKET_VERSION, "13");
    if request.method() != Method::GET {
        Some(StatusCode::METHOD_NOT_ALLOWED)
    } else if !handshake {
        Some(StatusCode::BAD_REQUEST)
    } else if request.extensions().get::<OnUpgrade>().is_none() {
        Some(StatusCode::UPGRADE_REQUIRED)
    } else {
        None
    }
}

/// The door of these tests, as the gateway's handler behaves on the wire: a request that axum's
/// websocket extractor takes gets a 101, then has every byte it sends echoed back; any other
/// gets the extractor's bare refusal, which the safety net makes an envelope.
async fn echo(mut request: Request) -> Response {
    if let Some(refusal) = refusal_of(&request) {
        return refusal.into_response();
    }
    let upgrade = hyper::upgrade::on(&mut request);
    tokio::spawn(async move {
        let Ok(upgraded) = upgrade.await else {
            return;
        };
        let (mut reader, mut writer) = tokio::io::split(TokioIo::new(upgraded));
        let _ = tokio::io::copy(&mut reader, &mut writer).await;
    });
    Response::builder()
        .status(StatusCode::SWITCHING_PROTOCOLS)
        .header(CONNECTION, "upgrade")
        .header(UPGRADE, "websocket")
        .body(Body::empty())
        .unwrap()
}

/// A door that every method reaches, as a route built with `any` is, and that says so.
async fn reached() -> Response {
    ([(REACHED, "yes")], StatusCode::OK).into_response()
}

/// A door that answers with the client's address it is handed, by which the gateway's rate limit
/// counts connections (spec §6.1).
async fn peer(ConnectInfo(peer): ConnectInfo<SocketAddr>) -> Response {
    ([(PEER, peer.to_string())], StatusCode::OK).into_response()
}

/// What the gateway says of itself, its route at `path`: the path alone.
fn described_at(path: &str) -> RealtimeDescription {
    RealtimeDescription {
        path: path.to_owned(),
        channels: Vec::new(),
        client_frames: Vec::new(),
        close_codes: Vec::new(),
        error_codes: Vec::new(),
    }
}

/// The fixture app, with the echo door, recording what it answers in `metrics`.
fn app_with_door(metrics: Metrics) -> HttpApp {
    HttpApp::builder(metrics)
        .routes(fixture_routes())
        .realtime(get(echo), Vec::new(), described_at(DOOR))
        .build()
        .unwrap()
}

/// The fixture app, with the door of [`peer`].
fn app_with_peer_door() -> HttpApp {
    HttpApp::builder(fixture_metrics())
        .routes(fixture_routes())
        .realtime(get(peer), Vec::new(), described_at(DOOR))
        .build()
        .unwrap()
}

/// The fixture app, with the door of [`peer`], behind `hops` proxies.
fn app_with_peer_door_behind(hops: u8) -> HttpApp {
    HttpApp::builder(fixture_metrics())
        .proxy_hops(ProxyHops::new(hops).unwrap())
        .routes(fixture_routes())
        .realtime(get(peer), Vec::new(), described_at(DOOR))
        .build()
        .unwrap()
}

/// The address of `app`, served on real sockets until the test ends.
async fn served(app: HttpApp) -> SocketAddr {
    let any_port = SocketAddr::from(([127, 0, 0, 1], 0));
    let public = bind("public", any_port).await.unwrap();
    let internal = bind("internal", any_port).await.unwrap();
    let addr = public.local_addr().unwrap();
    tokio::spawn(serve_api(app, public, internal, std::future::pending()));
    addr
}

/// The request a websocket client sends to the door, with `headers`, each line ending in CRLF.
fn handshake(headers: &str) -> String {
    format!(
        "GET {DOOR} HTTP/1.1\r\nHost: barras\r\nSec-WebSocket-Version: 13\r\n\
         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n{headers}\r\n"
    )
}

/// Sends `request` on a new connection to `addr`, and reads the head of the answer: the
/// connection, still open, and the head's text. It reads a byte at a time, so that nothing
/// after the head is taken from the connection.
async fn exchange(addr: SocketAddr, request: &str) -> (TcpStream, String) {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        let byte = stream.read_u8().await.unwrap_or_else(|error| {
            let head = String::from_utf8_lossy(&head);
            panic!("the connection ended in the head ({error}): {head}")
        });
        head.push(byte);
    }
    (stream, String::from_utf8(head).unwrap())
}

/// What the upgraded `stream` sends back once `text` is written to it.
async fn echoed(stream: &mut TcpStream, text: &str) -> String {
    stream.write_all(text.as_bytes()).await.unwrap();
    let mut echo = vec![0; text.len()];
    stream.read_exact(&mut echo).await.unwrap();
    String::from_utf8(echo).unwrap()
}

/// The problems `build` gives for an app with the fixture routes and the realtime gateway given
/// once for each of `paths`, its route there.
fn problems_with_doors(paths: &[&str]) -> Vec<String> {
    let builder = HttpApp::builder(fixture_metrics()).routes(fixture_routes());
    let builder = paths.iter().fold(builder, |builder, path| {
        builder.realtime(get(echo), Vec::new(), described_at(path))
    });
    let Err(error) = builder.build() else {
        panic!("an app with realtime routes at {paths:?} was built");
    };
    error.problems().to_vec()
}

#[tokio::test]
async fn an_upgrade_gets_its_101_with_its_request_id_logged_and_counted_under_its_path() {
    let metrics = fixture_metrics();
    let addr = served(app_with_door(metrics.clone())).await;
    let request = handshake(&format!(
        "{ASKS_FOR_WEBSOCKET}X-Request-Id: door-probe-1\r\n"
    ));

    let ((mut stream, head), lines) = logged_json(Level::INFO, exchange(addr, &request)).await;

    assert!(
        head.starts_with("HTTP/1.1 101 Switching Protocols\r\n"),
        "{head}"
    );
    assert!(
        head.contains("\r\nx-request-id: door-probe-1\r\n"),
        "{head}"
    );
    assert_eq!(echoed(&mut stream, "hello").await, "hello");
    let finished: Vec<&Value> = lines
        .iter()
        .filter(|line| line["fields"]["message"] == "request finished")
        .collect();
    assert_eq!(finished.len(), 1, "{lines:?}");
    assert_eq!(finished[0]["fields"]["status"], 101);
    assert_eq!(
        finished[0]["spans"],
        json!([{ "name": "request", "method": "GET", "path": DOOR, "request_id": "door-probe-1" }])
    );
    let text = metrics.render().unwrap();
    let counted = r#"http_requests_total{method="GET",path="/api/v1/realtime",status="101"} 1"#;
    assert!(text.contains(counted), "{text}");
}

// The paused clock moves on whenever the runtime has nothing else to do, so the wait past the
// limit takes no time at all.
#[tokio::test(start_paused = true)]
async fn the_request_time_limit_never_cuts_an_upgraded_socket() {
    let addr = served(app_with_door(fixture_metrics())).await;
    let (mut stream, head) = exchange(addr, &handshake(ASKS_FOR_WEBSOCKET)).await;
    assert!(head.starts_with("HTTP/1.1 101 "), "{head}");
    let upgraded = Instant::now();

    tokio::time::sleep(REQUEST_TIME_LIMIT + Duration::from_secs(1)).await;

    assert!(upgraded.elapsed() > REQUEST_TIME_LIMIT);
    assert_eq!(echoed(&mut stream, "still here").await, "still here");
}

#[tokio::test]
async fn an_upgrade_whose_accept_encoding_refuses_every_encoding_still_gets_its_101() {
    let addr = served(app_with_door(fixture_metrics())).await;
    // The second spells each header as some clients do: other tokens, other cases.
    let asking = [
        ASKS_FOR_WEBSOCKET,
        "connection: keep-alive, UPGRADE\r\nupgrade: WebSocket\r\n",
    ];

    for asks in asking {
        for refusal in ["identity;q=0", "*;q=0"] {
            let request = handshake(&format!("{asks}Accept-Encoding: {refusal}\r\n"));

            let (mut stream, head) = exchange(addr, &request).await;

            assert!(
                head.starts_with("HTTP/1.1 101 "),
                "{asks:?} {refusal}: {head}"
            );
            assert_eq!(echoed(&mut stream, "hello").await, "hello", "{refusal}");
        }
    }
}

// axum's extractor takes any first `Connection` value that holds `upgrade`, and hyper upgrades
// every request with an `Upgrade` header, so each of these is an upgrade. Behind a 406, the ones
// with `close` would still get a working session (plan, appendix A.3).
#[tokio::test]
async fn an_upgrade_the_extractor_takes_gets_its_101_whatever_its_connection_header_says() {
    let addr = served(app_with_door(fixture_metrics())).await;
    let connections = [
        "upgraded",
        "Upgraded, close",
        "keep-alive upgrade, close",
        "close, x-upgrade",
    ];

    for connection in connections {
        let request = handshake(&format!(
            "Connection: {connection}\r\nUpgrade: websocket\r\nAccept-Encoding: identity;q=0\r\n"
        ));

        let (mut stream, head) = exchange(addr, &request).await;

        assert!(head.starts_with("HTTP/1.1 101 "), "{connection}: {head}");
        assert_eq!(echoed(&mut stream, "hello").await, "hello", "{connection}");
    }
}

#[tokio::test]
async fn what_is_not_an_upgrade_gets_an_envelope_and_passes_the_route_guard() {
    let client = TestClient::new(&app_with_door(fixture_metrics()));

    let plain = client
        .send(TestRequest::new("GET", DOOR).header("x-request-id", "door-probe-2"))
        .await;
    let posted = client.send(TestRequest::new("POST", DOOR)).await;

    assert_error(&plain, 400, ApiError::MALFORMED_REQUEST);
    assert_eq!(plain.header("x-request-id"), Some("door-probe-2"));
    let served = plain.matched_route().unwrap();
    assert_eq!(
        (served.method.as_str(), served.template.as_str()),
        ("GET", DOOR)
    );
    assert_error(&posted, 405, ApiError::METHOD_NOT_ALLOWED);
    assert_eq!(posted.header("allow"), Some("GET,HEAD"));
}

#[tokio::test]
#[should_panic(expected = "GET /api/v1/hidden served the request")]
async fn beside_the_realtime_route_a_route_the_document_lacks_still_fails_the_test() {
    let app = HttpApp::builder(fixture_metrics())
        .routes(fixture_routes())
        .realtime(get(echo), Vec::new(), described_at(DOOR))
        .undocumented_route("/hidden", get(echo))
        .build()
        .unwrap();

    TestClient::new(&app).get("/api/v1/hidden").await;
}

#[tokio::test]
async fn on_a_socket_the_door_is_handed_the_address_of_the_peer() {
    let addr = served(app_with_peer_door()).await;

    let (stream, head) = exchange(
        addr,
        &format!("GET {DOOR} HTTP/1.1\r\nHost: barras\r\n\r\n"),
    )
    .await;

    let peer = stream.local_addr().unwrap();
    assert!(head.starts_with("HTTP/1.1 200 OK\r\n"), "{head}");
    assert!(head.contains(&format!("\r\n{PEER}: {peer}\r\n")), "{head}");
}

// No connection carries a request sent in process, so the test client hands it one address.
#[tokio::test]
async fn in_process_the_door_is_handed_the_loopback_address() {
    let client = TestClient::new(&app_with_peer_door());

    let response = client.get(DOOR).await;

    assert_eq!(response.status, 200);
    assert_eq!(response.header(PEER), Some("127.0.0.1:0"));
}

#[tokio::test]
async fn on_a_socket_behind_a_proxy_the_door_is_handed_the_address_it_forwards() {
    let addr = served(app_with_peer_door_behind(1)).await;

    let (_stream, head) = exchange(
        addr,
        &format!(
            "GET {DOOR} HTTP/1.1\r\nHost: barras\r\n\
             X-Forwarded-For: 198.51.100.1, 203.0.113.7\r\n\r\n"
        ),
    )
    .await;

    assert!(head.starts_with("HTTP/1.1 200 OK\r\n"), "{head}");
    assert!(
        head.contains(&format!("\r\n{PEER}: 203.0.113.7:0\r\n")),
        "{head}"
    );
}

#[tokio::test]
async fn in_process_behind_a_proxy_the_door_is_handed_the_address_it_forwards() {
    let client = TestClient::new(&app_with_peer_door_behind(2));
    let forwarded = |list: &str| TestRequest::new("GET", DOOR).header("x-forwarded-for", list);

    let behind_both = client.send(forwarded("2001:db8::7, 10.0.0.5")).await;
    let missing_one = client.send(forwarded("10.0.0.5")).await;

    assert_eq!(behind_both.header(PEER), Some("[2001:db8::7]:0"));
    assert_eq!(missing_one.header(PEER), Some("127.0.0.1:0"));
}

#[tokio::test]
async fn with_no_proxy_the_door_is_handed_the_peer_whatever_the_request_forwards() {
    let client = TestClient::new(&app_with_peer_door());

    let response = client
        .send(TestRequest::new("GET", DOOR).header("x-forwarded-for", "203.0.113.7"))
        .await;

    assert_eq!(response.header(PEER), Some("127.0.0.1:0"));
}

#[tokio::test]
async fn only_get_and_head_reach_the_realtime_route() {
    let app = HttpApp::builder(fixture_metrics())
        .realtime(any(reached), Vec::new(), described_at(DOOR))
        .build()
        .unwrap();
    let client = TestClient::new(&app);

    for method in ["GET", "HEAD"] {
        let response = client.send(TestRequest::new(method, DOOR)).await;

        assert_eq!(response.header(REACHED), Some("yes"), "{method}");
    }
    for method in ["POST", "PUT", "PATCH", "DELETE", "OPTIONS"] {
        let response = client.send(TestRequest::new(method, DOOR)).await;

        assert_error(&response, 405, ApiError::METHOD_NOT_ALLOWED);
        assert_eq!(response.header("allow"), Some("GET,HEAD"), "{method}");
        assert_eq!(response.header(REACHED), None, "{method}");
    }
}

#[test]
fn the_realtime_route_is_no_operation_of_the_document() {
    let app = app_with_door(fixture_metrics());

    assert!(!app.openapi().paths.paths.contains_key(DOOR));
}

#[test]
fn an_app_given_the_realtime_gateway_twice_is_not_built() {
    assert_eq!(
        problems_with_doors(&[DOOR, "/api/v1/other", "/api/v1/third"]),
        [
            "a second realtime gateway, at /api/v1/other: the app serves one",
            "a second realtime gateway, at /api/v1/third: the app serves one",
        ]
    );
}

#[test]
fn a_realtime_route_outside_the_prefix_is_not_built() {
    for path in [
        "/realtime",
        "/api/v2/realtime",
        "/api/v1realtime",
        "/api/v1",
        "/api/v1/",
        "api/v1/realtime",
    ] {
        assert_eq!(
            problems_with_doors(&[path]),
            [format!("the realtime route at {path} is not under /api/v1")]
        );
    }
}

// axum reads each as a capture, or panics over it as a 0.7 capture or a brace it cannot read:
// `build` must refuse them before axum sees them.
#[test]
fn a_realtime_route_with_a_parameter_or_a_wildcard_is_not_built() {
    for path in [
        "/api/v1/realtime/{id}",
        "/api/v1/{*rest}",
        "/api/v1/realtime/:id",
        "/api/v1/*rest",
        "/api/v1/real{{time}}",
        "/api/v1/real}time",
    ] {
        assert_eq!(
            problems_with_doors(&[path]),
            [format!(
                "the realtime route at {path} has a parameter or a wildcard"
            )]
        );
    }
}

#[test]
fn a_realtime_route_at_the_path_of_a_documented_route_is_not_built() {
    for path in ["/api/v1/health", "/api/v1/small"] {
        assert_eq!(
            problems_with_doors(&[path]),
            [format!(
                "the realtime route at {path} has the path of a documented route"
            )]
        );
    }
    assert_eq!(
        problems_with_doors(&["/api/v1/bare/{status}"]),
        [
            "the realtime route at /api/v1/bare/{status} has a parameter or a wildcard",
            "the realtime route at /api/v1/bare/{status} has the path of a documented route",
        ]
    );
}
