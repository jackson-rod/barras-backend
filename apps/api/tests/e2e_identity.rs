//! The identity routes of `barras-api` (BAR-15 plan, task 22), in-process through `TestClient`,
//! on the app `build_app` wires, with identity's ports wired as the binary wires them: each test
//! with a Postgres and a Valkey container of its own, every migration applied, and keys of its
//! own. Identity's fake queue of emails stands in for the mail server, and the test reads each
//! code from it as the email's reader would. The test's clock starts at the real time, so that the
//! tokens signed by its keys pass the verifier, and moves only when a test moves it.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // integration test crate: every item is test code

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::{Duration as Wait, Instant};

use barras_adapter_crypto::testing::TestKeys;
use barras_adapter_crypto::{AccessTokenKeys, AccessTokens, HmacKey};
use barras_adapter_http::testing::{TestClient, TestRequest, TestResponse, fetch};
use barras_adapter_postgres::{DatabaseUrl, Pools, migrate};
use barras_adapter_redis::{Valkey, ValkeyUrl};
use barras_api::{Dependencies, IdentityPorts, build_app};
use barras_identity::domain::email_address::EmailAddress;
use barras_identity::domain::session::SessionId;
use barras_identity::testing::FakeMailer;
use barras_kernel::FixedClock;
use barras_testkit::process::{
    address_in, describe, is_listening, text as printed, with_example_values,
};
use barras_testkit::{MailpitContainer, PostgresContainer, ValkeyContainer, closed_port};
use serde_json::{Value, json};
use time::{Duration, OffsetDateTime};

const BINARY: &str = env!("CARGO_BIN_EXE_barras-api");

/// How long a test waits for the binary or for its email: far longer than either takes.
const PATIENCE: Wait = Wait::from_secs(30);

/// The version of the consent that every migration publishes.
const DRAFT_1: &str = "draft-1";

const EMAIL: &str = "ana@barras.test";
const OTHER_EMAIL: &str = "luis@barras.test";

/// Publishes draft-2 a day after draft-1, as a migration would.
const PUBLISH_DRAFT_2: &str = "INSERT INTO barras.consent_versions \
     (id, kind, name, text, text_sha256, published_at) \
     SELECT gen_random_uuid(), 'data_processing', 'draft-2', 'draft two', \
            sha256(convert_to('draft two', 'UTF8')), published_at + interval '1 day' \
     FROM barras.consent_versions WHERE name = 'draft-1'";

/// The app with identity on containers of the test's own.
struct Identity {
    client: TestClient,
    mailer: Arc<FakeMailer>,
    clock: Arc<FixedClock>,
    keys: TestKeys,
    postgres: PostgresContainer,
    valkey: ValkeyContainer,
}

impl Identity {
    async fn start() -> Self {
        Self::start_on(ValkeyContainer::start().await).await
    }

    /// The same, on `valkey`.
    async fn start_on(valkey: ValkeyContainer) -> Self {
        let postgres = PostgresContainer::start().await;
        let url = DatabaseUrl::parse(postgres.url()).unwrap();
        migrate(&url).await.unwrap();
        let pools = Pools::new("barras-api", &url, &url, NonZeroU32::new(4).unwrap());
        let valkey_client = Valkey::new(&ValkeyUrl::parse(valkey.url()).unwrap()).unwrap();
        let keys = TestKeys::generate();
        let tokens = Arc::new(AccessTokens::new(
            AccessTokenKeys::parse(&keys.access_token_keys).unwrap(),
        ));
        let mailer = Arc::new(FakeMailer::default());
        let clock = Arc::new(FixedClock::new(OffsetDateTime::now_utc()));
        let identity = IdentityPorts::wire(
            &pools,
            &valkey_client,
            Arc::clone(&tokens),
            HmacKey::parse(&keys.hmac_key).unwrap(),
            Arc::clone(&mailer) as _,
            Arc::clone(&clock) as _,
        )
        .unwrap();
        let dependencies = Dependencies {
            verifier: tokens,
            identity,
            valkey: Some(valkey_client),
            ..Dependencies::offline().unwrap()
        };
        Self {
            client: TestClient::new(build_app(dependencies).unwrap().http()),
            mailer,
            clock,
            keys,
            postgres,
            valkey,
        }
    }

    async fn post(&self, path: &str, body: &Value) -> TestResponse {
        let request = TestRequest::new("POST", &format!("/api/v1{path}")).json(body);
        self.client.send(request).await
    }

    async fn get_signed_in(&self, path: &str, access_token: &str) -> TestResponse {
        let request = TestRequest::new("GET", &format!("/api/v1{path}"))
            .header("authorization", &format!("Bearer {access_token}"));
        self.client.send(request).await
    }

