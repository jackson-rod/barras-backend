//! `barras-api` with Valkey over TLS (BAR-12 spec §3.7): given a `rediss://` URL, the client
//! verifies the server against the system's roots, which `SSL_CERT_FILE` names here as a deployed
//! machine's own configuration may. A server those roots vouch for serves the probe, the node's
//! subscription and the limit on upgrades; one signed by another authority, or certified for
//! another name, is refused, and the probe says so in a sentence of its fixed set, never in the
//! words of rustls.
//!
//! Each test starts a Valkey container of its own that serves TLS alone, and a Postgres one
//! without TLS, so that readiness turns on Valkey alone. A binary that was started is always
//! ended by `terminate`, never dropped: a drop kills it, and a killed binary writes no coverage
//! profile. No test reaches the local database or the local Valkey that `.env.example` names.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // integration test crate: every item is test code

use std::net::SocketAddr;
use std::path::Path;
use std::time::Duration;

use barras_adapter_crypto::testing::TestKeys;
use barras_adapter_http::testing::fetch;
use barras_testkit::process::{
    RunningBinary, address_in, describe, is_listening, text, with_example_values,
};
use barras_testkit::{
    Close, PostgresContainer, Received, ServerCertificate, TestAuthority, ValkeyContainer,
    WebSocketClient, closed_port,
};
use serde_json::{Value, json};
use tokio::time::Instant;

const BINARY: &str = env!("CARGO_BIN_EXE_barras-api");

/// How long a start, a run or a stop may take before the test fails: far longer than any takes,
/// for an instrumented build on a busy machine.
const PATIENCE: Duration = Duration::from_secs(30);

/// How long the gateway may take to answer, its node's subscription included.
const SOON: Duration = Duration::from_secs(10);

/// A free port of the loopback interface, which the system picks when the binary binds it.
const ANY_PORT: &str = "127.0.0.1:0";

/// What the `valkey` probe answers for a server whose certificate the client refuses: the client
/// makes its connection again without end, so a command waits for one until its second runs out.
/// A server that does not answer gives the same sentence, so each test that expects it checks
/// that its server answers over TLS.
const REFUSED: &str = "no answer within 1 second";

/// Words of rustls and of the check of a certificate, which no output of the binary may show.
const TLS_WORDS: [&str; 6] = [
    "rustls",
    "certificate",
    "UnknownIssuer",
    "NotValidForName",
    "invalid peer",
    "webpki",
];

/// A binary that listens on both its addresses.
struct Serving {
    binary: RunningBinary,
    public: SocketAddr,
    internal: SocketAddr,
}

/// Starts the binary with the values of `.env.example`, both databases at `database`, Valkey at
/// `valkey`, the certificates of `roots` alone as the system's roots, fresh keys, the mail server
/// and the key sets of Apple and Google at ports where nothing listens, its logs in JSON and any free port for both addresses, and
/// waits until it logs where it listens.
fn serve(database: &str, valkey: &str, roots: &Path) -> Serving {
    let keys = TestKeys::generate();
    let binary = with_example_values(BINARY)
        .env("APP_ENV", "staging")
        .env("API_DATABASE_URL", database)
        .env("API_DATABASE_READ_URL", database)
        .env("API_VALKEY_URL", valkey)
        .env("SSL_CERT_FILE", roots)
        .env("API_ACCESS_TOKEN_KEYS", keys.access_token_keys)
        .env("API_HMAC_KEY", keys.hmac_key)
        .env("API_RETENTION_KEY", keys.retention_key)
        .env("API_DRAFT_KEY", keys.draft_key)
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
        .env("API_BIND_ADDR", ANY_PORT)
        .env("API_INTERNAL_BIND_ADDR", ANY_PORT)
        .spawn();
    let Some(listening) = binary.wait_for_line(is_listening, PATIENCE) else {
        let output = binary.terminate(PATIENCE);
        panic!(
            "the binary did not log where it listens: {}",
            describe(&output)
        );
    };
    Serving {
        public: address_in(&listening, "public_addr"),
        internal: address_in(&listening, "internal_addr"),
        binary,
    }
}

