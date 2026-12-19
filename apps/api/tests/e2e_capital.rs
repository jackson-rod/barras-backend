//! The routes of accounts of `barras-api` (BAR-23 plan, task 7), in-process through `TestClient`,
//! on the app `build_app` wires, with identity's and capital's ports wired as the binary wires
//! them: each test with a Postgres and a Valkey container of its own, every migration applied, and
//! keys of its own. A person signs up with a code sent to their email, which the test reads from
//! identity's fake queue of emails, as in `e2e_settings`. The test on the offline app needs no
//! container.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration test crate: every item is test code

use std::num::NonZeroU32;
use std::sync::Arc;

use barras_adapter_crypto::testing::TestKeys;
use barras_adapter_crypto::{
    AccessTokenKeys, AccessTokens, HmacKey, IdTokens, KeyMissing, RelyingParty,
};
use barras_adapter_http::testing::{TestClient, TestRequest, TestResponse};
use barras_adapter_postgres::{DatabaseUrl, Pools, migrate};
use barras_adapter_redis::{Valkey, ValkeyUrl};
use barras_api::{CapitalPorts, Dependencies, IdentityCrypto, IdentityPorts, build_app};
use barras_identity::domain::email_address::EmailAddress;
use barras_identity::domain::provider::Provider;
use barras_identity::testing::FakeMailer;
use barras_kernel::{Entitlements, FixedClock, FixedTokens, Principal, Role, UserId};
use barras_testkit::{PostgresContainer, ValkeyContainer};
use serde_json::{Value, json};
use time::{Duration, OffsetDateTime};

const ANA: &str = "ana@barras.test";
const BEA: &str = "bea@barras.test";

/// The version of the consent that every migration publishes.
const DRAFT_1: &str = "draft-1";

/// The most active accounts a person holds (BAR-22 spec §3.4).
const ACCOUNT_LIMIT: usize = 50;

/// The app with identity and capital on containers of the test's own.
struct App {
    client: TestClient,
    mailer: Arc<FakeMailer>,
    _postgres: PostgresContainer,
    _valkey: ValkeyContainer,
}

/// A refresher that is never there: no test signs in with Apple or Google.
struct NoRefresher;

impl KeyMissing for NoRefresher {
    fn key_missing(&self, _provider: Provider) {}
}

impl App {
    async fn start() -> Self {
        let postgres = PostgresContainer::start().await;
        let valkey = ValkeyContainer::start().await;
        let url = DatabaseUrl::parse(postgres.url()).unwrap();
        migrate(&url).await.unwrap();
        let pools = Pools::new("barras-api", &url, &url, NonZeroU32::new(4).unwrap());
        let valkey_client = Valkey::new(&ValkeyUrl::parse(valkey.url()).unwrap()).unwrap();
        let keys = TestKeys::generate();
        let tokens = Arc::new(AccessTokens::new(
            AccessTokenKeys::parse(&keys.access_token_keys).unwrap(),
        ));
        let crypto = IdentityCrypto {
            tokens: Arc::clone(&tokens),
            id_tokens: Arc::new(IdTokens::new(
                &["co.barras.app".to_owned()],
                &["123-ios.apps.googleusercontent.com".to_owned()],
                Arc::new(NoRefresher),
            )),
            hmac_key: HmacKey::parse(&keys.hmac_key).unwrap(),
            relying_party: RelyingParty::new("localhost", &["https://localhost".to_owned()], &[])
                .unwrap(),
        };
        let mailer = Arc::new(FakeMailer::default());
        let clock = Arc::new(FixedClock::new(OffsetDateTime::now_utc()));
        let identity = IdentityPorts::wire(
            &pools,
            &valkey_client,
            crypto,
            Arc::clone(&mailer) as _,
            Arc::clone(&clock) as _,
        )
        .unwrap();
        // On identity's clock, as the binary wires it.
        let capital = CapitalPorts::wire(&pools, clock);
        let dependencies = Dependencies {
            verifier: tokens,
            identity,
            capital,
            valkey: Some(valkey_client),
            ..Dependencies::offline().unwrap()
        };
        Self {
            client: TestClient::new(build_app(dependencies).unwrap().http()),
            mailer,
            _postgres: postgres,
            _valkey: valkey,
        }
    }