    async fn post_signed_in(&self, path: &str, access_token: &str, body: &Value) -> TestResponse {
        let request = TestRequest::new("POST", &format!("/api/v1{path}"))
            .header("authorization", &format!("Bearer {access_token}"))
            .json(body);
        self.client.send(request).await
    }

    async fn request_code(&self, email: &str) -> TestResponse {
        let body = json!({ "email": email, "consentVersion": DRAFT_1 });
        self.post("/auth/email/code", &body).await
    }

    /// The code of the latest email to `email`, as its reader would copy it.
    fn code_sent_to(&self, email: &str) -> String {
        let address = EmailAddress::parse(email).unwrap();
        let code = self.mailer.code_sent_to(&address).expect("a code was sent");
        code.as_str().to_owned()
    }

    async fn verify(&self, email: &str, code: &str) -> TestResponse {
        let body = json!({ "email": email, "code": code });
        self.post("/auth/email/verify", &body).await
    }

    /// Signs `email` in with a code sent to it: the data of the answer.
    async fn sign_in(&self, email: &str) -> Value {
        let requested = self.request_code(email).await;
        assert_eq!(requested.status, 200, "{}", requested.json());
        let signed_in = self.verify(email, &self.code_sent_to(email)).await;
        assert_eq!(signed_in.status, 200, "{}", signed_in.json());
        signed_in.json()["data"].clone()
    }

    async fn refresh(&self, refresh_token: &str) -> TestResponse {
        let body = json!({ "refreshToken": refresh_token });
        self.post("/auth/refresh", &body).await
    }
}

fn text<'a>(data: &'a Value, name: &str) -> &'a str {
    data[name]
        .as_str()
        .unwrap_or_else(|| panic!("{name} in {data}"))
}

/// Fails unless `response` is an error envelope with `status` and `code`.
fn assert_error(response: &TestResponse, status: u16, code: &str) {
    assert_eq!(
        (response.status, response.error_code().as_deref()),
        (status, Some(code)),
        "{}",
        response.json()
    );
}

#[tokio::test]
async fn a_code_signs_an_address_up_then_in_and_the_access_token_reads_its_user() {
    let identity = Identity::start().await;

    let consent = identity.client.get("/api/v1/consent").await;
    let first = identity.sign_in(EMAIL).await;
    let me = identity
        .get_signed_in("/me", text(&first, "accessToken"))
        .await;
    let second = identity.sign_in(EMAIL).await;

    assert_eq!(consent.status, 200, "{}", consent.json());
    assert_eq!(consent.json()["data"]["version"], DRAFT_1);
    assert_eq!(first["newUser"], true);
    assert_eq!(second["newUser"], false);
    assert_eq!(second["user"]["id"], first["user"]["id"]);
    assert_eq!(me.status, 200, "{}", me.json());
    assert_eq!(me.json()["data"], first["user"]);
    assert_eq!(first["user"]["email"], EMAIL);
    assert_eq!(first["user"]["consentVersion"], DRAFT_1);
    assert_eq!(first["user"]["consentCurrent"], true);
}

#[tokio::test]
async fn a_code_request_answers_the_same_for_an_address_with_an_account_and_one_without() {
    let identity = Identity::start().await;
    identity.sign_in(EMAIL).await;

    let known = identity.request_code(EMAIL).await;
    let unknown = identity.request_code(OTHER_EMAIL).await;

    assert_eq!(known.status, 200, "{}", known.json());
    assert_eq!(
        (known.status, known.json()),
        (unknown.status, unknown.json())
    );
    identity.code_sent_to(OTHER_EMAIL);
}

#[tokio::test]
async fn a_code_requested_with_a_consent_no_longer_current_is_refused() {
    let identity = Identity::start().await;
    identity.postgres.psql(PUBLISH_DRAFT_2);

    let answer = identity.request_code(EMAIL).await;

    assert_error(&answer, 409, "CONSENT_OUTDATED");
    assert!(identity.mailer.sent().is_empty());
}

#[tokio::test]
async fn a_sixth_code_for_one_address_within_the_hour_is_refused_with_a_retry_after() {
    let identity = Identity::start().await;
    for _ in 0..5 {
        let answer = identity.request_code(EMAIL).await;
        assert_eq!(answer.status, 200, "{}", answer.json());
    }

    let sixth = identity.request_code(EMAIL).await;

    assert_error(&sixth, 429, "RATE_LIMITED");
    let retry_after: u64 = sixth.header("retry-after").unwrap().parse().unwrap();
    assert!((1..=3_600).contains(&retry_after), "{retry_after}");
    assert_eq!(identity.mailer.sent().len(), 5);
}

