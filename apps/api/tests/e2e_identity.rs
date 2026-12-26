//! The identity routes of `barras-api` (BAR-15 plan, task 22; BAR-16 plan, task 7; BAR-95 plan,
//! task 8; BAR-28 plan, tasks 3, 4 and 6; BAR-112 plan, task 9), in-process through `TestClient`,
//! on the app `build_app` wires, with identity's ports wired as the binary wires them: each test
//! with a Postgres and a Valkey container of its own, every migration applied, and keys of its own.
//! Identity's fake queue of emails stands in for the mail server, and the test reads each code from
//! it as the email's reader would. Apple's and Google's key sets are loaded with the test key of
//! `TestKeys`, which signs the providers' ID tokens. The passkeys' relying party is `localhost`,
//! for which the crypto adapter's `SoftAuthenticator` answers as a platform would. The test's
//! clock starts at the real time, so that the tokens signed by its keys pass the verifiers, and
//! moves only when a test moves it.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // integration test crate: every item is test code

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::{Duration as Wait, Instant};

use barras_adapter_crypto::testing::{SoftAuthenticator, TestKeys};
use barras_adapter_crypto::{
    AccessTokenKeys, AccessTokens, HmacKey, IdTokens, KeyMissing, PublishedKey, RelyingParty,
    RingSecrets,
};
use barras_adapter_http::testing::{TestClient, TestRequest, TestResponse, fetch};
use barras_adapter_http::{Metrics, ServiceInfo};
use barras_adapter_postgres::{DatabaseUrl, Pools, migrate};
use barras_adapter_redis::{Valkey, ValkeyUrl};
use barras_api::{
    BillingPorts, Dependencies, IdentityCrypto, IdentityPorts, LoggedSecurityEvents, build_app,
};
use barras_identity::domain::email_address::EmailAddress;
use barras_identity::domain::nonce::Nonce;
use barras_identity::domain::passkey::{
    CredentialId, PasskeyOptions, RegistrationAnswer, SignInAnswer,
};
use barras_identity::domain::provider::Provider;
use barras_identity::ports::Digester;
use barras_identity::testing::FakeMailer;
use barras_kernel::{
    Clock, Entitlements, FixedClock, FixedTokens, Principal, Role, SessionId, UserId,
};
use barras_testkit::process::{
    address_in, describe, is_listening, text as printed, with_example_values,
};
use barras_testkit::{
    MailpitContainer, PostgresContainer, RecordedSource, SeedFolder, ValkeyContainer, closed_port,
};
use base64::Engine as _;
use base64::engine::general_purpose::{URL_SAFE, URL_SAFE_NO_PAD};
use serde_json::{Value, json};
use time::{Duration, OffsetDateTime};

const BINARY: &str = env!("CARGO_BIN_EXE_barras-api");

/// How long a test waits for the binary or for its email: far longer than either takes.
const PATIENCE: Wait = Wait::from_secs(30);

/// The version of the consent that every migration publishes.
const DRAFT_1: &str = "draft-1";

const EMAIL: &str = "ana@barras.test";
const OTHER_EMAIL: &str = "luis@barras.test";

/// The audiences the app's ID tokens name, one per provider, which the tests hand the verifiers
/// and the binary alike.
const APPLE_AUDIENCE: &str = "co.barras.app";
const GOOGLE_AUDIENCE: &str = "123-ios.apps.googleusercontent.com";

/// The subject of Ana's ID tokens, at either provider.
const SUBJECT: &str = "001234.ana";

/// The passkeys' relying party, and the origin of the client that answers its ceremonies.
const RELYING_PARTY: &str = "localhost";
const ORIGIN: &str = "https://localhost";

/// The passkey routes, under `/api/v1`.
const REGISTRATION_OPTIONS: &str = "/auth/passkeys/registration/options";
const REGISTRATION: &str = "/auth/passkeys/registration";
const SIGN_IN_OPTIONS: &str = "/auth/passkeys/sign-in/options";
const PASSKEY_SIGN_IN: &str = "/auth/passkeys/sign-in";

/// The routes of the sessions, under `/api/v1`.
const PASSKEYS: &str = "/me/passkeys";
const SESSIONS: &str = "/me/sessions";
const END_OTHERS: &str = "/me/sessions/end-others";

/// The route that asks for the account's deletion and cancels it, under `/api/v1`.
const DELETION: &str = "/me/deletion";

/// Publishes draft-2 a day after draft-1, as a migration would.
const PUBLISH_DRAFT_2: &str = "INSERT INTO barras.consent_versions \
     (id, kind, name, text, text_sha256, published_at) \
     SELECT gen_random_uuid(), 'data_processing', 'draft-2', 'draft two', \
            sha256(convert_to('draft two', 'UTF8')), published_at + interval '1 day' \
     FROM barras.consent_versions WHERE name = 'draft-1'";

/// The app with identity on containers of the test's own.
struct Identity {
    client: TestClient,
    internal: TestClient,
    mailer: Arc<FakeMailer>,
    clock: Arc<FixedClock>,
    keys: TestKeys,
    postgres: PostgresContainer,
    valkey: ValkeyContainer,
}

/// Whether the app's verifiers start with Apple's and Google's key sets loaded, as after the
/// refresher's first fetch, or with none, as before it.
#[derive(Clone, Copy)]
enum KeySets {
    Loaded,
    NotLoaded,
}

/// A refresher that is never there: the sets the test loads stay as they are.
struct NoRefresher;

impl KeyMissing for NoRefresher {
    fn key_missing(&self, _provider: Provider) {}
}

impl Identity {
    async fn start() -> Self {
        Self::start_on(ValkeyContainer::start().await).await
    }

    /// The same, on `valkey`.
    async fn start_on(valkey: ValkeyContainer) -> Self {
        Self::start_with(valkey, KeySets::Loaded).await
    }

