//! The onboarding and settings routes of `barras-api` (BAR-19 plan, task 8), in-process through
//! `TestClient`, on the app `build_app` wires, with identity's and settings' ports wired as the
//! binary wires them: each test with a Postgres and a Valkey container of its own, every migration
//! applied, and keys of its own. A person signs up with a code sent to their email, which the test
//! reads from identity's fake queue of emails, as in `e2e_identity`. The tests on the offline app
//! need no container.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // integration test crate: every item is test code

use std::num::NonZeroU32;
use std::sync::Arc;

use barras_adapter_crypto::testing::TestKeys;
use barras_adapter_crypto::{
    AccessTokenKeys, AccessTokens, HmacKey, IdTokens, KeyMissing, RelyingParty,
};
use barras_adapter_http::testing::{TestClient, TestRequest, TestResponse};
use barras_adapter_postgres::{DatabaseUrl, Pools, migrate};
use barras_adapter_redis::{Valkey, ValkeyUrl};
use barras_api::{
    BillingPorts, Dependencies, IdentityCrypto, IdentityPorts, SettingsPorts, build_app,
};
use barras_identity::domain::email_address::EmailAddress;
use barras_identity::domain::provider::Provider;
use barras_identity::testing::{FakeMailer, FakeSecurityEvents};
use barras_kernel::{Entitlements, FixedClock, FixedTokens, Principal, Role, SessionId, UserId};
use barras_testkit::{PostgresContainer, ValkeyContainer};
use serde_json::{Value, json};
use time::{Duration, OffsetDateTime};

const EMAIL: &str = "ana@barras.test";

/// The version of the consent that every migration publishes.
const DRAFT_1: &str = "draft-1";

const IS_REQUIRED: &str = "is required";
const IS_NOT_ACCEPTED: &str = "is not one of the accepted values";
const IS_NOT_VALID: &str = "is not valid";

/// The four switches of the notifications in their order, each at its default: on, but for news
/// (BAR-97 spec §3.14).
fn default_notifications() -> Value {
    json!([
        { "kind": "price_alerts", "enabled": true },
        { "kind": "trends", "enabled": true },
        { "kind": "news", "enabled": false },
        { "kind": "goals", "enabled": true }
    ])
}