#[tokio::test]
async fn a_refresh_token_presented_again_within_the_grace_rotates_and_past_it_ends_the_session() {
    let identity = Identity::start().await;
    let signed_in = identity.sign_in(EMAIL).await;
    let first = text(&signed_in, "refreshToken");

    let rotated = identity.refresh(first).await;
    let again = identity.refresh(first).await;
    identity.clock.advance(Duration::seconds(31));
    let reused = identity.refresh(first).await;
    let latest = identity
        .refresh(text(&again.json()["data"], "refreshToken"))
        .await;

    assert_eq!(rotated.status, 200, "{}", rotated.json());
    assert_eq!(again.status, 200, "{}", again.json());
    assert_ne!(
        rotated.json()["data"]["refreshToken"],
        again.json()["data"]["refreshToken"]
    );
    assert_eq!(again.json()["data"]["user"], signed_in["user"]);
    assert_error(&reused, 401, "SESSION_ENDED");
    assert_error(&latest, 401, "SESSION_ENDED");
}

#[tokio::test]
async fn after_a_sign_out_the_refresh_token_ends_nothing_more() {
    let identity = Identity::start().await;
    let signed_in = identity.sign_in(EMAIL).await;
    let refresh_token = text(&signed_in, "refreshToken");

    let signed_out = identity
        .post("/auth/sign-out", &json!({ "refreshToken": refresh_token }))
        .await;
    let refreshed = identity.refresh(refresh_token).await;

    assert_eq!(signed_out.status, 200, "{}", signed_out.json());
    assert_eq!(signed_out.json()["data"], Value::Null);
    assert_error(&refreshed, 401, "SESSION_ENDED");
}

#[tokio::test]
async fn a_user_accepts_the_consent_published_after_they_signed_up() {
    let identity = Identity::start().await;
    let signed_in = identity.sign_in(EMAIL).await;
    let access_token = text(&signed_in, "accessToken");
    identity.postgres.psql(PUBLISH_DRAFT_2);

    let before = identity.get_signed_in("/me", access_token).await;
    let stale = identity
        .post_signed_in(
            "/me/consent",
            access_token,
            &json!({ "consentVersion": DRAFT_1 }),
        )
        .await;
    let accepted = identity
        .post_signed_in(
            "/me/consent",
            access_token,
            &json!({ "consentVersion": "draft-2" }),
        )
        .await;
    let after = identity.get_signed_in("/me", access_token).await;

    assert_eq!(before.json()["data"]["consentVersion"], DRAFT_1);
    assert_eq!(before.json()["data"]["consentCurrent"], false);
    assert_error(&stale, 409, "CONSENT_OUTDATED");
    assert_eq!(accepted.status, 200, "{}", accepted.json());
    assert_eq!(accepted.json()["data"]["consentVersion"], "draft-2");
    assert_eq!(accepted.json()["data"]["consentCurrent"], true);
    assert_eq!(after.json()["data"], accepted.json()["data"]);
}

// Valkey holds the codes and the limits, not the sessions (BAR-14 spec §3.10).
#[tokio::test]
async fn while_valkey_is_down_no_code_is_sent_or_weighed_and_a_session_still_refreshes() {
    let identity = Identity::start_on(ValkeyContainer::start_restartable().await).await;
    let signed_in = identity.sign_in(EMAIL).await;
    identity.valkey.stop().await;

    let code = identity.request_code(EMAIL).await;
    let verify = identity.verify(EMAIL, "123456").await;
    let refreshed = identity.refresh(text(&signed_in, "refreshToken")).await;

    assert_error(&code, 503, "SIGN_IN_UNAVAILABLE");
    assert_error(&verify, 503, "SIGN_IN_UNAVAILABLE");
    assert_eq!(refreshed.status, 200, "{}", refreshed.json());
    assert_eq!(identity.mailer.sent().len(), 1);
}

#[tokio::test]
async fn the_user_route_without_a_token_answers_unauthenticated() {
    let identity = Identity::start().await;

    let answer = identity.client.get("/api/v1/me").await;

    assert_error(&answer, 401, "UNAUTHENTICATED");
    assert_eq!(answer.header("www-authenticate"), Some("Bearer"));
}