    /// The same, with the key sets `key_sets` says.
    async fn start_with(valkey: ValkeyContainer, key_sets: KeySets) -> Self {
        let postgres = PostgresContainer::start().await;
        let url = DatabaseUrl::parse(postgres.url()).unwrap();
        migrate(&url).await.unwrap();
        let pools = Pools::new("barras-api", &url, &url, NonZeroU32::new(4).unwrap());
        let valkey_client = Valkey::new(&ValkeyUrl::parse(valkey.url()).unwrap()).unwrap();
        let keys = TestKeys::generate();
        let tokens = Arc::new(AccessTokens::new(
            AccessTokenKeys::parse(&keys.access_token_keys).unwrap(),
        ));
        let id_tokens = Arc::new(IdTokens::new(
            &[APPLE_AUDIENCE.to_owned()],
            &[GOOGLE_AUDIENCE.to_owned()],
            Arc::new(NoRefresher),
        ));
        if let KeySets::Loaded = key_sets {
            for provider in [Provider::Apple, Provider::Google] {
                id_tokens.load(provider, [keys.id_token_key()]).unwrap();
            }
        }
        let mailer = Arc::new(FakeMailer::default());
        let clock = Arc::new(FixedClock::new(OffsetDateTime::now_utc()));
        let crypto = IdentityCrypto {
            tokens: Arc::clone(&tokens),
            id_tokens,
            hmac_key: HmacKey::parse(&keys.hmac_key).unwrap(),
            retention_key: HmacKey::parse(&keys.retention_key).unwrap(),
            relying_party: RelyingParty::new(RELYING_PARTY, &[ORIGIN.to_owned()], &[]).unwrap(),
        };
        let metrics = Metrics::new(ServiceInfo {
            name: "barras-api",
            version: "0.0.0",
        })
        .unwrap();
        let security_events = LoggedSecurityEvents::register(metrics.registry()).unwrap();
        let identity = IdentityPorts::wire(
            &pools,
            &valkey_client,
            crypto,
            Arc::clone(&mailer) as _,
            Arc::new(security_events),
            &BillingPorts::wire(&pools, Arc::clone(&clock) as _),
            Arc::clone(&clock) as _,
        )
        .unwrap();
        let dependencies = Dependencies {
            metrics,
            verifier: tokens,
            identity,
            valkey: Some(valkey_client),
            ..Dependencies::offline().unwrap()
        };
        let app = build_app(dependencies).unwrap();
        Self {
            client: TestClient::new(app.http()),
            internal: TestClient::internal(app.http().internal()),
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

    /// A POST with no body, as a ceremony's start is sent, with `access_token` when given.
    async fn post_nothing(&self, path: &str, access_token: Option<&str>) -> TestResponse {
        let request = TestRequest::new("POST", &format!("/api/v1{path}"));
        let request = match access_token {
            Some(token) => request.header("authorization", &format!("Bearer {token}")),
            None => request,
        };
        self.client.send(request).await
    }

    /// Starts a registration for the user of `access_token`: its ceremony's id and its options.
    async fn registration_options(&self, access_token: &str) -> (String, PasskeyOptions) {
        let started = self
            .post_nothing(REGISTRATION_OPTIONS, Some(access_token))
            .await;
        ceremony(&started)
    }

    /// Registers `authenticator`'s passkey for the user of `access_token`, a ceremony of its own.
    async fn register(
        &self,
        access_token: &str,
        authenticator: &SoftAuthenticator,
    ) -> TestResponse {
        let (ceremony, options) = self.registration_options(access_token).await;
        let answer = authenticator.register(&options, ORIGIN);
        let body = registration_body(&ceremony, &answer);
        self.post_signed_in(REGISTRATION, access_token, &body).await
    }

    /// The passkeys listed to the user of `access_token`.
    async fn passkeys(&self, access_token: &str) -> Vec<Value> {
        let listed = self.get_signed_in(PASSKEYS, access_token).await;
        assert_eq!(listed.status, 200, "{}", listed.json());
        let passkeys = &listed.json()["data"]["passkeys"];
        passkeys.as_array().unwrap().clone()
    }

    /// Removes the passkey `id` names, as the user of `access_token`.
    async fn remove_passkey(&self, access_token: &str, id: &str) -> TestResponse {
        let request = TestRequest::new("DELETE", &format!("/api/v1{PASSKEYS}/{id}"))
            .header("authorization", &format!("Bearer {access_token}"));
        self.client.send(request).await
    }

    /// Starts a sign-in with a passkey: its ceremony's id and its options.
    async fn sign_in_options(&self) -> (String, PasskeyOptions) {
        ceremony(&self.post_nothing(SIGN_IN_OPTIONS, None).await)
    }

    /// Signs `user` in with `authenticator`'s passkey, a ceremony of its own, its counter at
    /// `counter`.
    async fn sign_in_with_passkey(
        &self,
        authenticator: &SoftAuthenticator,
        user: UserId,
        counter: u32,
    ) -> TestResponse {
        let (ceremony, options) = self.sign_in_options().await;
        let answer = authenticator.sign_in(&options, ORIGIN, user, counter);
        self.post(PASSKEY_SIGN_IN, &sign_in_body(&ceremony, &answer))
            .await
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

    /// The same, on a device that gives its name.
    async fn sign_in_on(&self, email: &str, device_name: &str) -> Value {
        let requested = self.request_code(email).await;
        assert_eq!(requested.status, 200, "{}", requested.json());
        let code = self.code_sent_to(email);
        let body = json!({ "email": email, "code": code, "deviceName": device_name });
        let signed_in = self.post("/auth/email/verify", &body).await;
        assert_eq!(signed_in.status, 200, "{}", signed_in.json());
        signed_in.json()["data"].clone()
    }

    /// The sessions listed to the user of `access_token`.
    async fn sessions(&self, access_token: &str) -> Vec<Value> {
        let listed = self.get_signed_in(SESSIONS, access_token).await;
        assert_eq!(listed.status, 200, "{}", listed.json());
        let sessions = &listed.json()["data"]["sessions"];
        sessions.as_array().unwrap().clone()
    }

    /// The id of the session in which `access_token` was issued.
    async fn current_session(&self, access_token: &str) -> String {
        let sessions = self.sessions(access_token).await;
        let current = sessions.iter().find(|session| session["current"] == true);
        text(current.unwrap(), "id").to_owned()
    }

    /// Closes the session `id` names, as the user of `access_token`.
    async fn close_session(&self, access_token: &str, id: &str) -> TestResponse {
        let request = TestRequest::new("DELETE", &format!("/api/v1{SESSIONS}/{id}"))
            .header("authorization", &format!("Bearer {access_token}"));
        self.client.send(request).await
    }

    /// Asks for the deletion of the account of `access_token`, at `timing`.
    async fn ask_for_deletion(&self, access_token: &str, timing: &str) -> TestResponse {
        let body = json!({ "timing": timing });
        self.post_signed_in(DELETION, access_token, &body).await
    }

    /// Cancels the deletion of the account of `access_token`.
    async fn cancel_deletion(&self, access_token: &str) -> TestResponse {
        let request = TestRequest::new("DELETE", &format!("/api/v1{DELETION}"))
            .header("authorization", &format!("Bearer {access_token}"));
        self.client.send(request).await
    }

    async fn refresh(&self, refresh_token: &str) -> TestResponse {
        let body = json!({ "refreshToken": refresh_token });
        self.post("/auth/refresh", &body).await
    }

    async fn request_nonce(&self) -> TestResponse {
        let request = TestRequest::new("POST", "/api/v1/auth/nonce");
        self.client.send(request).await
    }

    /// A nonce, and the claims of a token of `provider` that vouches for `email` as verified under
    /// `SUBJECT`, carrying the nonce's digest, issued now, as the provider would sign them.
    async fn nonce_and_claims(&self, provider: Provider, email: &str) -> (String, Value) {
        let answer = self.request_nonce().await;
        assert_eq!(answer.status, 200, "{}", answer.json());
        let nonce = text(&answer.json()["data"], "nonce").to_owned();
        let claims = claims(provider, email, &nonce, &self.keys, self.clock.now());
        (nonce, claims)
    }

    /// Signs in with `provider`'s ID token `token`, the nonce `nonce`, and the consent `DRAFT_1`.
    async fn sign_in_with(&self, provider: Provider, token: &str, nonce: &str) -> TestResponse {
        let body = json!({ "idToken": token, "nonce": nonce, "consentVersion": DRAFT_1 });
        self.post(route(provider), &body).await
    }

    /// Signs in with a fresh nonce and a token of `provider` signed with the test key, its claims
    /// those of `nonce_and_claims` as `change` leaves them.
    async fn sign_in_as(
        &self,
        provider: Provider,
        email: &str,
        change: impl FnOnce(&mut Value),
    ) -> TestResponse {
        let (nonce, mut claims) = self.nonce_and_claims(provider, email).await;
        change(&mut claims);
        let token = self.keys.sign_id_token(&claims);
        self.sign_in_with(provider, &token, &nonce).await
    }

    /// The metrics the internal port serves.
    async fn metrics(&self) -> String {
        let metrics = self.internal.get("/metrics").await;
        assert_eq!(metrics.status, 200);
        String::from_utf8(metrics.bytes().to_vec()).unwrap()
    }

    fn count(&self, sql_from: &str) -> String {
        self.postgres
            .psql(&format!("SELECT count(*) FROM {sql_from}"))
    }
}

/// The path of `provider`'s sign-in, under `/api/v1`.
fn route(provider: Provider) -> &'static str {
    match provider {
        Provider::Apple => "/auth/apple",
        Provider::Google => "/auth/google",
    }
}

/// The claims of an ID token of `provider` that vouches for `email` as verified under `SUBJECT`,
/// its `nonce` the digest of `nonce`, issued at `now` and expiring 10 minutes later, as the
/// provider would sign them for the app's audience.
fn claims(
    provider: Provider,
    email: &str,
    nonce: &str,
    keys: &TestKeys,
    now: OffsetDateTime,
) -> Value {
    let (issuer, audience) = match provider {
        Provider::Apple => ("https://appleid.apple.com", APPLE_AUDIENCE),
        Provider::Google => ("https://accounts.google.com", GOOGLE_AUDIENCE),
    };
    // The digest the app hands the provider: the server's own, which the crypto adapter's tests
    // pin to the SHA-256 of the nonce's text (BAR-16 plan R1).
    let secrets = RingSecrets::new(HmacKey::parse(&keys.hmac_key).unwrap());
    let digest = secrets.nonce(&Nonce::parse(nonce).unwrap()).to_hex();
    let issued_at = now.unix_timestamp();
    json!({
        "iss": issuer,
        "aud": audience,
        "sub": SUBJECT,
        "email": email,
        "email_verified": true,
        "nonce": digest,
        "iat": issued_at,
        "exp": issued_at + 600,
    })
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

/// Fails unless `metrics` counts `tokens` refresh tokens used again and `passkeys` passkeys whose
/// counter did not advance.
fn assert_security_events(metrics: &str, tokens: u32, passkeys: u32) {
    for (event, count) in [
        ("refresh_token_reused", tokens),
        ("passkey_counter_refused", passkeys),
    ] {
        let line = format!("\nsecurity_events_total{{event=\"{event}\"}} {count}\n");
        assert!(metrics.contains(&line), "{line} in {metrics}");
    }
}

/// The id of the user whom a sign-in's `data` names.
fn user_of(data: &Value) -> UserId {
    UserId::parse(text(&data["user"], "id")).unwrap()
}

/// A code of six digits that is not `code`: each of its digits moved one up, 9 to 0.
fn wrong(code: &str) -> String {
    code.chars()
        .map(|digit| {
            let next = (digit.to_digit(10).unwrap() + 1) % 10;
            char::from_digit(next, 10).unwrap()
        })
        .collect()
}

/// The id and the options of the ceremony whose start answered `started`, which must be a 200.
fn ceremony(started: &TestResponse) -> (String, PasskeyOptions) {
    assert_eq!(started.status, 200, "{}", started.json());
    ceremony_in(&started.json()["data"])
}

/// The same, from the `data` of the answer.
fn ceremony_in(data: &Value) -> (String, PasskeyOptions) {
    let options = PasskeyOptions::new(data["options"].to_string()).unwrap();
    (text(data, "ceremonyId").to_owned(), options)
}

fn base64url(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// The body in which a platform hands over `answer` to `ceremony`, its binary values in
/// base64url, with the members a platform adds that the server does not read and accepts
/// (BAR-95 plan R5).
fn registration_body(ceremony: &str, answer: &RegistrationAnswer) -> Value {
    let id = base64url(answer.credential_id.as_bytes());
    json!({
        "ceremonyId": ceremony,
        "credential": {
            "id": id,
            "rawId": id,
            "type": "public-key",
            "authenticatorAttachment": "platform",
            "clientExtensionResults": { "credProps": { "rk": true } },
            "response": {
                "clientDataJSON": base64url(&answer.client_data),
                "attestationObject": base64url(&answer.attestation_object),
                "transports": ["internal", "hybrid"],
            },
        },
    })
}

/// The same for a sign-in's `answer`.
fn sign_in_body(ceremony: &str, answer: &SignInAnswer) -> Value {
    let id = base64url(answer.credential_id.as_bytes());
    json!({
        "ceremonyId": ceremony,
        "credential": {
            "id": id,
            "rawId": id,
            "type": "public-key",
            "authenticatorAttachment": "platform",
            "clientExtensionResults": {},
            "response": {
                "clientDataJSON": base64url(&answer.client_data),
                "authenticatorData": base64url(&answer.authenticator_data),
                "signature": base64url(&answer.signature),
                "userHandle": base64url(answer.user_handle.as_uuid().as_bytes()),
            },
        },
    })
}

/// `body` with the member at the JSON pointer `pointer` set to `value`, or removed without one.
fn changed(body: &Value, pointer: &str, value: Option<Value>) -> Value {
    let mut changed = body.clone();
    match value {
        Some(value) => *changed.pointer_mut(pointer).unwrap() = value,
        None => {
            let (parent, name) = pointer.rsplit_once('/').unwrap();
            changed
                .pointer_mut(parent)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .remove(name)
                .unwrap();
        }
    }
    changed
}

/// Fails unless `response` is a 422 `VALIDATION_FAILED` whose one field is `field`, with
/// `message`.
fn assert_field(response: &TestResponse, field: &str, message: &str) {
    assert_error(response, 422, "VALIDATION_FAILED");
    assert_eq!(
        response.json()["error"]["fields"],
        json!({ field: [message] }),
        "{field}"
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
async fn a_sign_in_keeps_the_name_of_its_device_in_its_session_and_a_refresh_leaves_it() {
    let identity = Identity::start().await;

    let data = identity.sign_in_on(EMAIL, " Pixel 9 Pro ").await;
    let refreshed = identity.refresh(text(&data, "refreshToken")).await;

    assert_eq!(refreshed.status, 200, "{}", refreshed.json());
    assert_eq!(
        identity.postgres.psql(&format!(
            "SELECT device_name FROM barras.sessions WHERE user_id = '{}'",
            user_of(&data).as_uuid()
        )),
        "Pixel 9 Pro"
    );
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

/// The reuse is told once, by a count alone: whose session it ended is in the log (ADR-0046).
#[tokio::test]
async fn a_refresh_token_used_again_past_the_grace_is_one_security_event_with_no_id() {
    let identity = Identity::start().await;
    let signed_in = identity.sign_in(EMAIL).await;
    let first = text(&signed_in, "refreshToken");
    let session = identity
        .current_session(text(&signed_in, "accessToken"))
        .await;
    let rotated = identity.refresh(first).await;
    identity.clock.advance(Duration::seconds(31));
    let before = identity.metrics().await;

    let reused = identity.refresh(first).await;
    let again = identity.refresh(first).await;
    let after = identity.metrics().await;

    assert_eq!(rotated.status, 200, "{}", rotated.json());
    assert_security_events(&before, 0, 0);
    assert_error(&reused, 401, "SESSION_ENDED");
    assert_error(&again, 401, "SESSION_ENDED");
    assert_security_events(&after, 1, 0);
    assert!(!after.contains(&session), "{after}");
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

/// Closing a session ends its refreshes at once. Its access token still reads until it expires,
/// and changes no session (ADR-0047).
#[tokio::test]
async fn a_device_closes_another_whose_access_token_then_reads_and_closes_none() {
    let identity = Identity::start().await;
    let lost = identity.sign_in_on(EMAIL, "Pixel 9 Pro").await;
    identity.clock.advance(Duration::MINUTE);
    let kept = identity.sign_in_on(EMAIL, "iPad").await;
    let (lost_token, kept_token) = (text(&lost, "accessToken"), text(&kept, "accessToken"));
    let names_and_current = |sessions: &[Value]| {
        let pairs = sessions
            .iter()
            .map(|session| json!([session["deviceName"], session["current"]]));
        pairs.collect::<Vec<_>>()
    };

    let from_lost = identity.sessions(lost_token).await;
    let from_kept = identity.sessions(kept_token).await;
    let closed = identity
        .close_session(kept_token, text(&from_kept[1], "id"))
        .await;
    let refreshed = identity.refresh(text(&lost, "refreshToken")).await;
    let still_read = identity.sessions(lost_token).await;
    let closes_the_other = identity
        .close_session(lost_token, text(&from_kept[0], "id"))
        .await;
    let ends_the_others = identity.post_nothing(END_OTHERS, Some(lost_token)).await;

    assert_eq!(
        names_and_current(&from_lost),
        [json!(["iPad", false]), json!(["Pixel 9 Pro", true])]
    );
    assert_eq!(
        names_and_current(&from_kept),
        [json!(["iPad", true]), json!(["Pixel 9 Pro", false])]
    );
    assert_eq!(closed.status, 200, "{}", closed.json());
    assert_eq!(closed.json()["data"], Value::Null);
    assert_error(&refreshed, 401, "SESSION_ENDED");
    assert_eq!(names_and_current(&still_read), [json!(["iPad", false])]);
    assert_error(&closes_the_other, 401, "SESSION_ENDED");
    assert_error(&ends_the_others, 401, "SESSION_ENDED");
    let kept_refreshed = identity.refresh(text(&kept, "refreshToken")).await;
    assert_eq!(kept_refreshed.status, 200, "{}", kept_refreshed.json());
}

#[tokio::test]
async fn a_session_of_another_person_and_one_that_does_not_exist_are_not_found() {
    let identity = Identity::start().await;
    let ana = identity.sign_in(EMAIL).await;
    let luis = identity.sign_in(OTHER_EMAIL).await;
    let ana_token = text(&ana, "accessToken");
    let of_luis = identity.current_session(text(&luis, "accessToken")).await;

    let another_s = identity.close_session(ana_token, &of_luis).await;
    let unknown = identity
        .close_session(ana_token, &SessionId::generate().to_string())
        .await;
    let not_canonical = identity
        .close_session(ana_token, &of_luis.to_uppercase())
        .await;

    assert_error(&another_s, 404, "SESSION_NOT_FOUND");
    assert_error(&unknown, 404, "SESSION_NOT_FOUND");
    assert_error(&not_canonical, 404, "ROUTE_NOT_FOUND");
    let refreshed = identity.refresh(text(&luis, "refreshToken")).await;
    assert_eq!(refreshed.status, 200, "{}", refreshed.json());
}

#[tokio::test]
async fn ending_the_others_closes_every_other_session_of_the_person_and_no_one_else_s() {
    let identity = Identity::start().await;
    let first = identity.sign_in(EMAIL).await;
    let second = identity.sign_in(EMAIL).await;
    let asking = identity.sign_in(EMAIL).await;
    let luis = identity.sign_in(OTHER_EMAIL).await;
    let access_token = text(&asking, "accessToken");

    let ended = identity.post_nothing(END_OTHERS, Some(access_token)).await;

    assert_eq!(ended.status, 200, "{}", ended.json());
    assert_eq!(ended.json()["data"], json!({ "ended": 2 }));
    assert_eq!(identity.sessions(access_token).await.len(), 1);
    for closed in [first, second] {
        let refreshed = identity.refresh(text(&closed, "refreshToken")).await;
        assert_error(&refreshed, 401, "SESSION_ENDED");
    }
    for live in [asking, luis] {
        let refreshed = identity.refresh(text(&live, "refreshToken")).await;
        assert_eq!(refreshed.status, 200, "{}", refreshed.json());
    }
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

#[tokio::test]
async fn the_consents_a_user_gave_keep_the_text_of_each_and_agree_with_me() {
    let identity = Identity::start().await;
    let signed_in = identity.sign_in(EMAIL).await;
    let access_token = text(&signed_in, "accessToken");
    let draft_1 = identity.client.get("/api/v1/consent").await.json()["data"]["text"].clone();
    identity.postgres.psql(PUBLISH_DRAFT_2);
    let consents = |response: &TestResponse| {
        let data = response.json()["data"].clone();
        let listed = data["consents"].as_array().cloned().unwrap_or_default();
        listed
            .iter()
            .map(|consent| {
                let current = consent["current"].clone();
                (consent["version"].clone(), consent["text"].clone(), current)
            })
            .collect::<Vec<_>>()
    };

    let behind = identity.get_signed_in("/me/consents", access_token).await;
    identity.clock.advance(Duration::MINUTE);
    let accepted = identity
        .post_signed_in(
            "/me/consent",
            access_token,
            &json!({ "consentVersion": "draft-2" }),
        )
        .await;
    let after = identity.get_signed_in("/me/consents", access_token).await;
    let me = identity.get_signed_in("/me", access_token).await;

    assert_eq!(behind.status, 200, "{}", behind.json());
    assert_eq!(
        consents(&behind),
        [(json!(DRAFT_1), draft_1.clone(), json!(false))],
        "draft-2 is the current version, which the user has not accepted"
    );
    assert_eq!(accepted.status, 200, "{}", accepted.json());
    assert_eq!(after.status, 200, "{}", after.json());
    assert_eq!(
        consents(&after),
        [
            (json!("draft-2"), json!("draft two"), json!(true)),
            (json!(DRAFT_1), draft_1, json!(false)),
        ]
    );
    assert_eq!(me.json()["data"]["consentCurrent"], true);
}

// An access token may outlive its account by up to 15 minutes. The account and the writes that
// check their session send such a person to sign in again (BAR-97 spec §3.20).
#[tokio::test]
async fn a_person_whose_account_is_gone_is_sent_to_sign_in() {
    let identity = Identity::start().await;
    let signed_in = identity.sign_in(EMAIL).await;
    let access_token = text(&signed_in, "accessToken");
    let registered = identity
        .register(access_token, &SoftAuthenticator::new(RELYING_PARTY))
        .await;
    assert_eq!(registered.status, 200, "{}", registered.json());
    let passkey = text(&identity.passkeys(access_token).await[0], "id").to_owned();
    let session = identity.current_session(access_token).await;
    let (ceremony, options) = identity.registration_options(access_token).await;
    let answer = SoftAuthenticator::new(RELYING_PARTY).register(&options, ORIGIN);
    let registration = registration_body(&ceremony, &answer);

    identity.postgres.psql(&format!(
        "DELETE FROM barras.refresh_tokens WHERE session_id IN \
             (SELECT id FROM barras.sessions WHERE user_id = '{user}'); \
         DELETE FROM barras.sessions WHERE user_id = '{user}'; \
         DELETE FROM barras.user_identities WHERE user_id = '{user}'; \
         DELETE FROM barras.user_consents WHERE user_id = '{user}'; \
         DELETE FROM barras.passkeys WHERE user_id = '{user}'; \
         DELETE FROM barras.users WHERE id = '{user}'",
        user = user_of(&signed_in),
    ));

    let answers = [
        identity.get_signed_in("/me", access_token).await,
        identity
            .post_signed_in(REGISTRATION, access_token, &registration)
            .await,
        identity.remove_passkey(access_token, &passkey).await,
        identity.close_session(access_token, &session).await,
        identity.post_nothing(END_OTHERS, Some(access_token)).await,
        identity.ask_for_deletion(access_token, "in_30_days").await,
        identity.cancel_deletion(access_token).await,
    ];

    for answer in &answers {
        assert_error(answer, 401, "SESSION_ENDED");
        assert_eq!(answer.header("www-authenticate"), Some("Bearer"));
    }
    assert_eq!(identity.count("barras.users"), "0");
    assert_eq!(identity.count("barras.account_deletions"), "0");
}

// Asking for the deletion ends every session of the person at once; within the 30 days a sign-in
// shows the time due, and cancels nothing, while cancelling clears it (BAR-97 spec §3.10).
#[tokio::test]
async fn asking_for_the_deletion_ends_every_session_and_a_sign_in_shows_it_until_it_is_cancelled() {
    let identity = Identity::start().await;
    let first = identity.sign_in(EMAIL).await;
    let second = identity.sign_in(EMAIL).await;

    let asked = identity
        .ask_for_deletion(text(&first, "accessToken"), "in_30_days")
        .await;

    assert_eq!(asked.status, 200, "{}", asked.json());
    let due_at = text(&asked.json()["data"], "dueAt").to_owned();
    for signed_in in [&first, &second] {
        let refreshed = identity.refresh(text(signed_in, "refreshToken")).await;
        assert_error(&refreshed, 401, "SESSION_ENDED");
    }
    let again = identity.sign_in(EMAIL).await;
    let access_token = text(&again, "accessToken");
    let me = identity.get_signed_in("/me", access_token).await;
    assert_eq!(again["newUser"], false);
    assert_eq!(again["user"]["id"], first["user"]["id"]);
    assert_eq!(again["user"]["deletionDueAt"], due_at.as_str());
    assert_eq!(me.status, 200, "{}", me.json());
    assert_eq!(me.json()["data"], again["user"]);

    let cancelled = identity.cancel_deletion(access_token).await;

    assert_eq!(cancelled.status, 200, "{}", cancelled.json());
    assert_eq!(cancelled.json()["data"]["id"], first["user"]["id"]);
    assert_eq!(cancelled.json()["data"]["deletionDueAt"], Value::Null);
    let me = identity.get_signed_in("/me", access_token).await;
    assert_eq!(me.json()["data"]["deletionDueAt"], Value::Null);
    let refreshed = identity.refresh(text(&again, "refreshToken")).await;
    assert_eq!(refreshed.status, 200, "{}", refreshed.json());
}

// No sign-in route says that a deletion is pending before the person has proved who they are
// (BAR-97 spec §3.10): the code's request and a wrong code answer as for anyone else.
#[tokio::test]
async fn before_proof_a_sign_in_answers_the_same_with_and_without_a_deletion_pending() {
    let identity = Identity::start().await;
    let pending = identity.sign_in(EMAIL).await;
    identity.sign_in(OTHER_EMAIL).await;
    let asked = identity
        .ask_for_deletion(text(&pending, "accessToken"), "in_24_hours")
        .await;
    assert_eq!(asked.status, 200, "{}", asked.json());
    let sent = identity.mailer.sent().len();

    let requested = [
        identity.request_code(EMAIL).await,
        identity.request_code(OTHER_EMAIL).await,
    ];
    let guessed = [
        identity
            .verify(EMAIL, &wrong(&identity.code_sent_to(EMAIL)))
            .await,
        identity
            .verify(OTHER_EMAIL, &wrong(&identity.code_sent_to(OTHER_EMAIL)))
            .await,
    ];

    assert_eq!(requested[0].status, 200, "{}", requested[0].json());
    assert_eq!(
        (requested[0].status, requested[0].json()),
        (requested[1].status, requested[1].json())
    );
    assert_eq!(identity.mailer.sent().len(), sent + 2);
    assert_eq!(guessed[0].error_code().as_deref(), Some("CODE_INVALID"));
    assert_eq!(
        (guessed[0].status, guessed[0].json()),
        (guessed[1].status, guessed[1].json())
    );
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
async fn a_nonce_and_an_apple_token_that_carries_its_digest_sign_a_new_user_up() {
    let identity = Identity::start().await;

    let signed_in = identity.sign_in_as(Provider::Apple, EMAIL, |_| {}).await;

    assert_eq!(signed_in.status, 200, "{}", signed_in.json());
    let data = signed_in.json()["data"].clone();
    assert_eq!(data["newUser"], true);
    assert_eq!(data["user"]["email"], EMAIL);
    assert_eq!(data["user"]["consentVersion"], DRAFT_1);
    assert_eq!(text(&data, "refreshToken").len(), 43);
    let me = identity
        .get_signed_in("/me", text(&data, "accessToken"))
        .await;
    assert_eq!(me.status, 200, "{}", me.json());
    assert_eq!(me.json()["data"], data["user"]);
}

#[tokio::test]
async fn the_same_subject_on_google_is_another_identity() {
    let identity = Identity::start().await;
    let apple = identity.sign_in_as(Provider::Apple, EMAIL, |_| {}).await;

    let google = identity
        .sign_in_as(Provider::Google, "luis@gmail.com", |_| {})
        .await;

    assert_eq!(apple.status, 200, "{}", apple.json());
    assert_eq!(google.status, 200, "{}", google.json());
    assert_eq!(google.json()["data"]["newUser"], true);
    assert_ne!(
        google.json()["data"]["user"]["id"],
        apple.json()["data"]["user"]["id"]
    );
    assert_eq!(
        identity.count(&format!(
            "barras.user_identities WHERE subject = '{SUBJECT}'"
        )),
        "2"
    );
}

#[tokio::test]
async fn a_google_token_of_a_workspace_account_links_to_the_user_its_address_holds() {
    let identity = Identity::start().await;
    let by_code = identity.sign_in(EMAIL).await;

    let google = identity
        .sign_in_as(Provider::Google, EMAIL, |claims| {
            claims["hd"] = json!("barras.test");
        })
        .await;

    assert_eq!(google.status, 200, "{}", google.json());
    let data = google.json()["data"].clone();
    assert_eq!(data["newUser"], false);
    assert_eq!(data["user"]["id"], by_code["user"]["id"]);
    let me = identity
        .get_signed_in("/me", text(&data, "accessToken"))
        .await;
    assert_eq!(me.json()["data"], by_code["user"]);
    assert_eq!(identity.count("barras.users"), "1");
}

// Q1: Google is authoritative only for a `gmail.com` address or a Workspace account's, so any
// other address it calls verified neither links nor creates (BAR-16 plan R5).
#[tokio::test]
async fn a_google_address_neither_gmail_nor_of_a_workspace_account_answers_403_and_creates_nothing()
{
    let identity = Identity::start().await;
    identity.sign_in(EMAIL).await;

    let held = identity.sign_in_as(Provider::Google, EMAIL, |_| {}).await;
    let free = identity
        .sign_in_as(Provider::Google, OTHER_EMAIL, |_| {})
        .await;

    assert_error(&held, 403, "EMAIL_NOT_VERIFIED");
    assert_error(&free, 403, "EMAIL_NOT_VERIFIED");
    assert_eq!(identity.count("barras.users"), "1");
    assert_eq!(
        identity.count("barras.user_identities WHERE provider = 'google'"),
        "0"
    );
}

// A `gmail.com` address too: Google's word counts for it only when Google gives it.
#[tokio::test]
async fn an_address_the_provider_does_not_call_verified_answers_403() {
    let identity = Identity::start().await;

    for (provider, email) in [
        (Provider::Apple, EMAIL),
        (Provider::Google, "ana@gmail.com"),
    ] {
        let answer = identity
            .sign_in_as(provider, email, |claims| {
                claims["email_verified"] = json!(false);
            })
            .await;

        assert_error(&answer, 403, "EMAIL_NOT_VERIFIED");
    }
    assert_eq!(identity.count("barras.users"), "0");
}

#[tokio::test]
async fn a_nonce_presented_again_answers_401_with_the_bearer_challenge() {
    let identity = Identity::start().await;
    let (nonce, claims) = identity.nonce_and_claims(Provider::Apple, EMAIL).await;
    let token = identity.keys.sign_id_token(&claims);

    let first = identity.sign_in_with(Provider::Apple, &token, &nonce).await;
    let again = identity.sign_in_with(Provider::Apple, &token, &nonce).await;

    assert_eq!(first.status, 200, "{}", first.json());
    assert_error(&again, 401, "ID_TOKEN_INVALID");
    assert_eq!(again.header("www-authenticate"), Some("Bearer"));
}

#[tokio::test]
async fn a_token_signed_by_another_key_or_sent_to_the_other_provider_answers_401() {
    let identity = Identity::start().await;
    let (nonce, claims) = identity.nonce_and_claims(Provider::Google, EMAIL).await;

    let forged = identity.keys.sign_id_token_with_another_key(&claims);
    let forged = identity
        .sign_in_with(Provider::Google, &forged, &nonce)
        .await;
    let google = identity.keys.sign_id_token(&claims);
    let elsewhere = identity
        .sign_in_with(Provider::Apple, &google, &nonce)
        .await;

    assert_error(&forged, 401, "ID_TOKEN_INVALID");
    assert_error(&elsewhere, 401, "ID_TOKEN_INVALID");
}

#[tokio::test]
async fn a_provider_sign_in_under_a_consent_no_longer_current_is_refused() {
    let identity = Identity::start().await;
    identity.postgres.psql(PUBLISH_DRAFT_2);

    let answer = identity.sign_in_as(Provider::Apple, EMAIL, |_| {}).await;

    assert_error(&answer, 409, "CONSENT_OUTDATED");
    assert_eq!(identity.count("barras.users"), "0");
}

#[tokio::test]
async fn a_provider_sign_in_body_that_breaks_a_rule_names_its_field() {
    let identity = Identity::start().await;
    let (nonce, claims) = identity.nonce_and_claims(Provider::Apple, EMAIL).await;
    let token = identity.keys.sign_id_token(&claims);
    let bodies = [
        (
            json!({ "idToken": token, "nonce": &nonce[1..], "consentVersion": DRAFT_1 }),
            "nonce",
            "is not valid",
        ),
        (
            json!({ "idToken": "", "nonce": nonce, "consentVersion": DRAFT_1 }),
            "idToken",
            "is not valid",
        ),
        (
            json!({ "idToken": token, "nonce": nonce }),
            "consentVersion",
            "is required",
        ),
    ];

    for (body, field, message) in bodies {
        let answer = identity.post("/auth/apple", &body).await;

        assert_error(&answer, 422, "VALIDATION_FAILED");
        assert_eq!(
            answer.json()["error"]["fields"],
            json!({ field: [message] }),
            "{body}"
        );
    }
}

// The limit counts fixed minutes on Valkey's clock, so the requests may straddle the end of one:
// a minute holds 60 at most, and two hold 120.
#[tokio::test]
async fn the_sixty_first_nonce_in_a_minute_from_one_address_is_refused_with_a_retry_after() {
    let identity = Identity::start().await;

    let mut issued = 0;
    let refused = loop {
        let answer = identity.request_nonce().await;
        if answer.status != 200 {
            break answer;
        }
        issued += 1;
        assert!(issued <= 120, "no nonce was refused");
    };

    assert_error(&refused, 429, "RATE_LIMITED");
    assert!(issued >= 60, "refused after {issued}");
    let retry_after: u64 = refused.header("retry-after").unwrap().parse().unwrap();
    assert!((1..=60).contains(&retry_after), "{retry_after}");
}

#[tokio::test]
async fn before_its_key_set_is_loaded_a_provider_sign_in_is_unavailable() {
    let identity = Identity::start_with(ValkeyContainer::start().await, KeySets::NotLoaded).await;

    let apple = identity.sign_in_as(Provider::Apple, EMAIL, |_| {}).await;
    let google = identity
        .sign_in_as(Provider::Google, "ana@gmail.com", |_| {})
        .await;

    assert_error(&apple, 503, "SIGN_IN_UNAVAILABLE");
    assert_error(&google, 503, "SIGN_IN_UNAVAILABLE");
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

// The bodies carry the members a platform adds and the server does not read, such as
// `clientExtensionResults` and `response.transports`: every answer of a passkey below is accepted
// with them (BAR-95 plan R5).
#[tokio::test]
async fn a_passkey_registered_after_a_sign_in_signs_its_user_in_with_tokens_that_read_and_refresh()
{
    let identity = Identity::start().await;
    let signed_in = identity.sign_in(EMAIL).await;
    let user = user_of(&signed_in);
    let authenticator = SoftAuthenticator::new(RELYING_PARTY);

    let registered = identity
        .register(text(&signed_in, "accessToken"), &authenticator)
        .await;
    let passkey = identity.sign_in_with_passkey(&authenticator, user, 1).await;
    let data = passkey.json()["data"].clone();
    let me = identity
        .get_signed_in("/me", text(&data, "accessToken"))
        .await;
    let refreshed = identity.refresh(text(&data, "refreshToken")).await;

    assert_eq!(registered.status, 200, "{}", registered.json());
    let passkey_id = text(&registered.json()["data"], "id").to_owned();
    assert_eq!(
        identity.count(&format!(
            "barras.passkeys WHERE id = '{passkey_id}' AND user_id = '{}'",
            user.as_uuid()
        )),
        "1"
    );
    let now = identity.clock.now();
    let second = format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.",
        now.year(),
        u8::from(now.month()),
        now.day(),
        now.hour(),
        now.minute(),
        now.second()
    );
    let created_at = text(&registered.json()["data"], "createdAt").to_owned();
    assert!(created_at.starts_with(&second), "{created_at} at {now}");
    assert_eq!(passkey.status, 200, "{}", passkey.json());
    assert_eq!(data["newUser"], false);
    assert_eq!(data["user"], signed_in["user"]);
    assert_eq!(me.status, 200, "{}", me.json());
    assert_eq!(me.json()["data"], signed_in["user"]);
    assert_eq!(refreshed.status, 200, "{}", refreshed.json());
    assert_eq!(refreshed.json()["data"]["user"], signed_in["user"]);
}

#[tokio::test]
async fn the_registration_routes_without_a_token_answer_unauthenticated() {
    let identity = Identity::start().await;
    let authenticator = SoftAuthenticator::new(RELYING_PARTY);
    let (ceremony, options) = identity.sign_in_options().await;
    let body = registration_body(&ceremony, &authenticator.register(&options, ORIGIN));

    let options = identity.post_nothing(REGISTRATION_OPTIONS, None).await;
    let registration = identity.post(REGISTRATION, &body).await;

    assert_error(&options, 401, "UNAUTHENTICATED");
    assert_error(&registration, 401, "UNAUTHENTICATED");
}

// Each body breaks one rule of R5 and is refused before its ceremony is taken, so the body that
// breaks none finishes the same ceremony afterwards.
#[tokio::test]
async fn each_rule_a_registration_breaks_is_its_field_and_spends_nothing() {
    let identity = Identity::start().await;
    let signed_in = identity.sign_in(EMAIL).await;
    let access_token = text(&signed_in, "accessToken");
    let authenticator = SoftAuthenticator::new(RELYING_PARTY);
    let (ceremony, options) = identity.registration_options(access_token).await;
    let body = registration_body(&ceremony, &authenticator.register(&options, ORIGIN));
    let credential_id = authenticator.credential_id();
    let breaks = [
        (
            "/credential/rawId",
            Some(json!(URL_SAFE.encode(credential_id.as_bytes()))),
            "credential.rawId",
            "is not valid",
        ),
        // One byte whose last character carries bits that are not zero: not canonical.
        (
            "/credential/response/clientDataJSON",
            Some(json!("AR")),
            "credential.response.clientDataJSON",
            "is not valid",
        ),
        (
            "/credential/rawId",
            Some(json!(base64url(&[7; 1024]))),
            "credential.rawId",
            "is not valid",
        ),
        (
            "/credential/id",
            Some(json!(base64url(&[7; 16]))),
            "credential.id",
            "is not valid",
        ),
        (
            "/credential/type",
            Some(json!("Public-Key")),
            "credential.type",
            "is not valid",
        ),
        (
            "/credential/response/attestationObject",
            Some(json!("")),
            "credential.response.attestationObject",
            "is not valid",
        ),
        (
            "/credential/response/attestationObject",
            None,
            "credential.response.attestationObject",
            "is required",
        ),
        (
            "/ceremonyId",
            Some(json!(&ceremony[1..])),
            "ceremonyId",
            "is not valid",
        ),
    ];

    for (pointer, value, field, message) in breaks {
        let broken = changed(&body, pointer, value);
        let answer = identity
            .post_signed_in(REGISTRATION, access_token, &broken)
            .await;

        assert_field(&answer, field, message);
    }
    let untouched = identity
        .post_signed_in(REGISTRATION, access_token, &body)
        .await;
    assert_eq!(untouched.status, 200, "{}", untouched.json());
}

#[tokio::test]
async fn each_rule_a_passkey_sign_in_breaks_is_its_field_and_spends_nothing() {
    let identity = Identity::start().await;
    let signed_in = identity.sign_in(EMAIL).await;
    let user = user_of(&signed_in);
    let authenticator = SoftAuthenticator::new(RELYING_PARTY);
    let registered = identity
        .register(text(&signed_in, "accessToken"), &authenticator)
        .await;
    assert_eq!(registered.status, 200, "{}", registered.json());
    let (ceremony, options) = identity.sign_in_options().await;
    let answer = authenticator.sign_in(&options, ORIGIN, user, 1);
    let body = sign_in_body(&ceremony, &answer);
    let breaks = [
        (
            "/credential/response/userHandle",
            None,
            "credential.response.userHandle",
            "is required",
        ),
        (
            "/credential/response/userHandle",
            Some(json!(base64url(&[1; 15]))),
            "credential.response.userHandle",
            "is not valid",
        ),
        (
            "/credential/response/userHandle",
            Some(json!(base64url(&[1; 17]))),
            "credential.response.userHandle",
            "is not valid",
        ),
        (
            "/credential/response/authenticatorData",
            Some(json!(URL_SAFE.encode(&answer.authenticator_data))),
            "credential.response.authenticatorData",
            "is not valid",
        ),
        (
            "/credential/response/signature",
            Some(json!("")),
            "credential.response.signature",
            "is not valid",
        ),
        (
            "/credential/type",
            Some(json!("password")),
            "credential.type",
            "is not valid",
        ),
    ];

    for (pointer, value, field, message) in breaks {
        let answer = identity
            .post(PASSKEY_SIGN_IN, &changed(&body, pointer, value))
            .await;

        assert_field(&answer, field, message);
    }
    let untouched = identity.post(PASSKEY_SIGN_IN, &body).await;
    assert_eq!(untouched.status, 200, "{}", untouched.json());
    assert_eq!(untouched.json()["data"]["newUser"], false);
}

#[tokio::test]
async fn a_ceremony_finishes_once_and_only_at_the_route_that_started_it() {
    let identity = Identity::start().await;
    let signed_in = identity.sign_in(EMAIL).await;
    let access_token = text(&signed_in, "accessToken");
    let user = user_of(&signed_in);
    let authenticator = SoftAuthenticator::new(RELYING_PARTY);

    let (ceremony, options) = identity.registration_options(access_token).await;
    let registration = registration_body(&ceremony, &authenticator.register(&options, ORIGIN));
    let registered = identity
        .post_signed_in(REGISTRATION, access_token, &registration)
        .await;
    let registered_again = identity
        .post_signed_in(REGISTRATION, access_token, &registration)
        .await;
    let (ceremony, options) = identity.sign_in_options().await;
    let sign_in = sign_in_body(&ceremony, &authenticator.sign_in(&options, ORIGIN, user, 1));
    let passkey = identity.post(PASSKEY_SIGN_IN, &sign_in).await;
    let passkey_again = identity.post(PASSKEY_SIGN_IN, &sign_in).await;
    let (ceremony, options) = identity.registration_options(access_token).await;
    let registration_at_sign_in = identity
        .post(
            PASSKEY_SIGN_IN,
            &sign_in_body(&ceremony, &authenticator.sign_in(&options, ORIGIN, user, 2)),
        )
        .await;
    let (ceremony, options) = identity.sign_in_options().await;
    let another = SoftAuthenticator::new(RELYING_PARTY);
    let sign_in_at_registration = identity
        .post_signed_in(
            REGISTRATION,
            access_token,
            &registration_body(&ceremony, &another.register(&options, ORIGIN)),
        )
        .await;

    assert_eq!(registered.status, 200, "{}", registered.json());
    assert_error(&registered_again, 401, "PASSKEY_INVALID");
    assert_eq!(passkey.status, 200, "{}", passkey.json());
    assert_error(&passkey_again, 401, "PASSKEY_INVALID");
    assert_error(&registration_at_sign_in, 401, "PASSKEY_INVALID");
    assert_error(&sign_in_at_registration, 401, "PASSKEY_INVALID");
}

// Another user's token finishing a registration's ceremony: the ceremony names the user who
// started it, so it is refused, and spent, so its own user cannot finish it either.
#[tokio::test]
async fn a_registration_finishes_only_for_the_user_who_started_it() {
    let identity = Identity::start().await;
    let ana = identity.sign_in(EMAIL).await;
    let bea = identity.sign_in("bea@barras.test").await;
    let authenticator = SoftAuthenticator::new(RELYING_PARTY);
    let (ceremony, options) = identity
        .registration_options(text(&ana, "accessToken"))
        .await;
    let body = registration_body(&ceremony, &authenticator.register(&options, ORIGIN));

    let by_bea = identity
        .post_signed_in(REGISTRATION, text(&bea, "accessToken"), &body)
        .await;
    let by_ana = identity
        .post_signed_in(REGISTRATION, text(&ana, "accessToken"), &body)
        .await;

    assert_error(&by_bea, 401, "PASSKEY_INVALID");
    assert_error(&by_ana, 401, "PASSKEY_INVALID");
    assert_eq!(identity.count("barras.passkeys"), "0");
}

// One user's passkey answered with another's id as its user handle, which the signature does not
// cover: the server holds the handle to the passkey's user, so no session starts for the other,
// and the passkey still signs in its own user.
#[tokio::test]
async fn a_passkey_signs_in_the_user_who_holds_it_alone() {
    let identity = Identity::start().await;
    let ana = identity.sign_in(EMAIL).await;
    let bea = identity.sign_in("bea@barras.test").await;
    let authenticator = SoftAuthenticator::new(RELYING_PARTY);
    let registered = identity
        .register(text(&ana, "accessToken"), &authenticator)
        .await;
    assert_eq!(registered.status, 200, "{}", registered.json());
    let sessions = |data: &Value| {
        let user = user_of(data).as_uuid();
        identity.count(&format!("barras.sessions WHERE user_id = '{user}'"))
    };

    let as_bea = identity
        .sign_in_with_passkey(&authenticator, user_of(&bea), 1)
        .await;
    let as_ana = identity
        .sign_in_with_passkey(&authenticator, user_of(&ana), 1)
        .await;

    assert_error(&as_bea, 401, "PASSKEY_INVALID");
    assert_eq!(sessions(&bea), "1");
    assert_eq!(as_ana.status, 200, "{}", as_ana.json());
    assert_eq!(as_ana.json()["data"]["user"], ana["user"]);
    assert_eq!(sessions(&ana), "2");
}

/// The refusal is that of any other answer: only the count tells them apart (ADR-0046).
#[tokio::test]
async fn a_passkey_whose_counter_does_not_advance_is_refused_and_is_one_security_event() {
    let identity = Identity::start().await;
    let signed_in = identity.sign_in(EMAIL).await;
    let access_token = text(&signed_in, "accessToken");
    let user = user_of(&signed_in);
    let authenticator = SoftAuthenticator::new(RELYING_PARTY);
    let registered = identity.register(access_token, &authenticator).await;
    assert_eq!(registered.status, 200, "{}", registered.json());

    let advanced = identity.sign_in_with_passkey(&authenticator, user, 5).await;
    let before = identity.metrics().await;
    let went_back = identity.sign_in_with_passkey(&authenticator, user, 3).await;
    let after = identity.metrics().await;
    let id = text(&identity.passkeys(access_token).await[0], "id").to_owned();

    assert_eq!(advanced.status, 200, "{}", advanced.json());
    assert_security_events(&before, 0, 0);
    assert_error(&went_back, 401, "PASSKEY_INVALID");
    assert_security_events(&after, 0, 1);
    assert!(!after.contains(&id), "{after}");
}

/// The phone may still offer a passkey the server no longer holds: its sign-in is refused as that
/// of any passkey unknown to the server (BAR-97 spec §3.5).
#[tokio::test]
async fn a_passkey_is_listed_with_its_last_use_and_once_removed_signs_no_one_in() {
    let identity = Identity::start().await;
    let signed_in = identity.sign_in(EMAIL).await;
    let access_token = text(&signed_in, "accessToken");
    let authenticator = SoftAuthenticator::new(RELYING_PARTY);
    let (ceremony, options) = identity.registration_options(access_token).await;
    let mut body = registration_body(&ceremony, &authenticator.register(&options, ORIGIN));
    body["deviceName"] = json!("Pixel 9 Pro");
    let registered = identity
        .post_signed_in(REGISTRATION, access_token, &body)
        .await;
    assert_eq!(registered.status, 200, "{}", registered.json());

    let unused = identity.passkeys(access_token).await;
    identity.clock.advance(Duration::MINUTE);
    let with_it = identity
        .sign_in_with_passkey(&authenticator, user_of(&signed_in), 1)
        .await;
    let used = identity.passkeys(access_token).await;
    let opened = identity.sessions(access_token).await;
    let id = text(&used[0], "id");
    let removed = identity.remove_passkey(access_token, id).await;
    let left = identity.passkeys(access_token).await;
    let again = identity.remove_passkey(access_token, id).await;
    let refused = identity
        .sign_in_with_passkey(&authenticator, user_of(&signed_in), 2)
        .await;

    assert_eq!(unused.len(), 1);
    assert_eq!(unused[0]["deviceName"], "Pixel 9 Pro");
    assert_eq!(unused[0]["lastUsedAt"], Value::Null);
    assert_eq!(with_it.status, 200, "{}", with_it.json());
    // The passkey was last used when the session it opened began.
    assert_ne!(used[0]["lastUsedAt"], used[0]["createdAt"]);
    assert_eq!(used[0]["lastUsedAt"], opened[0]["createdAt"]);
    assert_eq!(removed.status, 200, "{}", removed.json());
    assert_eq!(removed.json()["data"], Value::Null);
    assert_eq!(left, [] as [Value; 0]);
    assert_error(&again, 404, "PASSKEY_NOT_FOUND");
    assert_error(&refused, 401, "PASSKEY_INVALID");
    // Removing a passkey ends no session, not even the one it signed in.
    let of_the_passkey = with_it.json()["data"].clone();
    let refreshed = identity
        .refresh(text(&of_the_passkey, "refreshToken"))
        .await;
    assert_eq!(refreshed.status, 200, "{}", refreshed.json());
}

#[tokio::test]
async fn a_credential_registered_already_answers_409() {
    let identity = Identity::start().await;
    let signed_in = identity.sign_in(EMAIL).await;
    let access_token = text(&signed_in, "accessToken");
    let authenticator = SoftAuthenticator::new(RELYING_PARTY);

    let registered = identity.register(access_token, &authenticator).await;
    let again = identity.register(access_token, &authenticator).await;

    assert_eq!(registered.status, 200, "{}", registered.json());
    assert_error(&again, 409, "PASSKEY_ALREADY_REGISTERED");
    assert_eq!(identity.count("barras.passkeys"), "1");
}

#[tokio::test]
async fn a_user_with_five_passkeys_cannot_start_a_sixth() {
    let identity = Identity::start().await;
    let signed_in = identity.sign_in(EMAIL).await;
    let access_token = text(&signed_in, "accessToken");
    for _ in 0..5 {
        let registered = identity
            .register(access_token, &SoftAuthenticator::new(RELYING_PARTY))
            .await;
        assert_eq!(registered.status, 200, "{}", registered.json());
    }

    let sixth = identity
        .post_nothing(REGISTRATION_OPTIONS, Some(access_token))
        .await;

    assert_error(&sixth, 409, "PASSKEY_LIMIT_REACHED");
}

#[tokio::test]
async fn a_sign_in_older_than_ten_minutes_cannot_register_a_passkey() {
    let identity = Identity::start().await;
    let signed_in = identity.sign_in(EMAIL).await;
    let access_token = text(&signed_in, "accessToken");
    let authenticator = SoftAuthenticator::new(RELYING_PARTY);
    let (ceremony, options) = identity.registration_options(access_token).await;
    let body = registration_body(&ceremony, &authenticator.register(&options, ORIGIN));
    identity.clock.advance(Duration::minutes(11));

    let options = identity
        .post_nothing(REGISTRATION_OPTIONS, Some(access_token))
        .await;
    let registration = identity
        .post_signed_in(REGISTRATION, access_token, &body)
        .await;

    assert_error(&options, 403, "RECENT_SIGN_IN_REQUIRED");
    assert_error(&registration, 403, "RECENT_SIGN_IN_REQUIRED");
    assert_eq!(identity.count("barras.passkeys"), "0");
}

#[tokio::test]
async fn a_session_closed_from_another_device_cannot_finish_its_registration() {
    let identity = Identity::start().await;
    let lost = identity.sign_in(EMAIL).await;
    let lost = text(&lost, "accessToken");
    let kept = identity.sign_in(EMAIL).await;
    let authenticator = SoftAuthenticator::new(RELYING_PARTY);
    let (ceremony, options) = identity.registration_options(lost).await;
    let body = registration_body(&ceremony, &authenticator.register(&options, ORIGIN));
    let closed = identity
        .close_session(
            text(&kept, "accessToken"),
            &identity.current_session(lost).await,
        )
        .await;
    assert_eq!(closed.status, 200);

    let registration = identity.post_signed_in(REGISTRATION, lost, &body).await;

    assert_error(&registration, 401, "SESSION_ENDED");
    assert_eq!(identity.count("barras.passkeys"), "0");
}

// The nonce and the two starts of a ceremony share the client's limit, `sign_in_peer`. It counts
// fixed minutes on Valkey's clock, so the requests may straddle the end of one: shared, two
// minutes let 120 through at most, where three limits of their own would let 180 in one.
#[tokio::test]
async fn the_passkey_options_count_against_the_limit_of_the_nonce() {
    let identity = Identity::start().await;
    let signed_in = identity.sign_in(EMAIL).await;
    let access_token = text(&signed_in, "accessToken");

    let mut issued = 0;
    let refused = loop {
        let answer = match issued % 3 {
            0 => identity.request_nonce().await,
            1 => identity.post_nothing(SIGN_IN_OPTIONS, None).await,
            _ => {
                identity
                    .post_nothing(REGISTRATION_OPTIONS, Some(access_token))
                    .await
            }
        };
        if answer.status != 200 {
            break answer;
        }
        issued += 1;
        assert!(issued <= 120, "the three routes did not share a limit");
    };

    assert_error(&refused, 429, "RATE_LIMITED");
    assert!(issued >= 60, "refused after {issued}");
    let retry_after: u64 = refused.header("retry-after").unwrap().parse().unwrap();
    assert!((1..=60).contains(&retry_after), "{retry_after}");
    // Each of the three is refused now: a route with a limit of its own, or none, would answer.
    // Within the last second of the minute the window may end between two of them.
    if retry_after >= 2 {
        let nonce = identity.request_nonce().await;
        let sign_in = identity.post_nothing(SIGN_IN_OPTIONS, None).await;
        let registration = identity
            .post_nothing(REGISTRATION_OPTIONS, Some(access_token))
            .await;
        for answer in [&nonce, &sign_in, &registration] {
            assert_error(answer, 429, "RATE_LIMITED");
        }
    }
}

// Identity's offline ports answer as Postgres and Valkey down would (BAR-95 plan R3): the
// ceremonies live in Valkey, and a sign-in's finish draws its refresh token from the secrets
// first. The token's sign-in is the clock's now, so a registration passes its recent sign-in.
#[tokio::test]
async fn while_identity_is_offline_the_passkey_routes_answer_503() {
    const TOKEN: &str = "a token the offline app accepts";
    let user = UserId::generate();
    let now = OffsetDateTime::now_utc();
    let principal = Principal {
        user_id: user,
        session_id: SessionId::parse("0193a5b8-7c2e-7d4f-8a1b-000000000001").unwrap(),
        role: Role::Trader,
        entitlements: Entitlements::lite(),
        expires_at: now + Duration::hours(1),
        signed_in_at: Some(now),
    };
    let dependencies = Dependencies {
        verifier: Arc::new(FixedTokens::new().with(TOKEN, principal)),
        ..Dependencies::offline().unwrap()
    };
    let client = TestClient::new(build_app(dependencies).unwrap().http());
    let credential_id = CredentialId::new(vec![1; 16]).unwrap();
    let registration = RegistrationAnswer {
        credential_id: credential_id.clone(),
        client_data: b"client data".to_vec(),
        attestation_object: b"attestation".to_vec(),
    };
    let sign_in = SignInAnswer {
        credential_id,
        client_data: b"client data".to_vec(),
        authenticator_data: b"authenticator data".to_vec(),
        signature: b"signature".to_vec(),
        user_handle: user,
    };
    let ceremony = "c".repeat(43);
    let send = |path: &str, body: Option<Value>, signed_in: bool| {
        let mut request = TestRequest::new("POST", &format!("/api/v1{path}"));
        if let Some(body) = body {
            request = request.json(&body);
        }
        if signed_in {
            request = request.header("authorization", &format!("Bearer {TOKEN}"));
        }
        client.send(request)
    };

    let registration_options = send(REGISTRATION_OPTIONS, None, true).await;
    let registration = send(
        REGISTRATION,
        Some(registration_body(&ceremony, &registration)),
        true,
    )
    .await;
    let sign_in_options = send(SIGN_IN_OPTIONS, None, false).await;
    let sign_in = send(
        PASSKEY_SIGN_IN,
        Some(sign_in_body(&ceremony, &sign_in)),
        false,
    )
    .await;

    assert_error(&registration_options, 503, "SIGN_IN_UNAVAILABLE");
    assert_error(&registration, 503, "SIGN_IN_UNAVAILABLE");
    assert_error(&sign_in_options, 503, "SIGN_IN_UNAVAILABLE");
    assert_error(&sign_in, 503, "IDENTITY_UNAVAILABLE");
}

// The one test of the binary's own wiring of identity: its keys, its queue of emails and the
// worker that hands them to the mail server (BAR-15 plan, task 22). The queue carries both of
// identity's emails, the code's and a new passkey's (BAR-28 plan S5). The binary migrates
// nothing, so the test migrates its Postgres first.
#[tokio::test]
async fn the_binary_mails_a_code_and_then_the_new_passkey_and_logs_neither() {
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
        .env("API_RETENTION_KEY", &keys.retention_key)
        .env("API_DRAFT_KEY", &keys.draft_key)
        .env("API_SMTP_URL", mailpit.smtp_url())
        .env("API_PASSKEY_RP_ID", RELYING_PARTY)
        .env("API_PASSKEY_ORIGINS", ORIGIN)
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
    let email = email_about(&mailpit, "Tu código para entrar a Barras").await;
    let code = code_in(text(&email, "Text"));
    let verified = post_to(
        public,
        "/api/v1/auth/email/verify",
        &json!({ "email": EMAIL, "code": code }),
    );
    let session = body_of(&verified)["data"].clone();
    let access_token = text(&session, "accessToken");
    let started = post_signed_in_to(public, REGISTRATION_OPTIONS, access_token, None);
    let (ceremony, options) = ceremony_in(&body_of(&started)["data"]);
    let answer = SoftAuthenticator::new(RELYING_PARTY).register(&options, ORIGIN);
    let mut registration = registration_body(&ceremony, &answer);
    registration["deviceName"] = json!("https://barras.example/entrar");
    let registered = post_signed_in_to(public, REGISTRATION, access_token, Some(&registration));
    let told = email_about(&mailpit, "Se agregó una passkey a tu cuenta de Barras").await;
    let output = binary.terminate(PATIENCE);
    let logs = printed(&output.stdout);

    assert!(requested.starts_with("HTTP/1.1 200 "), "{requested}");
    assert_eq!(email["To"][0]["Address"], EMAIL, "{email}");
    assert!(verified.starts_with("HTTP/1.1 200 "), "{verified}");
    assert!(registered.starts_with("HTTP/1.1 200 "), "{registered}");
    assert_eq!(told["To"][0]["Address"], EMAIL, "{told}");
    let said = text(&told, "Text");
    for part in [
        "Se agregó una passkey a tu cuenta de Barras el ",
        ", hora de Colombia. Con ella se puede entrar a tu cuenta.",
        "Si no fuiste tú, entra a Barras, elimina esa passkey y cierra tus otras sesiones.",
    ] {
        assert!(said.contains(part), "{said}");
    }
    assert!(!said.contains("://"), "{said}");
    assert_eq!(output.status.code(), Some(0), "{}", describe(&output));
    assert!(
        !holds_number(logs, &code),
        "the code is in the logs: {logs}"
    );
    assert!(!logs.contains(EMAIL), "the address is in the logs: {logs}");
}

// The binary's own wiring of Apple's and Google's sign-in: its refresher fetches each key set
// once at start, from a source the test writes from the key `TestKeys` signs with, so that no
// committed file can drift from the key (BAR-16 plan, task 7). Until a set has landed, its
// sign-in answers 503 and leaves the nonce live, so the test tries the same one again.
#[tokio::test]
async fn the_binary_fetches_both_key_sets_and_signs_a_token_of_each_provider_in() {
    let postgres = PostgresContainer::start().await;
    migrate(&DatabaseUrl::parse(postgres.url()).unwrap())
        .await
        .unwrap();
    let valkey = ValkeyContainer::start().await;
    let keys = TestKeys::generate();
    let folder = key_sets_recording(&keys.id_token_key());
    let source = RecordedSource::start(folder.path().join("recording.json")).await;
    let binary = with_example_values(BINARY)
        .env("APP_ENV", "staging")
        .env("API_DATABASE_URL", postgres.url())
        .env("API_DATABASE_READ_URL", postgres.url())
        .env("API_VALKEY_URL", valkey.url())
        .env("API_ACCESS_TOKEN_KEYS", &keys.access_token_keys)
        .env("API_HMAC_KEY", &keys.hmac_key)
        .env("API_RETENTION_KEY", &keys.retention_key)
        .env("API_DRAFT_KEY", &keys.draft_key)
        .env(
            "API_SMTP_URL",
            format!("smtp://127.0.0.1:{}", closed_port()),
        )
        .env("API_APPLE_AUDIENCES", APPLE_AUDIENCE)
        .env("API_GOOGLE_AUDIENCES", GOOGLE_AUDIENCE)
        .env("API_APPLE_KEYS_URL", format!("{}/apple", source.url()))
        .env("API_GOOGLE_KEYS_URL", format!("{}/google", source.url()))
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

    let apple = sign_in_once_loaded(public, Provider::Apple, EMAIL, &keys).await;
    let google = sign_in_once_loaded(public, Provider::Google, "ana@gmail.com", &keys).await;
    let output = binary.terminate(PATIENCE);

    assert!(apple.starts_with("HTTP/1.1 200 "), "{apple}");
    assert!(google.starts_with("HTTP/1.1 200 "), "{google}");
    assert_eq!(body_of(&apple)["data"]["user"]["email"], EMAIL);
    assert_eq!(output.status.code(), Some(0), "{}", describe(&output));
    // Dropped here, the source fails the test unless each set was fetched exactly once.
    drop(source);
}

/// A folder in the test target's temporary folder that holds a recording of Apple's and
/// Google's key sets, each at a path of its own and each holding `key` alone.
fn key_sets_recording(key: &PublishedKey) -> SeedFolder {
    let set = json!({
        "keys": [{
            "kty": key.kty,
            "kid": key.kid,
            "alg": key.alg,
            "use": key.usage,
            "n": key.n,
            "e": key.e,
        }]
    });
    let exchange = |path: &str| {
        json!({
            "request": { "method": "GET", "path": path },
            "response": {
                "status": 200,
                "headers": { "content-type": "application/json" },
                "body": "keys.json",
            },
        })
    };
    let recording = json!({
        "origin": "Written by e2e_identity from the published key of TestKeys, not captured.",
        "exchanges": [exchange("/apple"), exchange("/google")],
    });
    SeedFolder::new(env!("CARGO_TARGET_TMPDIR"), "e2e-identity-key-sets")
        .with("recording.json", recording.to_string())
        .with("keys.json", set.to_string())
}

/// Asks the binary at `addr` for a nonce, then signs in with a token of `provider` for `email`
/// that carries its digest, again while the provider's key set has not landed: the whole answer
/// of the first try that is not 503 `SIGN_IN_UNAVAILABLE`. The tries are a second apart, so that
/// within the deadline they stay under the limit of 60 a minute that nonces and sign-ins share.
async fn sign_in_once_loaded(
    addr: SocketAddr,
    provider: Provider,
    email: &str,
    keys: &TestKeys,
) -> String {
    let issued = post_to(addr, "/api/v1/auth/nonce", &json!({}));
    assert!(issued.starts_with("HTTP/1.1 200 "), "{issued}");
    let nonce = text(&body_of(&issued)["data"], "nonce").to_owned();
    let claims = claims(provider, email, &nonce, keys, OffsetDateTime::now_utc());
    let body = json!({
        "idToken": keys.sign_id_token(&claims),
        "nonce": nonce,
        "consentVersion": DRAFT_1,
    });
    let path = format!("/api/v1{}", route(provider));
    let deadline = Instant::now() + PATIENCE;
    loop {
        let answer = post_to(addr, &path, &body);
        let unloaded = answer.starts_with("HTTP/1.1 503 ")
            && body_of(&answer)["error"]["code"] == "SIGN_IN_UNAVAILABLE";
        if !unloaded {
            return answer;
        }
        assert!(Instant::now() < deadline, "the key set never landed");
        tokio::time::sleep(Wait::from_secs(1)).await;
    }
}

/// The JSON body of an answer `post_to` read.
fn body_of(answer: &str) -> Value {
    let (_, body) = answer.split_once("\r\n\r\n").unwrap();
    serde_json::from_str(body).unwrap_or_else(|_| panic!("no JSON body in {answer}"))
}

/// `POST path` with `body` to the binary at `addr`, on a connection of its own: the whole answer,
/// head and body, as the binary wrote it.
fn post_to(addr: SocketAddr, path: &str, body: &Value) -> String {
    let head = "content-type: application/json\r\n";
    post_with(addr, path, head, &body.to_string())
}

/// The same as the user of `access_token`, at a route under `/api/v1`, with `body` or without one.
fn post_signed_in_to(
    addr: SocketAddr,
    route: &str,
    access_token: &str,
    body: Option<&Value>,
) -> String {
    let path = format!("/api/v1{route}");
    let bearer = format!("authorization: Bearer {access_token}\r\n");
    match body {
        Some(body) => {
            let head = format!("{bearer}content-type: application/json\r\n");
            post_with(addr, &path, &head, &body.to_string())
        }
        None => post_with(addr, &path, &bearer, ""),
    }
}

/// `POST path` with the header lines of `head`, each with its line break, and `body`.
fn post_with(addr: SocketAddr, path: &str, head: &str, body: &str) -> String {
    let mut stream = TcpStream::connect(addr).unwrap();
    stream.set_read_timeout(Some(PATIENCE)).unwrap();
    write!(
        stream,
        "POST {path} HTTP/1.1\r\nhost: {addr}\r\n{head}\
         content-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    answer
}

/// The email of `subject` in Mailpit, read whole, once it has arrived: the worker sends it after
/// the request has its answer.
async fn email_about(mailpit: &MailpitContainer, subject: &str) -> Value {
    let api: SocketAddr = mailpit
        .api_url()
        .trim_start_matches("http://")
        .parse()
        .unwrap();
    let deadline = Instant::now() + PATIENCE;
    loop {
        let list = fetch(api, "/api/v1/messages").await.json();
        let held = list["messages"].as_array().into_iter().flatten();
        if let Some(email) = held.into_iter().find(|email| email["Subject"] == subject) {
            let id = text(email, "ID");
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