/// The six steps after the name, each with an answer the app accepts, in the onboarding's order.
fn steps() -> [(&'static str, Value); 6] {
    [
        (
            "/onboarding/preferences",
            json!({ "displayCurrency": "COP", "cryptos": ["btc", "sol"], "stockInterest": "interested" }),
        ),
        (
            "/onboarding/institutions",
            json!({ "institutions": ["nu", "bancolombia"] }),
        ),
        (
            "/onboarding/income",
            json!({ "currency": "COP", "net": "4500000.00", "gross": "5200000.50" }),
        ),
        (
            "/onboarding/fixed-expenses",
            json!({ "kinds": ["housing", "debt"], "currency": "COP", "monthlyTotal": "1800000.00" }),
        ),
        (
            "/onboarding/budget-plan",
            json!({ "plan": "custom", "spending": 50, "saving": 30, "investing": 20 }),
        ),
        (
            "/onboarding/goals",
            json!({ "goals": ["grow_money", "control_spending"] }),
        ),
    ]
}

/// The app with identity and settings on containers of the test's own. Postgres can be stopped
/// mid-test, by dropping its container.
struct App {
    client: TestClient,
    mailer: Arc<FakeMailer>,
    postgres: Option<PostgresContainer>,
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
            retention_key: HmacKey::parse(&keys.retention_key).unwrap(),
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
            Arc::new(FakeSecurityEvents::default()),
            &BillingPorts::wire(&pools, Arc::clone(&clock) as _),
            Arc::clone(&clock) as _,
        )
        .unwrap();
        let settings = SettingsPorts::wire(&pools, identity.set_account_details(), clock);
        let dependencies = Dependencies {
            verifier: tokens,
            identity,
            settings,
            valkey: Some(valkey_client),
            ..Dependencies::offline().unwrap()
        };
        Self {
            client: TestClient::new(build_app(dependencies).unwrap().http()),
            mailer,
            postgres: Some(postgres),
            _valkey: valkey,
        }
    }

    /// Signs `email` up, or in again, with a code sent to it: the access token it answers.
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

    /// Signs Ana up and saves her name, so that every step is open to her.
    async fn named(&self) -> String {
        let token = self.sign_in(EMAIL).await;
        let named = self
            .send(
                "PUT",
                "/onboarding/name",
                &token,
                Some(json!({ "name": "Ana" })),
            )
            .await;
        assert_eq!(named.status, 200, "{}", named.json());
        token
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

    async fn get(&self, path: &str, token: &str) -> Value {
        let response = self.send("GET", path, token, None).await;
        assert_eq!(response.status, 200, "{path}: {}", response.json());
        response.json()["data"].clone()
    }

    /// The id of the session that `token` signs in.
    async fn session_of(&self, token: &str) -> String {
        let sessions = self.get("/me/sessions", token).await;
        let current = sessions["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|session| session["current"] == true)
            .unwrap();
        current["id"].as_str().unwrap().to_owned()
    }

    /// Every push token kept, as `<session id>|<token>`, by session.
    fn push_tokens(&self) -> Vec<String> {
        let rows = self
            .postgres
            .as_ref()
            .unwrap()
            .psql("SELECT session_id, token FROM barras.device_tokens ORDER BY session_id");
        rows.lines().map(ToOwned::to_owned).collect()
    }

    /// Keeps `push_token` for the session of `token`; the answer holds nothing, the token least of
    /// all.
    async fn keep_push_token(&self, token: &str, push_token: &str) {
        let body = json!({ "token": push_token });
        let kept = self
            .send("PUT", "/settings/push-token", token, Some(body))
            .await;
        assert_eq!(kept.status, 200, "{}", kept.json());
        assert_eq!(kept.json()["data"], Value::Null);
        assert!(!quotes(&kept, push_token));
    }

    /// Forgets the push token of the session of `token`.
    async fn forget_push_token(&self, token: &str) {
        let forgotten = self
            .send("DELETE", "/settings/push-token", token, None)
            .await;
        assert_eq!(forgotten.status, 200, "{}", forgotten.json());
        assert_eq!(forgotten.json()["data"], Value::Null);
    }

    /// Stops Postgres, with every connection to it.
    fn stop_postgres(&mut self) {
        drop(self.postgres.take());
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

/// Whether the answer's body holds `text` anywhere.
fn quotes(response: &TestResponse, text: &str) -> bool {
    String::from_utf8_lossy(response.bytes()).contains(text)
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

#[track_caller]
fn assert_fields(response: &TestResponse, fields: &Value) {
    assert_error(response, 422, "VALIDATION_FAILED");
    assert_eq!(&response.json()["error"]["fields"], fields);
}

// The card's flow (BAR-19 plan, task 8): a person signs up, saves the name and the first steps,
// signs in again and resumes where they stood, saves the rest and completes. Then every read
// answers what was sent: the onboarding, the settings, which take the display currency of the
// preferences, and the account, which takes the name and the phone number.
#[tokio::test]
async fn a_person_saves_each_step_resumes_and_completes_the_onboarding() {
    let app = App::start().await;
    let first = app.sign_in(EMAIL).await;
    let fresh = app.get("/onboarding", &first).await;
    assert_eq!(
        fresh["progress"],
        json!({ "lastStep": 0, "completedAt": null })
    );
    assert_eq!(fresh["preferences"]["displayCurrency"], Value::Null);

    let named = app
        .send(
            "PUT",
            "/onboarding/name",
            &first,
            Some(json!({ "name": "Ana", "phone": "+573001234567" })),
        )
        .await;
    assert_eq!(named.status, 200, "{}", named.json());
    assert_eq!(
        named.json()["data"],
        json!({ "lastStep": 1, "completedAt": null })
    );
    let [first_three @ .., _, _, _] = steps();
    for (path, body) in first_three {
        let saved = app.send("PUT", path, &first, Some(body)).await;
        assert_eq!(saved.status, 200, "{path}: {}", saved.json());
    }

    let again = app.sign_in(EMAIL).await;
    let resumed = app.get("/onboarding", &again).await;
    assert_eq!(
        resumed["progress"],
        json!({ "lastStep": 4, "completedAt": null })
    );
    assert_eq!(resumed["income"], steps()[2].1);
    assert_eq!(
        resumed["fixedExpenses"],
        json!({ "kinds": null, "currency": null, "monthlyTotal": null })
    );
    for (path, body) in steps().into_iter().skip(3) {
        let saved = app.send("PUT", path, &again, Some(body)).await;
        assert_eq!(saved.status, 200, "{path}: {}", saved.json());
    }
    let completed = app.send("POST", "/onboarding/complete", &again, None).await;

    assert_eq!(completed.status, 200, "{}", completed.json());
    let progress = completed.json()["data"].clone();
    assert_eq!(progress["lastStep"], 7);
    assert!(progress["completedAt"].is_string(), "{progress}");
    let [
        preferences,
        institutions,
        income,
        fixed_expenses,
        budget_plan,
        goals,
    ] = steps().map(|(_, body)| body);
    assert_eq!(
        app.get("/onboarding", &again).await,
        json!({
            "progress": progress,
            "preferences": preferences,
            "institutions": institutions,
            "income": income,
            "fixedExpenses": fixed_expenses,
            "budgetPlan": budget_plan,
            "goals": goals
        })
    );
    assert_eq!(
        app.get("/settings", &again).await,
        json!({
            "displayCurrency": "COP",
            "language": null,
            "homePeriod": "one_day",
            "timeZone": "America/Bogota",
            "toursSeen": [],
            "notifications": default_notifications(),
            "onboarding": progress
        })
    );
    let account = app.get("/me", &again).await;
    assert_eq!(
        (&account["name"], &account["phone"]),
        (&json!("Ana"), &json!("+573001234567"))
    );
}

// A fixed plan keeps no shares: what the onboarding answers for it, its shares null, is an answer
// the step takes again, against the table's own check (BAR-19 plan, task 8).
#[tokio::test]
async fn a_fixed_plan_is_read_back_without_shares_and_saved_again_as_read() {
    let app = App::start().await;
    let token = app.named().await;

    let saved = app
        .send(
            "PUT",
            "/onboarding/budget-plan",
            &token,
            Some(json!({ "plan": "saver" })),
        )
        .await;
    let read = app.get("/onboarding", &token).await["budgetPlan"].clone();
    let saved_again = app
        .send("PUT", "/onboarding/budget-plan", &token, Some(read.clone()))
        .await;

    assert_eq!(saved.status, 200, "{}", saved.json());
    assert_eq!(
        read,
        json!({ "plan": "saver", "spending": null, "saving": null, "investing": null })
    );
    assert_eq!(saved_again.status, 200, "{}", saved_again.json());
    assert_eq!(app.get("/onboarding", &token).await["budgetPlan"], read);
}

// Each setting is written alone: the others stay as they were. Every currency of the list is one
// the table of currencies holds, so none answers the foreign key's 503.
#[tokio::test]
async fn each_setting_s_write_leaves_the_others_as_they_were() {
    let app = App::start().await;
    let token = app.sign_in(EMAIL).await;

    let language = app
        .send(
            "PUT",
            "/settings/language",
            &token,
            Some(json!({ "language": "en" })),
        )
        .await;
    assert_eq!(language.status, 200, "{}", language.json());
    let period = app
        .send(
            "PUT",
            "/settings/home-period",
            &token,
            Some(json!({ "homePeriod": "thirty_days" })),
        )
        .await;
    assert_eq!(period.status, 200, "{}", period.json());
    let zone = app
        .send(
            "PUT",
            "/settings/time-zone",
            &token,
            Some(json!({ "timeZone": "Europe/Madrid" })),
        )
        .await;
    assert_eq!(zone.status, 200, "{}", zone.json());
    assert_eq!(zone.json()["data"]["timeZone"], "Europe/Madrid");
    for currency in ["COP", "USD", "EUR", "VES"] {
        let set = app
            .send(
                "PUT",
                "/settings/display-currency",
                &token,
                Some(json!({ "displayCurrency": currency })),
            )
            .await;
        assert_eq!(set.status, 200, "{currency}: {}", set.json());
        assert_eq!(
            (
                &set.json()["data"]["displayCurrency"],
                &set.json()["data"]["language"],
                &set.json()["data"]["homePeriod"]
            ),
            (&json!(currency), &json!("en"), &json!("thirty_days"))
        );
    }
    let tour = app
        .send(
            "POST",
            "/settings/tours-seen",
            &token,
            Some(json!({ "tour": "home" })),
        )
        .await;
    assert_eq!(tour.status, 200, "{}", tour.json());
    let cleared = app
        .send(
            "PUT",
            "/settings/display-currency",
            &token,
            Some(json!({ "displayCurrency": null })),
        )
        .await;

    assert_eq!(cleared.status, 200, "{}", cleared.json());
    assert_eq!(
        app.get("/settings", &token).await,
        json!({
            "displayCurrency": "USD",
            "language": "en",
            "homePeriod": "thirty_days",
            "timeZone": "Europe/Madrid",
            "toursSeen": ["home"],
            "notifications": default_notifications(),
            "onboarding": { "lastStep": 0, "completedAt": null }
        })
    );
    let period_cleared = app
        .send("PUT", "/settings/home-period", &token, Some(json!({})))
        .await;
    assert_eq!(period_cleared.status, 200, "{}", period_cleared.json());
    assert_eq!(
        app.get("/settings", &token).await,
        json!({
            "displayCurrency": "USD",
            "language": "en",
            "homePeriod": "one_day",
            "timeZone": "Europe/Madrid",
            "toursSeen": ["home"],
            "notifications": default_notifications(),
            "onboarding": { "lastStep": 0, "completedAt": null }
        })
    );
}

// One refusal per route that takes a body, each keyed at its field, through the real app: an
// unknown currency, language, period, time zone or code answers 422, never a 503 from a table that lacks it.
#[tokio::test]
async fn each_route_with_a_body_answers_422_at_the_field_it_refuses() {
    let app = App::start().await;
    let token = app.named().await;
    let before = app.get("/onboarding", &token).await;

    for (method, path, body, fields) in [
        (
            "PUT",
            "/onboarding/name",
            json!({ "phone": "+573001234567" }),
            json!({ "name": [IS_REQUIRED] }),
        ),
        (
            "PUT",
            "/onboarding/preferences",
            json!({ "displayCurrency": "GBP", "cryptos": ["btc", "doge"] }),
            json!({ "displayCurrency": [IS_NOT_ACCEPTED], "cryptos[1]": [IS_NOT_ACCEPTED] }),
        ),
        (
            "PUT",
            "/onboarding/institutions",
            json!({ "institutions": ["nu", "chase"] }),
            json!({ "institutions[1]": [IS_NOT_ACCEPTED] }),
        ),
        (
            "PUT",
            "/onboarding/income",
            json!({ "currency": "GBP", "net": "0" }),
            json!({ "currency": [IS_NOT_ACCEPTED], "net": [IS_NOT_VALID] }),
        ),
        (
            "PUT",
            "/onboarding/fixed-expenses",
            json!({ "kinds": ["rent"], "currency": "COP", "monthlyTotal": "1" }),
            json!({ "kinds[0]": [IS_NOT_ACCEPTED] }),
        ),
        (
            "PUT",
            "/onboarding/budget-plan",
            json!({ "plan": "custom", "spending": 65, "saving": 20, "investing": 15 }),
            json!({ "spending": [IS_NOT_VALID] }),
        ),
        (
            "PUT",
            "/onboarding/goals",
            json!({ "goals": [] }),
            json!({ "goals": [IS_NOT_VALID] }),
        ),
        (
            "PUT",
            "/settings/display-currency",
            json!({ "displayCurrency": "GBP" }),
            json!({ "displayCurrency": [IS_NOT_ACCEPTED] }),
        ),
        (
            "PUT",
            "/settings/language",
            json!({ "language": "fr" }),
            json!({ "language": [IS_NOT_ACCEPTED] }),
        ),
        (
            "PUT",
            "/settings/home-period",
            json!({ "homePeriod": "one_year" }),
            json!({ "homePeriod": [IS_NOT_ACCEPTED] }),
        ),
        (
            "PUT",
            "/settings/time-zone",
            json!({ "timeZone": "America Bogota" }),
            json!({ "timeZone": [IS_NOT_VALID] }),
        ),
        // In the shape of a name, but Postgres holds no such zone.
        (
            "PUT",
            "/settings/time-zone",
            json!({ "timeZone": "Mars/Olympus" }),
            json!({ "timeZone": [IS_NOT_ACCEPTED] }),
        ),
        (
            "POST",
            "/settings/tours-seen",
            json!({ "tour": "casino" }),
            json!({ "tour": [IS_NOT_ACCEPTED] }),
        ),
        (
            "PUT",
            "/settings/notifications",
            json!({ "enabled": true }),
            json!({ "kind": [IS_REQUIRED] }),
        ),
        (
            "PUT",
            "/settings/notifications",
            json!({ "kind": null, "enabled": true }),
            json!({ "kind": [IS_REQUIRED] }),
        ),
        (
            "PUT",
            "/settings/notifications",
            json!({ "kind": "news" }),
            json!({ "enabled": [IS_REQUIRED] }),
        ),
        (
            "PUT",
            "/settings/notifications",
            json!({ "kind": "news", "enabled": null }),
            json!({ "enabled": [IS_REQUIRED] }),
        ),
        (
            "PUT",
            "/settings/notifications",
            json!({ "kind": "sms", "enabled": true }),
            json!({ "kind": [IS_NOT_ACCEPTED] }),
        ),
        (
            "PUT",
            "/settings/notifications",
            json!({ "kind": "news", "enabled": "true" }),
            json!({ "enabled": ["expected a boolean"] }),
        ),
    ] {
        let response = app.send(method, path, &token, Some(body)).await;
        assert_fields(&response, &fields);
    }

    assert_eq!(app.get("/onboarding", &token).await, before);
    let settings = app.get("/settings", &token).await;
    assert_eq!(settings["displayCurrency"], "USD");
    assert_eq!(settings["timeZone"], "America/Bogota");
    assert_eq!(settings["notifications"], default_notifications());
}

// A switch is the person's own choice once moved, read back on every read and moved again in
// place; the kinds never moved keep their defaults, and no other setting moves (BAR-97 spec §3.14).
#[tokio::test]
async fn a_switch_moved_is_read_back_and_moved_again() {
    let app = App::start().await;
    let token = app.sign_in(EMAIL).await;

    let news_on = app
        .send(
            "PUT",
            "/settings/notifications",
            &token,
            Some(json!({ "kind": "news", "enabled": true })),
        )
        .await;
    assert_eq!(news_on.status, 200, "{}", news_on.json());
    assert_eq!(
        news_on.json()["data"]["notifications"],
        json!([
            { "kind": "price_alerts", "enabled": true },
            { "kind": "trends", "enabled": true },
            { "kind": "news", "enabled": true },
            { "kind": "goals", "enabled": true }
        ])
    );
    for (kind, enabled) in [("price_alerts", false), ("news", false)] {
        let moved = app
            .send(
                "PUT",
                "/settings/notifications",
                &token,
                Some(json!({ "kind": kind, "enabled": enabled })),
            )
            .await;
        assert_eq!(moved.status, 200, "{kind}: {}", moved.json());
    }

    assert_eq!(
        app.get("/settings", &token).await,
        json!({
            "displayCurrency": "USD",
            "language": null,
            "homePeriod": "one_day",
            "timeZone": "America/Bogota",
            "toursSeen": [],
            "notifications": [
                { "kind": "price_alerts", "enabled": false },
                { "kind": "trends", "enabled": true },
                { "kind": "news", "enabled": false },
                { "kind": "goals", "enabled": true }
            ],
            "onboarding": { "lastStep": 0, "completedAt": null }
        })
    );
}

const PUSH_TOKEN: &str = "ExponentPushToken[xxxxxxxxxxxxxxxxxxxxxx]";
const OTHER_PUSH_TOKEN: &str = "ExpoPushToken[yyyyyyyyyyyyyyyyyyyyyy]";

// A session has one token, kept for the session that asks, and a new one replaces it (BAR-97 spec
// §3.15).
#[tokio::test]
async fn a_push_token_is_kept_for_the_asking_session_and_replaced_by_its_next() {
    let app = App::start().await;
    let token = app.sign_in(EMAIL).await;
    let session = app.session_of(&token).await;

    app.keep_push_token(&token, PUSH_TOKEN).await;
    assert_eq!(app.push_tokens(), [format!("{session}|{PUSH_TOKEN}")]);
    app.keep_push_token(&token, OTHER_PUSH_TOKEN).await;

    assert_eq!(app.push_tokens(), [format!("{session}|{OTHER_PUSH_TOKEN}")]);
}

// A token another session held moves to the session that sends it: the same phone, signed in
// again (BAR-97 spec §3.15; BAR-31 plan R5).
#[tokio::test]
async fn a_push_token_another_session_held_moves_to_the_one_that_sends_it() {
    let app = App::start().await;
    let first = app.sign_in(EMAIL).await;
    let second = app.sign_in(EMAIL).await;
    let second_session = app.session_of(&second).await;
    app.keep_push_token(&first, PUSH_TOKEN).await;

    app.keep_push_token(&second, PUSH_TOKEN).await;

    assert_eq!(
        app.push_tokens(),
        [format!("{second_session}|{PUSH_TOKEN}")]
    );
}

// Forgetting removes the asking session's token alone, and a session with none answers the same.
#[tokio::test]
async fn a_push_token_forgotten_is_gone_from_its_session_alone() {
    let app = App::start().await;
    let first = app.sign_in(EMAIL).await;
    let second = app.sign_in(EMAIL).await;
    let first_session = app.session_of(&first).await;
    app.keep_push_token(&first, PUSH_TOKEN).await;
    app.keep_push_token(&second, OTHER_PUSH_TOKEN).await;

    app.forget_push_token(&second).await;
    assert_eq!(app.push_tokens(), [format!("{first_session}|{PUSH_TOKEN}")]);
    app.forget_push_token(&second).await;
    app.forget_push_token(&first).await;

    assert!(app.push_tokens().is_empty());
}

// The token is required and in one of its two forms; a refusal names the field alone, never quotes
// what was sent, and keeps nothing (BAR-31 plan R1).
#[tokio::test]
async fn a_push_token_that_is_not_one_is_refused_at_its_field() {
    let app = App::start().await;
    let token = app.sign_in(EMAIL).await;
    let too_long = format!("ExponentPushToken[{}]", "a".repeat(182));
    assert_eq!(too_long.len(), 201);
    let mut refused = vec![
        (json!({}), IS_REQUIRED),
        (json!({ "token": null }), IS_REQUIRED),
        (json!({ "token": 5 }), "expected a string"),
    ];
    for text in [
        "ExponentPushToken",
        "ExponentPushToken[xxxx yyyy]",
        too_long.as_str(),
    ] {
        refused.push((json!({ "token": text }), IS_NOT_VALID));
    }

    for (body, message) in refused {
        let sent = body["token"].as_str().map(ToOwned::to_owned);
        let response = app
            .send("PUT", "/settings/push-token", &token, Some(body))
            .await;

        assert_fields(&response, &json!({ "token": [message] }));
        if let Some(sent) = sent {
            assert!(!quotes(&response, &sent), "{sent}");
        }
    }
    assert!(app.push_tokens().is_empty());
}

// A field the step does not know, such as a risk profile, which Barras never asks, refuses the
// whole body: the answer stored stays as it was (BAR-19 plan S10).
#[tokio::test]
async fn a_body_with_a_field_the_step_does_not_know_is_refused_and_changes_nothing() {
    let app = App::start().await;
    let token = app.named().await;
    let [_, _, (income, answer), ..] = steps();
    let saved = app.send("PUT", income, &token, Some(answer)).await;
    assert_eq!(saved.status, 200, "{}", saved.json());
    let before = app.get("/onboarding", &token).await;

    let refused = app
        .send(
            "PUT",
            "/onboarding/income",
            &token,
            Some(json!({ "currency": "USD", "net": "10", "risk": "high" })),
        )
        .await;

    assert_error(&refused, 400, "MALFORMED_REQUEST");
    assert_eq!(app.get("/onboarding", &token).await, before);
}

// No step and no completion before the name: the onboarding stays as it was.
#[tokio::test]
async fn a_step_or_the_completion_before_the_name_answers_409() {
    let app = App::start().await;
    let token = app.sign_in(EMAIL).await;
    let before = app.get("/onboarding", &token).await;

    for (path, body) in steps() {
        let response = app.send("PUT", path, &token, Some(body)).await;
        assert_error(&response, 409, "ONBOARDING_NAME_REQUIRED");
    }
    let completion = app.send("POST", "/onboarding/complete", &token, None).await;

    assert_error(&completion, 409, "ONBOARDING_NAME_REQUIRED");
    assert_eq!(app.get("/onboarding", &token).await, before);
}

// Postgres stopped: the stores answer 503, and so does the name, whose account identity keeps, the
// bridge turning identity's failure into settings' own (BAR-19 plan S8).
#[tokio::test]
async fn while_postgres_is_stopped_the_routes_answer_503() {
    let mut app = App::start().await;
    let token = app.sign_in(EMAIL).await;

    app.stop_postgres();

    for (method, path, body) in [
        ("GET", "/onboarding", None),
        ("PUT", "/onboarding/name", Some(json!({ "name": "Ana" }))),
        ("GET", "/settings", None),
        (
            "PUT",
            "/settings/notifications",
            Some(json!({ "kind": "news", "enabled": true })),
        ),
        (
            "PUT",
            "/settings/push-token",
            Some(json!({ "token": PUSH_TOKEN })),
        ),
        ("DELETE", "/settings/push-token", None),
    ] {
        let response = app.send(method, path, &token, body).await;
        assert_error(&response, 503, "SETTINGS_UNAVAILABLE");
        assert!(!quotes(&response, PUSH_TOKEN));
    }
}

/// The offline app, which accepts `TOKEN` for a person signed in now.
fn offline_app() -> TestClient {
    let now = OffsetDateTime::now_utc();
    let principal = Principal {
        user_id: UserId::generate(),
        session_id: SessionId::parse("0193a5b8-7c2e-7d4f-8a1b-000000000001").unwrap(),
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

const TOKEN: &str = "a token the offline app accepts";

// The catalogs live in code, so the options answer while every store is down; the settings, their
// switches and the push token, which a store keeps, do not (BAR-19 plan S13).
#[tokio::test]
async fn the_options_answer_on_the_offline_app() {
    let client = offline_app();

    let options = signed_in(&client, "GET", "/options", TOKEN, None).await;
    let settings = signed_in(&client, "GET", "/settings", TOKEN, None).await;
    let switch = signed_in(
        &client,
        "PUT",
        "/settings/notifications",
        TOKEN,
        Some(json!({ "kind": "news", "enabled": true })),
    )
    .await;
    let kept = signed_in(
        &client,
        "PUT",
        "/settings/push-token",
        TOKEN,
        Some(json!({ "token": PUSH_TOKEN })),
    )
    .await;
    let forgotten = signed_in(&client, "DELETE", "/settings/push-token", TOKEN, None).await;

    assert_eq!(options.status, 200, "{}", options.json());
    let data = options.json()["data"].clone();
    assert_eq!(data["currencies"], json!(["COP", "USD", "EUR", "VES"]));
    assert_eq!(data["defaultDisplayCurrency"], "USD");
    assert_eq!(data["languages"], json!(["es", "en"]));
    assert_eq!(
        data["homePeriods"],
        json!(["one_day", "seven_days", "thirty_days"])
    );
    assert_error(&settings, 503, "SETTINGS_UNAVAILABLE");
    assert_error(&switch, 503, "SETTINGS_UNAVAILABLE");
    assert_error(&kept, 503, "SETTINGS_UNAVAILABLE");
    assert_error(&forgotten, 503, "SETTINGS_UNAVAILABLE");
}

// Every route is signed in: without a token the bearer guard answers before the handler runs.
#[tokio::test]
async fn every_route_answers_401_without_a_token() {
    let client = offline_app();

    for (method, path) in [
        ("GET", "/onboarding"),
        ("PUT", "/onboarding/name"),
        ("PUT", "/onboarding/preferences"),
        ("PUT", "/onboarding/institutions"),
        ("PUT", "/onboarding/income"),
        ("PUT", "/onboarding/fixed-expenses"),
        ("PUT", "/onboarding/budget-plan"),
        ("PUT", "/onboarding/goals"),
        ("POST", "/onboarding/complete"),
        ("GET", "/settings"),
        ("PUT", "/settings/display-currency"),
        ("PUT", "/settings/language"),
        ("PUT", "/settings/home-period"),
        ("PUT", "/settings/notifications"),
        ("POST", "/settings/tours-seen"),
        ("PUT", "/settings/push-token"),
        ("DELETE", "/settings/push-token"),
        ("GET", "/options"),
    ] {
        let response = client
            .send(TestRequest::new(method, &format!("/api/v1{path}")))
            .await;
        assert_error(&response, 401, "UNAUTHENTICATED");
    }
}