// The verifier requires each claim, of its type (BAR-15 plan, R5): a token signed with the app's
// own key that lacks `sub`, or whose `exp` is a string, is refused like any forged one.
#[tokio::test]
async fn a_token_signed_with_the_key_but_without_a_subject_or_a_numeric_expiry_is_refused() {
    let identity = Identity::start().await;
    let signed_in = identity.sign_in(EMAIL).await;
    let header = json!({ "alg": "EdDSA", "typ": "at+jwt", "kid": "test" });
    let iat = OffsetDateTime::now_utc().unix_timestamp();
    let claims = json!({
        "sub": signed_in["user"]["id"],
        "sid": SessionId::generate().to_string(),
        "role": "trader",
        "plan": "LITE",
        "iat": iat,
        "exp": iat + 900,
        "iss": "barras-api",
        "aud": "barras-app",
    });
    let mut without_subject = claims.clone();
    without_subject.as_object_mut().unwrap().remove("sub");
    let mut expiry_as_text = claims.clone();
    expiry_as_text["exp"] = json!((iat + 900).to_string());

    let mut answers = Vec::new();
    for claims in [claims, without_subject, expiry_as_text] {
        let token = identity.keys.sign_claims(&header, &claims);
        answers.push(identity.get_signed_in("/me", &token).await);
    }

    assert_eq!(
        answers[0].status,
        200,
        "the claims refused below differ from these in one thing: {}",
        answers[0].json()
    );
    for refused in &answers[1..] {
        assert_error(refused, 401, "UNAUTHENTICATED");
    }
}

// The one test of the binary's own wiring of identity: its keys, its queue of emails and the
// worker that hands them to the mail server (BAR-15 plan, task 22). The binary migrates
// nothing, so the test migrates its Postgres first.
#[tokio::test]
async fn the_binary_mails_a_code_that_signs_the_address_in_and_logs_neither() {
    let postgres = PostgresContainer::start().await;
    migrate(&DatabaseUrl::parse(postgres.url()).unwrap())
        .await
        .unwrap();
    let valkey = ValkeyContainer::start().await;
    let mailpit = MailpitContainer::start().await;
    let keys = TestKeys::generate();
    let binary = with_example_values(BINARY)
        .env("APP_ENV", "staging")
        .env("API_DATABASE_URL", postgres.url())
        .env("API_DATABASE_READ_URL", postgres.url())
        .env("API_VALKEY_URL", valkey.url())
        .env("API_ACCESS_TOKEN_KEYS", &keys.access_token_keys)
        .env("API_HMAC_KEY", &keys.hmac_key)
        .env("API_SMTP_URL", mailpit.smtp_url())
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

    let requested = post_to(
        public,
        "/api/v1/auth/email/code",
        &json!({ "email": EMAIL, "consentVersion": DRAFT_1 }),
    );
    let email = first_email(&mailpit).await;
    let code = code_in(email["Text"].as_str().unwrap());
    let verified = post_to(
        public,
        "/api/v1/auth/email/verify",
        &json!({ "email": EMAIL, "code": code }),
    );
    let output = binary.terminate(PATIENCE);
    let logs = printed(&output.stdout);

    assert!(requested.starts_with("HTTP/1.1 200 "), "{requested}");
    assert_eq!(email["To"][0]["Address"], EMAIL, "{email}");
    assert!(verified.starts_with("HTTP/1.1 200 "), "{verified}");
    assert_eq!(output.status.code(), Some(0), "{}", describe(&output));
    assert!(
        !holds_number(logs, &code),
        "the code is in the logs: {logs}"
    );
    assert!(!logs.contains(EMAIL), "the address is in the logs: {logs}");
}

/// `POST path` with `body` to the binary at `addr`, on a connection of its own: the whole answer,
/// head and body, as the binary wrote it.
fn post_to(addr: SocketAddr, path: &str, body: &Value) -> String {
    let body = body.to_string();
    let mut stream = TcpStream::connect(addr).unwrap();
    stream.set_read_timeout(Some(PATIENCE)).unwrap();
    write!(
        stream,
        "POST {path} HTTP/1.1\r\nhost: {addr}\r\ncontent-type: application/json\r\n\
         content-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    answer
}

/// The first email Mailpit holds, read whole, once one has arrived: the worker sends it after
/// the request has its answer.
async fn first_email(mailpit: &MailpitContainer) -> Value {
    let api: SocketAddr = mailpit
        .api_url()
        .trim_start_matches("http://")
        .parse()
        .unwrap();
    let deadline = Instant::now() + PATIENCE;
    loop {
        let list = fetch(api, "/api/v1/messages").await.json();
        if let Some(id) = list["messages"][0]["ID"].as_str() {
            return fetch(api, &format!("/api/v1/message/{id}")).await.json();
        }
        assert!(Instant::now() < deadline, "no email in time: {list}");
        tokio::time::sleep(Wait::from_millis(100)).await;
    }
}

/// The code in an email's text, on a line of its own.
fn code_in(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .find(|line| line.len() == 6 && line.bytes().all(|byte| byte.is_ascii_digit()))
        .unwrap_or_else(|| panic!("no code in {text}"))
        .to_owned()
}

/// Whether `number` stands in `text` with no digit on either side, as a code would be logged.
fn holds_number(text: &str, number: &str) -> bool {
    text.match_indices(number).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + number.len()..].chars().next();
        !before
            .into_iter()
            .chain(after)
            .any(|neighbour| neighbour.is_ascii_digit())
    })
}