/// The report of the `valkey` probe on the internal `/health` of `internal`.
async fn valkey_probe(internal: SocketAddr) -> Value {
    let health = fetch(internal, "/health").await;
    health.json()["dependencies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|dependency| dependency["name"] == "valkey")
        .unwrap()
        .clone()
}

/// The status of readiness on `public`, once it is `expected` or [`PATIENCE`] has passed: the
/// first probe may run before the client's first connection has made its handshake.
async fn readiness_once(public: SocketAddr, expected: &str) -> String {
    let deadline = Instant::now() + PATIENCE;
    loop {
        let status = fetch(public, "/api/v1/health").await.json()["data"]["status"]
            .as_str()
            .unwrap()
            .to_owned();
        if status == expected || Instant::now() >= deadline {
            return status;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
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

/// What the gateway at `url` answers a first frame with `token`, once the node's subscription is
/// up: the event it sends, then its close.
async fn refused(url: &str, token: &str) -> (Value, Close) {
    let auth = json!({ "type": "auth", "token": token });
    let (mut client, refusal) = admitted(url, &auth).await;
    let close = client.next_close(SOON).await;
    (refusal, close)
}

#[tokio::test]
async fn a_valkey_the_systems_roots_vouch_for_serves_readiness_the_subscription_and_the_limit() {
    let authority = TestAuthority::new(env!("CARGO_TARGET_TMPDIR"));
    let valkey = ValkeyContainer::start_tls(&authority.server_certificate()).await;
    let database = PostgresContainer::start().await;
    let serving = serve(database.url(), valkey.url(), authority.root_path());

    let readiness = readiness_once(serving.public, "ok").await;
    let probe = valkey_probe(serving.internal).await;
    // Past 1013 means the subscription is up, and the limit on upgrades counted it, both over
    // TLS; the binary then refuses every token.
    let (refusal, close) = refused(
        &format!("ws://{}/api/v1/realtime", serving.public),
        "token-of-alice",
    )
    .await;
    let output = serving.binary.terminate(PATIENCE);

    assert_eq!(readiness, "ok", "{}", describe(&output));
    assert_eq!(probe["status"], "up", "{probe}");
    assert_eq!(probe["critical"], false, "{probe}");
    assert_eq!(refusal["type"], "error", "{refusal}");
    assert_eq!(refusal["data"], json!({ "code": "UNAUTHENTICATED" }));
    assert_eq!(close.code, 4401);
    assert_eq!(output.status.code(), Some(0), "{}", describe(&output));
}

/// Readiness, and two reports of the `valkey` probe a second apart, of a binary whose Valkey
/// serves `certificate` and whose roots are those of `roots`; and what the binary printed.
async fn refusal_of(certificate: &ServerCertificate, roots: &Path) -> (String, Vec<Value>, String) {
    let valkey = ValkeyContainer::start_tls(certificate).await;
    let database = PostgresContainer::start().await;
    let serving = serve(database.url(), valkey.url(), roots);

    let readiness = readiness_once(serving.public, "degraded").await;
    let first = valkey_probe(serving.internal).await;
    // Past the second for which a run's reports are given again, and past the client's first
    // tries: it never comes to accept the server.
    tokio::time::sleep(Duration::from_millis(1_100)).await;
    let probes = vec![first, valkey_probe(serving.internal).await];
    let pong = valkey.cli(&["PING"]);
    let output = serving.binary.terminate(PATIENCE);

    // The server still answers over TLS: the client refused it, not the other way round.
    assert_eq!(pong, "PONG");
    assert_eq!(output.status.code(), Some(0), "{}", describe(&output));
    let printed = format!("{}{}", text(&output.stdout), text(&output.stderr));
    (readiness, probes, printed)
}

/// Asserts that every probe said Valkey is down with [`REFUSED`], that readiness was `degraded`,
/// and that the binary printed nothing of rustls.
fn assert_refused(readiness: &str, probes: &[Value], printed: &str) {
    assert_eq!(readiness, "degraded", "{printed}");
    for probe in probes {
        assert_eq!(probe["status"], "down", "{probe}");
        assert_eq!(probe["error"], REFUSED, "{probe}");
    }
    for word in TLS_WORDS {
        assert!(!printed.contains(word), "{word}: {printed}");
    }
}

#[tokio::test]
async fn a_valkey_signed_by_another_authority_is_refused_and_readiness_is_degraded() {
    let authority = TestAuthority::new(env!("CARGO_TARGET_TMPDIR"));
    let another = TestAuthority::new(env!("CARGO_TARGET_TMPDIR"));

    let (readiness, probes, printed) =
        refusal_of(&authority.server_certificate(), another.root_path()).await;

    assert_refused(&readiness, &probes, &printed);
}

#[tokio::test]
async fn a_valkey_certified_for_another_name_is_refused_and_readiness_is_degraded() {
    let authority = TestAuthority::new(env!("CARGO_TARGET_TMPDIR"));

    let (readiness, probes, printed) = refusal_of(
        &authority.server_certificate_for("valkey.example"),
        authority.root_path(),
    )
    .await;

    assert_refused(&readiness, &probes, &printed);
}