    /// Signs `email` up with a code sent to it: the access token it answers.
    async fn sign_in(&self, email: &str) -> String {
        let body = json!({ "email": email, "consentVersion": DRAFT_1 });
        let requested = self
            .client
            .send(TestRequest::new("POST", "/api/v1/auth/email/code").json(&body))
            .await;
        assert_eq!(requested.status, 200, "{}", requested.json());
        let address = EmailAddress::parse(email).unwrap();
        let code = self.mailer.code_sent_to(&address).expect("a code was sent");
        let body = json!({ "email": email, "code": code.as_str() });
        let signed_in = self
            .client
            .send(TestRequest::new("POST", "/api/v1/auth/email/verify").json(&body))
            .await;
        assert_eq!(signed_in.status, 200, "{}", signed_in.json());
        signed_in.json()["data"]["accessToken"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    async fn send(
        &self,
        method: &str,
        path: &str,
        token: &str,
        body: Option<Value>,
    ) -> TestResponse {
        signed_in(&self.client, method, path, token, body).await
    }

    /// Creates the account `body` describes: its id.
    async fn created(&self, token: &str, body: Value) -> String {
        let response = self.send("POST", "/accounts", token, Some(body)).await;
        assert_eq!(response.status, 201, "{}", response.json());
        response.json()["data"]["id"].as_str().unwrap().to_owned()
    }

    /// The person's accounts, as the list answers them.
    async fn accounts(&self, token: &str) -> Value {
        let response = self.send("GET", "/accounts", token, None).await;
        assert_eq!(response.status, 200, "{}", response.json());
        response.json()["data"]["accounts"].clone()
    }
}

async fn signed_in(
    client: &TestClient,
    method: &str,
    path: &str,
    token: &str,
    body: Option<Value>,
) -> TestResponse {
    let mut request = TestRequest::new(method, &format!("/api/v1{path}"))
        .header("authorization", &format!("Bearer {token}"));
    if let Some(body) = body {
        request = request.json(&body);
    }
    client.send(request).await
}

#[track_caller]
fn assert_error(response: &TestResponse, status: u16, code: &str) {
    assert_eq!(
        (response.status, response.error_code().as_deref()),
        (status, Some(code)),
        "{}",
        response.json()
    );
}

fn savings() -> Value {
    json!({
        "name": "Ahorros",
        "kind": "bank",
        "institution": "bancolombia",
        "currency": "COP",
        "balance": "1500000"
    })
}

fn wallet() -> Value {
    json!({ "name": "Billetera", "kind": "cash", "currency": "USD", "balance": "0" })
}

/// An update every account of a bank accepts, which empties it.
fn emptied() -> Value {
    json!({ "name": "Nómina", "institution": "davivienda", "balance": "0" })
}

// The card's flow (BAR-23 plan, task 7): a person opens an account, finds it in the list, changes
// it, and archives it once it holds nothing, after which the list no longer holds it.
#[tokio::test]
async fn a_person_creates_lists_updates_and_archives_an_account() {
    let app = App::start().await;
    let token = app.sign_in(ANA).await;

    let id = app.created(&token, savings()).await;
    let opened = json!({
        "id": id,
        "name": "Ahorros",
        "kind": "bank",
        "institution": "bancolombia",
        "currency": "COP",
        "balance": "1500000.00"
    });
    assert_eq!(app.accounts(&token).await, json!([opened]));

    let full = app
        .send("POST", &format!("/accounts/{id}/archive"), &token, None)
        .await;
    assert_error(&full, 409, "ACCOUNT_NOT_EMPTY");

    let updated = app
        .send("PUT", &format!("/accounts/{id}"), &token, Some(emptied()))
        .await;
    assert_eq!(updated.status, 200, "{}", updated.json());
    let changed = json!({
        "id": id,
        "name": "Nómina",
        "kind": "bank",
        "institution": "davivienda",
        "currency": "COP",
        "balance": "0.00"
    });
    assert_eq!(updated.json()["data"], changed);
    assert_eq!(app.accounts(&token).await, json!([changed]));

    let archived = app
        .send("POST", &format!("/accounts/{id}/archive"), &token, None)
        .await;
    assert_eq!(archived.status, 200, "{}", archived.json());
    assert_eq!(archived.json()["data"], Value::Null);
    assert_eq!(app.accounts(&token).await, json!([]));
}

// An account of another person is as missing as one that does not exist: neither its change nor
// its archive reaches it, and it stays as it was.
#[tokio::test]
async fn another_person_s_account_answers_account_not_found() {
    let app = App::start().await;
    let ana = app.sign_in(ANA).await;
    let bea = app.sign_in(BEA).await;
    let id = app.created(&ana, wallet()).await;
    let before = app.accounts(&ana).await;

    let updated = app
        .send(
            "PUT",
            &format!("/accounts/{id}"),
            &bea,
            Some(json!({ "name": "Mía", "balance": "10" })),
        )
        .await;
    let archived = app
        .send("POST", &format!("/accounts/{id}/archive"), &bea, None)
        .await;

    assert_error(&updated, 404, "ACCOUNT_NOT_FOUND");
    assert_error(&archived, 404, "ACCOUNT_NOT_FOUND");
    assert_eq!(app.accounts(&ana).await, before);
    assert_eq!(app.accounts(&bea).await, json!([]));
}

// The store counts the person's active accounts in the same step as the create, so the 51st is
// refused and nothing is created (BAR-22 spec §3.4).
#[tokio::test]
async fn the_51st_account_answers_account_limit_reached() {
    let app = App::start().await;
    let token = app.sign_in(ANA).await;
    for _ in 0..ACCOUNT_LIMIT {
        app.created(&token, wallet()).await;
    }

    let refused = app.send("POST", "/accounts", &token, Some(wallet())).await;

    assert_error(&refused, 409, "ACCOUNT_LIMIT_REACHED");
    assert_eq!(
        app.accounts(&token).await.as_array().map(Vec::len),
        Some(ACCOUNT_LIMIT)
    );
}

const TOKEN: &str = "a token the offline app accepts";

/// The offline app, which accepts `TOKEN` for a person signed in now.
fn offline_app() -> TestClient {
    let now = OffsetDateTime::now_utc();
    let principal = Principal {
        user_id: UserId::generate(),
        role: Role::Trader,
        entitlements: Entitlements::lite(),
        expires_at: now + Duration::minutes(15),
        signed_in_at: Some(now),
    };
    let dependencies = Dependencies {
        verifier: Arc::new(FixedTokens::new().with(TOKEN, principal)),
        ..Dependencies::offline().unwrap()
    };
    TestClient::new(build_app(dependencies).unwrap().http())
}

// Every request is one the store would take, so each reaches the offline store, which answers
// unavailable, as Postgres down would (BAR-23 plan S9).
#[tokio::test]
async fn every_route_answers_capital_unavailable_on_the_offline_app() {
    let client = offline_app();
    let id = UserId::generate();

    for (method, path, body) in [
        ("GET", "/accounts".to_owned(), None),
        ("POST", "/accounts".to_owned(), Some(savings())),
        ("PUT", format!("/accounts/{id}"), Some(emptied())),
        ("POST", format!("/accounts/{id}/archive"), None),
    ] {
        let response = signed_in(&client, method, &path, TOKEN, body).await;
        assert_error(&response, 503, "CAPITAL_UNAVAILABLE");
    }
}
