//! The routes of capital of `barras-api` (BAR-23 plan, task 7; BAR-24 plan, task 7), in-process
//! through `TestClient`, on the app `build_app` wires, with identity's and capital's ports wired
//! as the binary wires them: each test with a Postgres and a Valkey container of its own, every
//! migration applied, and keys of its own. A person signs up with a code sent to their email, which the test reads from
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

/// The most active investments a person holds (BAR-22 spec §3.7).
const INVESTMENT_LIMIT: usize = 50;

/// The app with identity and capital on containers of the test's own.
struct App {
    client: TestClient,
    mailer: Arc<FakeMailer>,
    /// The time of the app's clock, which stands still.
    now: OffsetDateTime,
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
        let now = OffsetDateTime::now_utc();
        let clock = Arc::new(FixedClock::new(now));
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
            now,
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

    /// The data of the 201 that `body`, sent to `path`, is answered.
    async fn post(&self, token: &str, path: &str, body: Value) -> Value {
        let response = self.send("POST", path, token, Some(body)).await;
        assert_eq!(response.status, 201, "{}", response.json());
        response.json()["data"].take()
    }

    /// The data of the 200 that a read of `path` is answered.
    async fn get(&self, token: &str, path: &str) -> Value {
        let response = self.send("GET", path, token, None).await;
        assert_eq!(response.status, 200, "{}", response.json());
        response.json()["data"].take()
    }

    /// Creates the account `body` describes: its id.
    async fn created(&self, token: &str, body: Value) -> String {
        id_of(&self.post(token, "/accounts", body).await)
    }

    /// The person's accounts, as the list answers them.
    async fn accounts(&self, token: &str) -> Value {
        self.get(token, "/accounts").await["accounts"].take()
    }

    /// Opens the investment `body` describes: its id.
    async fn opened(&self, token: &str, body: Value) -> String {
        id_of(&self.post(token, "/investments", body).await)
    }

    /// The person's investments, as the list answers them.
    async fn investments(&self, token: &str) -> Value {
        self.get(token, "/investments").await["investments"].take()
    }

    /// Records the movement `body` describes: the movement and its investment, as answered.
    async fn recorded(&self, token: &str, investment: &str, body: Value) -> (Value, Value) {
        let path = format!("/investments/{investment}/movements");
        let mut data = self.post(token, &path, body).await;
        (data["movement"].take(), data["investment"].take())
    }
}

fn id_of(data: &Value) -> String {
    data["id"].as_str().unwrap().to_owned()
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

fn bitcoin() -> Value {
    json!({ "name": "Bitcoin", "class": "crypto", "institution": "binance", "currency": "USD" })
}

fn fund() -> Value {
    json!({ "name": "Fondo", "class": "bank", "institution": "nu", "currency": "COP" })
}

/// An update every investment accepts.
fn renamed() -> Value {
    json!({ "name": "Cripto", "institution": "buda" })
}

/// A trade of a date gone by, `kind` either `buy` or `sell`.
fn trade(kind: &str, quantity: &str, unit_price: &str) -> Value {
    json!({
        "kind": kind,
        "occurredAt": "2026-03-01T09:30:00-05:00",
        "quantity": quantity,
        "unitPrice": unit_price
    })
}

fn deposit(occurred_at: &str) -> Value {
    json!({ "kind": "deposit", "occurredAt": occurred_at, "amount": "10" })
}

/// `at`, in UTC, in RFC 3339 with `digits` digits of the second, the rest cut.
fn rfc_3339(at: OffsetDateTime, digits: usize) -> String {
    let fraction = format!("{:09}", at.nanosecond());
    format!(
        "{}T{:02}:{:02}:{:02}.{}Z",
        at.date(),
        at.hour(),
        at.minute(),
        at.second(),
        &fraction[..digits]
    )
}

/// One request the routes take to each that names an investment.
fn requests_to(investment: &str, movement: &str) -> [(&'static str, String, Option<Value>); 5] {
    let path = format!("/investments/{investment}");
    [
        ("PUT", path.clone(), Some(renamed())),
        ("POST", format!("{path}/archive"), None),
        ("GET", format!("{path}/movements"), None),
        (
            "POST",
            format!("{path}/movements"),
            Some(trade("buy", "1", "1")),
        ),
        ("DELETE", format!("{path}/movements/{movement}"), None),
    ]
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

// The card's flow (BAR-24 plan, task 7): a person opens an investment, records what they buy and
// sell, deletes a movement, and archives it once it holds nothing.
#[tokio::test]
async fn a_person_opens_an_investment_moves_it_changes_it_and_archives_it() {
    let app = App::start().await;
    let token = app.sign_in(ANA).await;

    let id = app.opened(&token, bitcoin()).await;
    let mut investment = json!({
        "id": id,
        "name": "Bitcoin",
        "class": "crypto",
        "institution": "binance",
        "currency": "USD",
        "quantity": "0",
        "lastPrice": null,
        "value": "0.00"
    });
    assert_eq!(app.investments(&token).await, json!([investment]));

    let (_, bought) = app
        .recorded(&token, &id, trade("buy", "0.50", "60000.10"))
        .await;
    investment["quantity"] = json!("0.5");
    investment["lastPrice"] = json!("60000.1");
    investment["value"] = json!("30000.05");
    assert_eq!(bought, investment);
    assert_eq!(app.investments(&token).await, json!([investment]));

    let archive = format!("/investments/{id}/archive");
    let full = app.send("POST", &archive, &token, None).await;
    assert_error(&full, 409, "INVESTMENT_NOT_EMPTY");

    let update = app
        .send(
            "PUT",
            &format!("/investments/{id}"),
            &token,
            Some(renamed()),
        )
        .await;
    investment["name"] = json!("Cripto");
    investment["institution"] = json!("buda");
    assert_eq!(update.status, 200, "{}", update.json());
    assert_eq!(update.json()["data"], investment);

    let (more, _) = app.recorded(&token, &id, trade("buy", "1", "2")).await;
    let deleted = app
        .send(
            "DELETE",
            &format!("/investments/{id}/movements/{}", id_of(&more)),
            &token,
            None,
        )
        .await;
    assert_eq!(deleted.status, 200, "{}", deleted.json());
    assert_eq!(deleted.json()["data"], investment);

    app.recorded(&token, &id, trade("sell", "0.5", "1")).await;
    let archived = app.send("POST", &archive, &token, None).await;
    assert_eq!(archived.status, 200, "{}", archived.json());
    assert_eq!(archived.json()["data"], Value::Null);
    assert_eq!(app.investments(&token).await, json!([]));
}

// The database keeps the microsecond and the answers the millisecond, so a record answered before
// its instant and its figures take the shape they are kept in would differ from the list.
#[tokio::test]
async fn a_recorded_movement_is_the_item_the_list_then_gives() {
    let app = App::start().await;
    let token = app.sign_in(ANA).await;
    let id = app.opened(&token, bitcoin()).await;
    let mut smallest = trade("buy", "0.000000000000000001", "0");
    smallest["occurredAt"] = json!("2026-03-01T09:30:00.123987654-05:00");
    let a_minute_ahead = json!({
        "kind": "price_update",
        "occurredAt": rfc_3339(app.now + Duration::MINUTE, 9),
        "unitPrice": "123456789012345678.1234567891"
    });

    let (first, _) = app.recorded(&token, &id, smallest).await;
    let (second, investment) = app.recorded(&token, &id, a_minute_ahead).await;

    assert_eq!(first["occurredAt"], "2026-03-01T14:30:00.123Z");
    assert_eq!(first["quantity"], "0.000000000000000001");
    assert_eq!(first["unitPrice"], "0");
    assert_eq!(second["occurredAt"], json!(rfc_3339(app.now, 3)));
    assert_eq!(second["unitPrice"], "123456789012345678.1234567891");
    assert_eq!(
        app.get(&token, &format!("/investments/{id}/movements"))
            .await,
        json!({ "items": [second, first], "next": null })
    );
    assert_eq!(app.investments(&token).await, json!([investment]));
}

// Four movements share an instant, so the pages end inside it: the id in `next` is what keeps one
// from being given twice or skipped (BAR-24 plan S8). They are dated before 1970, where the
// microseconds of a cursor are negative.
#[tokio::test]
async fn the_pages_of_movements_followed_to_the_last_give_each_once() {
    let app = App::start().await;
    let token = app.sign_in(ANA).await;
    let id = app.opened(&token, fund()).await;
    let mut newest_first = Vec::new();
    for occurred_at in [
        "1950-03-01T12:00:00Z",
        "1950-03-02T12:00:00.000001Z",
        "1950-03-02T12:00:00.000001Z",
        "1950-03-02T12:00:00.000001Z",
        "1950-03-02T12:00:00.000001Z",
        "1950-03-02T12:00:00.000002Z",
    ] {
        let (movement, _) = app.recorded(&token, &id, deposit(occurred_at)).await;
        newest_first.insert(0, movement);
    }

    for (limit, pages) in [(2, 3), (4, 2)] {
        let mut given = Vec::new();
        let mut query = format!("limit={limit}");
        for page in 1..=pages {
            let path = format!("/investments/{id}/movements?{query}");
            let data = app.get(&token, &path).await;
            given.extend_from_slice(data["items"].as_array().unwrap());
            assert_eq!(data["next"].is_null(), page == pages, "{limit}, {page}");
            if let Some(next) = data["next"].as_str() {
                query = format!("limit={limit}&after={next}");
            }
        }
        assert_eq!(given, newest_first, "{limit}");
    }
}

#[tokio::test]
async fn an_investment_of_another_person_or_archived_answers_investment_not_found() {
    let app = App::start().await;
    let ana = app.sign_in(ANA).await;
    let bea = app.sign_in(BEA).await;
    let id = app.opened(&ana, bitcoin()).await;
    let (movement, _) = app.recorded(&ana, &id, trade("buy", "1", "2")).await;
    let before = app.investments(&ana).await;

    for (method, path, body) in requests_to(&id, &id_of(&movement)) {
        let response = app.send(method, &path, &bea, body).await;
        assert_error(&response, 404, "INVESTMENT_NOT_FOUND");
    }
    assert_eq!(app.investments(&ana).await, before);
    assert_eq!(app.investments(&bea).await, json!([]));

    app.recorded(&ana, &id, trade("sell", "1", "2")).await;
    let archived = app
        .send("POST", &format!("/investments/{id}/archive"), &ana, None)
        .await;
    assert_eq!(archived.status, 200, "{}", archived.json());
    for (method, path, body) in requests_to(&id, &id_of(&movement)) {
        let response = app.send(method, &path, &ana, body).await;
        assert_error(&response, 404, "INVESTMENT_NOT_FOUND");
    }
}

#[tokio::test]
async fn a_segment_that_is_no_uuid_answers_route_not_found() {
    let app = App::start().await;
    let token = app.sign_in(ANA).await;
    let id = app.opened(&token, bitcoin()).await;
    let (movement, _) = app.recorded(&token, &id, trade("buy", "1", "2")).await;

    let [.., no_movement] = requests_to(&id, "1");
    for (method, path, body) in requests_to("1", &id_of(&movement))
        .into_iter()
        .chain([no_movement])
    {
        let response = app.send(method, &path, &token, body).await;
        assert_error(&response, 404, "ROUTE_NOT_FOUND");
    }
}

#[tokio::test]
async fn a_movement_refused_answers_its_code_and_changes_nothing() {
    let app = App::start().await;
    let token = app.sign_in(ANA).await;
    let other = app.opened(&token, bitcoin()).await;
    let (elsewhere, _) = app.recorded(&token, &other, trade("buy", "1", "2")).await;
    let id = app.opened(&token, bitcoin()).await;
    let (bought, _) = app.recorded(&token, &id, trade("buy", "2", "3")).await;
    app.recorded(&token, &id, trade("sell", "2", "3")).await;
    let investments = app.investments(&token).await;
    let path = format!("/investments/{id}/movements");
    let movements = app.get(&token, &path).await;
    let mut tomorrow = trade("buy", "1", "2");
    tomorrow["occurredAt"] = json!(rfc_3339(app.now + Duration::DAY, 3));

    for (body, status, code) in [
        (json!({}), 422, "VALIDATION_FAILED"),
        (
            deposit("2026-03-01T12:00:00Z"),
            422,
            "MOVEMENT_KIND_NOT_ALLOWED",
        ),
        (tomorrow, 422, "MOVEMENT_DATE_NOT_VALID"),
        (trade("sell", "1", "3"), 409, "HOLDING_WOULD_BE_NEGATIVE"),
        (
            trade("buy", "999999999999999999", "9"),
            409,
            "HOLDING_OUT_OF_RANGE",
        ),
    ] {
        let response = app.send("POST", &path, &token, Some(body)).await;
        assert_error(&response, status, code);
    }
    for (movement, status, code) in [
        (&elsewhere, 404, "MOVEMENT_NOT_FOUND"),
        (&bought, 409, "HOLDING_WOULD_BE_NEGATIVE"),
    ] {
        let path = format!("{path}/{}", id_of(movement));
        let response = app.send("DELETE", &path, &token, None).await;
        assert_error(&response, status, code);
    }

    assert_eq!(app.investments(&token).await, investments);
    assert_eq!(app.get(&token, &path).await, movements);
}

// The store counts the person's active investments in the same step as the create, as it does
// their accounts (BAR-22 spec §3.7).
#[tokio::test]
async fn the_51st_investment_answers_investment_limit_reached() {
    let app = App::start().await;
    let token = app.sign_in(ANA).await;
    for _ in 0..INVESTMENT_LIMIT {
        app.opened(&token, fund()).await;
    }

    let refused = app.send("POST", "/investments", &token, Some(fund())).await;

    assert_error(&refused, 409, "INVESTMENT_LIMIT_REACHED");
    assert_eq!(
        app.investments(&token).await.as_array().map(Vec::len),
        Some(INVESTMENT_LIMIT)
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
// unavailable, as Postgres down would (BAR-23 plan S9, BAR-24 plan S11).
#[tokio::test]
async fn every_route_answers_capital_unavailable_on_the_offline_app() {
    let client = offline_app();
    let id = UserId::generate().to_string();

    for (method, path, body) in [
        ("GET", "/accounts".to_owned(), None),
        ("POST", "/accounts".to_owned(), Some(savings())),
        ("PUT", format!("/accounts/{id}"), Some(emptied())),
        ("POST", format!("/accounts/{id}/archive"), None),
        ("GET", "/investments".to_owned(), None),
        ("POST", "/investments".to_owned(), Some(bitcoin())),
    ]
    .into_iter()
    .chain(requests_to(&id, &id))
    {
        let response = signed_in(&client, method, &path, TOKEN, body).await;
        assert_error(&response, 503, "CAPITAL_UNAVAILABLE");
    }
}
