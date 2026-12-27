//! Pro, whole (BAR-53 spec §6; BAR-54 plan), in-process through `TestClient` on the app of `support`,
//! with containers of each test's own: the notices of RevenueCat, the plan they lead to, and
//! RevenueCat down, slow or answering something else. RevenueCat is a recorded source whose
//! answers each test makes up from its document, and it fails the test when it is asked for
//! anything more, or less, than they say.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration test crate: every item is test code

mod support;

use std::fs;
use std::io::{self, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use barras_adapter_crypto::WebhookSignatures;
use barras_adapter_crypto::testing::sign_notice;
use barras_adapter_http::bind;
use barras_adapter_http::testing::{TestRequest, TestResponse};
use barras_adapter_providers::{
    ProviderMetrics, RevenueCat, RevenueCatProject, SourceUrl, UserAgent,
};
use barras_api::{BillingPorts, serve};
use barras_billing::domain::reading::TestPurchases;
use barras_kernel::UserId;
use barras_testkit::{PostgresContainer, Received, RecordedSource, WebSocketClient, closed_port};
use serde_json::{Value, json};
use time::OffsetDateTime;
use tokio::sync::oneshot;
use tracing_subscriber::fmt::MakeWriter;

use support::{ANA, App, BEA, assert_error};

const ANY_PORT: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
const KEY: &str = "sk_test_key";
const SECRET: &str = "whsec_test";
/// Made up, as the ids that Ana and Bea have at RevenueCat.
const ANA_THERE: &str = "a1a1a1a1-a1a1-41a1-a1a1-a1a1a1a1a1a1";
const BEA_THERE: &str = "b2b2b2b2-b2b2-42b2-a2b2-b2b2b2b2b2b2";
const WEBHOOK: &str = "/api/v1/webhooks/revenuecat";

/// The answers of RevenueCat, each to one request, in their order for one customer.
struct Answers {
    folder: PathBuf,
    exchanges: Vec<Value>,
}

impl Answers {
    fn none() -> Self {
        let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(UserId::generate().to_string());
        fs::create_dir(&folder).unwrap();
        Self {
            folder,
            exchanges: Vec::new(),
        }
    }

    fn then(self, customer: &str, status: u16, body: &Value) -> Self {
        self.after(customer, status, body, 0)
    }

    /// The answer `body` to a reading of `customer`, `delay_ms` late.
    fn after(mut self, customer: &str, status: u16, body: &Value, delay_ms: u64) -> Self {
        let file = format!("{}_body.json", self.exchanges.len());
        fs::write(self.folder.join(&file), body.to_string()).unwrap();
        self.exchanges.push(json!({
            "request": {
                "method": "GET",
                "path": format!("/v2/projects/proj_test/customers/{customer}/subscriptions"),
                "query": "limit=100",
                "headers": { "authorization": format!("Bearer {KEY}") },
            },
            "response": {
                "status": status,
                "headers": { "content-type": "application/json" },
                "body": file,
                "delayMs": delay_ms,
            },
        }));
        self
    }

    async fn play(&self) -> RecordedSource {
        let recording = json!({
            "origin": "Made up by the test from RevenueCat's document of its API v2.",
            "exchanges": self.exchanges,
        });
        let file = self.folder.join("recording.json");
        fs::write(&file, recording.to_string()).unwrap();
        RecordedSource::start(file).await
    }
}

impl Drop for Answers {
    fn drop(&mut self) {
        // A folder left behind is only litter in the target folder.
        let _ = fs::remove_dir_all(&self.folder);
    }
}

/// What RevenueCat says of a customer who holds `subscriptions`.
fn holding(subscriptions: &[Value]) -> Value {
    json!({ "object": "list", "items": subscriptions, "next_page": null })
}

/// A subscription that gives access until `ends_at` and will not renew.
fn until(ends_at: OffsetDateTime, environment: &str) -> Value {
    json!({
        "id": "sub_month",
        "ownership": "purchased",
        "gives_access": true,
        "ends_at": ends_at.unix_timestamp() * 1_000,
        "auto_renewal_status": "will_not_renew",
        "status": "active",
        "environment": environment,
        "store": "app_store",
        "management_url": "https://apps.apple.com/account/subscriptions",
    })
}

/// The app that asks RevenueCat at `url`, on `postgres`, at `now`.
async fn selling(
    url: &str,
    test_purchases: TestPurchases,
    postgres: PostgresContainer,
    now: OffsetDateTime,
) -> App {
    let revenuecat = RevenueCat::new(
        &SourceUrl::parse(url).unwrap(),
        &RevenueCatProject::parse("proj_test").unwrap(),
        KEY.to_owned(),
        &UserAgent::new("barras-api", "1.2.3").unwrap(),
        BillingPorts::request_settings(),
        &ProviderMetrics::register(&prometheus::Registry::new()).unwrap(),
    )
    .unwrap();
    App::start_with(postgres, now, |billing, valkey| {
        let signatures = WebhookSignatures::new(SECRET).unwrap();
        billing
            .switched_on(valkey, revenuecat, signatures, test_purchases)
            .unwrap()
    })
    .await
}

/// The time by the second, which is what the tokens and RevenueCat keep.
fn now() -> OffsetDateTime {
    OffsetDateTime::now_utc().replace_nanosecond(0).unwrap()
}

fn in_a_month() -> OffsetDateTime {
    now() + time::Duration::days(30)
}

/// The app with Ana signed in and known at RevenueCat, which plays `source`.
async fn with_ana(source: &RecordedSource) -> (App, String) {
    with_ana_where(source, TestPurchases::Drop).await
}

async fn with_ana_where(source: &RecordedSource, purchases: TestPurchases) -> (App, String) {
    let app = selling(
        &source.url(),
        purchases,
        PostgresContainer::start().await,
        now(),
    )
    .await;
    let token = app.sign_in(ANA).await;
    known_there(&app, ANA, ANA_THERE);
    (app, token)
}

/// Gives the person of `email` the id `customer`, in place of the random one their app asks for.
fn known_there(app: &App, email: &str, customer: &str) {
    app.postgres.psql(&format!(
        "INSERT INTO barras.billing_customers (user_id, customer_id, created_at) \
         SELECT id, '{customer}', now() FROM barras.users WHERE email = '{email}'"
    ));
}

fn notice(id: &str, kind: &str, names: &Value) -> Vec<u8> {
    let mut event = json!({ "id": id, "type": kind });
    for (field, value) in names.as_object().unwrap() {
        event[field] = value.clone();
    }
    json!({ "api_version": "1.0", "event": event })
        .to_string()
        .into_bytes()
}

/// What the webhook answers to `body`, signed by RevenueCat at the app's own time.
async fn notify(app: &App, body: Vec<u8>) -> TestResponse {
    let signature = sign_notice(SECRET, &body, app.now.unix_timestamp());
    post_notice(app, body, &signature).await
}

async fn post_notice(app: &App, body: Vec<u8>, signature: &str) -> TestResponse {
    let request = TestRequest::new("POST", WEBHOOK)
        .header("content-type", "application/json")
        .header("x-revenuecat-webhook-signature", signature)
        .body(body);
    app.client.send(request).await
}

async fn plan_of(app: &App, token: &str) -> String {
    let me = app.get(token, "/me").await;
    me["plan"].as_str().unwrap().to_owned()
}

fn about_ana(id: &str, kind: &str) -> Vec<u8> {
    notice(id, kind, &json!({ "app_user_id": ANA_THERE }))
}

#[tokio::test]
async fn a_forged_an_old_and_an_unsigned_notice_read_nothing() {
    let source = Answers::none().play().await;
    let (app, token) = with_ana(&source).await;
    let body = about_ana("evt_1", "INITIAL_PURCHASE");
    let sent = app.now.unix_timestamp();

    let forged = post_notice(&app, body.clone(), &sign_notice("other", &body, sent)).await;
    let old = post_notice(&app, body.clone(), &sign_notice(SECRET, &body, sent - 301)).await;
    let unsigned = app
        .client
        .send(TestRequest::new("POST", WEBHOOK).body(body))
        .await;

    for refused in [forged, old, unsigned] {
        assert_error(&refused, 401, "NOTICE_SIGNATURE_INVALID");
    }
    assert_eq!(plan_of(&app, &token).await, "LITE");
}

#[tokio::test]
async fn a_notice_gives_pro_and_the_same_one_again_reads_nothing() {
    let pro = holding(&[until(in_a_month(), "production")]);
    let answers = Answers::none().then(ANA_THERE, 200, &pro);
    let source = answers.play().await;
    let (app, token) = with_ana(&source).await;

    for _ in 0..2 {
        let answer = notify(&app, about_ana("evt_1", "INITIAL_PURCHASE")).await;
        assert_eq!(answer.status, 200, "{}", answer.json());
    }

    assert_eq!(plan_of(&app, &token).await, "PRO");
}

#[tokio::test]
async fn notices_out_of_order_leave_what_revenuecat_says_now() {
    let ended = holding(&[]);
    let answers = Answers::none()
        .then(ANA_THERE, 200, &ended)
        .then(ANA_THERE, 200, &ended);
    let source = answers.play().await;
    let (app, token) = with_ana(&source).await;

    // The end arrives before the purchase it ends.
    for (id, kind) in [("evt_2", "EXPIRATION"), ("evt_1", "INITIAL_PURCHASE")] {
        assert_eq!(notify(&app, about_ana(id, kind)).await.status, 200);
    }

    assert_eq!(plan_of(&app, &token).await, "LITE");
}

#[tokio::test]
async fn a_transfer_reads_both_and_moves_pro() {
    let pro = holding(&[until(in_a_month(), "production")]);
    let answers = Answers::none()
        .then(ANA_THERE, 200, &pro)
        .then(ANA_THERE, 200, &holding(&[]))
        .then(BEA_THERE, 200, &pro);
    let source = answers.play().await;
    let (app, ana) = with_ana(&source).await;
    let bea = app.sign_in(BEA).await;
    known_there(&app, BEA, BEA_THERE);
    assert_eq!(
        notify(&app, about_ana("evt_1", "INITIAL_PURCHASE"))
            .await
            .status,
        200
    );
    assert_eq!(plan_of(&app, &ana).await, "PRO");

    let names = json!({ "transferred_from": [ANA_THERE], "transferred_to": [BEA_THERE] });
    let answer = notify(&app, notice("evt_2", "TRANSFER", &names)).await;

    assert_eq!(answer.status, 200, "{}", answer.json());
    assert_eq!(plan_of(&app, &ana).await, "LITE");
    assert_eq!(plan_of(&app, &bea).await, "PRO");
}

#[tokio::test]
async fn a_notice_about_nobody_is_taken_and_reads_nothing() {
    let source = Answers::none().play().await;
    let (app, _) = with_ana(&source).await;
    let stranger = json!({ "app_user_id": BEA_THERE, "aliases": ["$RCAnonymousID:1"] });

    let answer = notify(&app, notice("evt_1", "INITIAL_PURCHASE", &stranger)).await;

    assert_eq!(answer.status, 200, "{}", answer.json());
}

#[tokio::test]
async fn a_test_purchase_gives_pro_only_where_they_count() {
    for (purchases, plan) in [(TestPurchases::Drop, "LITE"), (TestPurchases::Count, "PRO")] {
        let sandbox = holding(&[until(in_a_month(), "sandbox")]);
        let source = Answers::none().then(ANA_THERE, 200, &sandbox).play().await;
        let (app, token) = with_ana_where(&source, purchases).await;

        let answer = notify(&app, about_ana("evt_1", "INITIAL_PURCHASE")).await;

        assert_eq!(answer.status, 200, "{}", answer.json());
        assert_eq!(plan_of(&app, &token).await, plan, "{purchases:?}");
    }
}

#[tokio::test]
async fn while_revenuecat_is_down_slow_or_says_something_else_nothing_changes() {
    let pro = holding(&[until(in_a_month(), "production")]);
    let nothing = json!({});
    let down = Answers::none()
        .then(ANA_THERE, 503, &nothing)
        .then(ANA_THERE, 503, &nothing);
    let slow = Answers::none()
        .after(ANA_THERE, 200, &pro, 6_000)
        .after(ANA_THERE, 200, &pro, 6_000);
    let something_else = Answers::none().then(ANA_THERE, 200, &nothing);

    for (name, answers) in [
        ("down", down),
        ("slow", slow),
        ("something else", something_else),
    ] {
        let source = answers.play().await;
        let (app, token) = with_ana(&source).await;

        let synced = app.send("POST", "/subscription/sync", &token, None).await;

        // Its own code within the 5 seconds of a request, never the timeout of the route.
        let code = synced.error_code();
        assert_eq!(code.as_deref(), Some("BILLING_UNAVAILABLE"), "{name}");
        assert_eq!(synced.status, 503, "{name}");
        assert_eq!(plan_of(&app, &token).await, "LITE", "{name}");
    }
}

#[tokio::test]
async fn a_notice_that_could_not_be_read_is_asked_for_again_and_then_gives_pro() {
    let pro = holding(&[until(in_a_month(), "production")]);
    let answers = Answers::none()
        .then(ANA_THERE, 401, &json!({}))
        .then(ANA_THERE, 200, &pro);
    let source = answers.play().await;
    let (app, token) = with_ana(&source).await;

    let failed = notify(&app, about_ana("evt_1", "INITIAL_PURCHASE")).await;
    let again = notify(&app, about_ana("evt_1", "INITIAL_PURCHASE")).await;

    assert_error(&failed, 503, "BILLING_UNAVAILABLE");
    assert_eq!(again.status, 200, "{}", again.json());
    assert_eq!(plan_of(&app, &token).await, "PRO");
}

/// The session that follows `refresh_token`.
async fn refresh(app: &App, refresh_token: &str) -> Value {
    let body = json!({ "refreshToken": refresh_token });
    let request = TestRequest::new("POST", "/api/v1/auth/refresh").json(&body);
    let answer = app.client.send(request).await;
    assert_eq!(answer.status, 200, "{}", answer.json());
    answer.json()["data"].take()
}

/// The claims an access token carries, whose plan is what each route goes by.
fn claims_of(access_token: &str) -> Value {
    use base64::Engine as _;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;

    let claims = access_token.split('.').nth(1).unwrap();
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(claims).unwrap()).unwrap()
}

#[tokio::test]
async fn a_purchase_turns_the_session_into_pro_after_a_sync_and_a_refresh_and_ends_by_itself() {
    let ends_at = in_a_month();
    let pro = holding(&[until(ends_at, "production")]);
    let source = Answers::none().then(ANA_THERE, 200, &pro).play().await;
    let app = selling(
        &source.url(),
        TestPurchases::Drop,
        PostgresContainer::start().await,
        now(),
    )
    .await;
    let session = app.sign_in_whole(ANA).await;
    known_there(&app, ANA, ANA_THERE);
    let lite = session["accessToken"].as_str().unwrap();
    let customer = app.send("POST", "/subscription/customer", lite, None).await;
    assert_eq!(customer.json()["data"]["customerId"], ANA_THERE);

    let synced = app.send("POST", "/subscription/sync", lite, None).await;
    let refreshed = refresh(&app, session["refreshToken"].as_str().unwrap()).await;

    assert_eq!(synced.status, 200, "{}", synced.json());
    assert_eq!(synced.json()["data"]["plan"], "PRO");
    let token = refreshed["accessToken"].as_str().unwrap();
    assert_ne!(claims_of(token), claims_of(lite));
    assert!(claims_of(token).to_string().contains("PRO"));
    assert!(
        claims_of(token)
            .to_string()
            .contains(&ends_at.unix_timestamp().to_string())
    );

    // A second after its end, with RevenueCat out of reach and nobody having said anything.
    let nowhere = format!("http://127.0.0.1:{}", closed_port());
    let later = ends_at + time::Duration::SECOND;
    let app = selling(&nowhere, TestPurchases::Drop, app.postgres, later).await;
    let token = app.sign_in(ANA).await;
    assert_eq!(plan_of(&app, &token).await, "LITE");
    assert_eq!(app.get(&token, "/subscription").await["plan"], "LITE");
}

#[tokio::test]
async fn the_change_of_plan_reaches_the_person_s_app_and_nobody_else_s() {
    let pro = holding(&[until(in_a_month(), "production")]);
    let source = Answers::none().then(ANA_THERE, 200, &pro).play().await;
    let (app, ana) = with_ana(&source).await;
    let bea = app.sign_in(BEA).await;
    let App {
        client,
        served,
        now,
        postgres: _postgres,
        ..
    } = app;
    let public = bind("public", ANY_PORT).await.unwrap();
    let internal = bind("internal", ANY_PORT).await.unwrap();
    let url = format!("ws://{}/api/v1/realtime", public.local_addr().unwrap());
    let (stop, stopped) = oneshot::channel::<()>();
    let serving = tokio::spawn(serve(served, public, internal, async move {
        let _ = stopped.await;
    }));
    let mut hers = admitted(&url, &ana).await;
    let mut other = admitted(&url, &bea).await;

    let body = about_ana("evt_1", "INITIAL_PURCHASE");
    let signature = sign_notice(SECRET, &body, now.unix_timestamp());
    let request = TestRequest::new("POST", WEBHOOK)
        .header("x-revenuecat-webhook-signature", &signature)
        .body(body);
    assert_eq!(client.send(request).await.status, 200);

    let event = hers.next_json(Duration::from_secs(5)).await;
    assert_eq!(event["type"], "entitlements.changed", "{event}");
    assert_eq!(event["data"], json!({}));
    other
        .send_json(&json!({ "type": "subscribe", "channels": ["nowhere"] }))
        .await;
    let next = other.next_json(Duration::from_secs(5)).await;
    assert_ne!(next["type"], "entitlements.changed", "{next}");
    stop.send(()).unwrap();
    serving.await.unwrap().unwrap();
}

/// A client of the gateway at `url`, let in with `token`. Until the node's subscription is up the
/// gateway closes each socket with 1013, so it tries again.
async fn admitted(url: &str, token: &str) -> WebSocketClient {
    for _ in 0..50 {
        let mut client = WebSocketClient::connect(url).await;
        client
            .send_json(&json!({ "type": "auth", "token": token }))
            .await;
        match client.next_json_or_close(Duration::from_secs(5)).await {
            Received::Json(ready) => {
                assert_eq!(ready["type"], "ready", "{ready}");
                return client;
            }
            Received::Close(close) => assert_eq!(close.code, 1013, "{close:?}"),
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    unreachable!("the gateway let nobody in within 5 seconds")
}

#[tokio::test]
async fn with_billing_off_the_subscription_answers_lite_and_the_rest_503() {
    let app = App::start().await;
    let token = app.sign_in(ANA).await;

    let subscription = app.get(&token, "/subscription").await;
    let customer = app
        .send("POST", "/subscription/customer", &token, None)
        .await;
    let synced = app.send("POST", "/subscription/sync", &token, None).await;
    let noticed = notify(&app, about_ana("evt_1", "INITIAL_PURCHASE")).await;

    assert_eq!(subscription["plan"], "LITE");
    for refused in [customer, synced, noticed] {
        assert_error(&refused, 503, "BILLING_UNAVAILABLE");
    }
}

// Switching billing off stops the sales: whoever has paid keeps what they paid for.
#[tokio::test]
async fn with_billing_off_whoever_holds_a_live_subscription_stays_on_pro() {
    let app = App::start().await;
    let token = app.sign_in(ANA).await;
    known_there(&app, ANA, ANA_THERE);
    app.postgres.psql(
        "UPDATE barras.billing_customers SET read_at = now(); \
         INSERT INTO barras.subscriptions (user_id, subscription_id, gives_access, ends_at, renews, \
             state, store, environment) \
         SELECT user_id, 'sub_month', true, now() + interval '30 days', false, 'active', \
             'app_store', 'production' FROM barras.billing_customers",
    );

    assert_eq!(app.get(&token, "/subscription").await["plan"], "PRO");
    assert_eq!(plan_of(&app, &token).await, "PRO");
}

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'writer> MakeWriter<'writer> for Capture {
    type Writer = Self;

    fn make_writer(&'writer self) -> Self {
        self.clone()
    }
}

#[tokio::test(flavor = "current_thread")]
async fn no_log_carries_the_id_the_key_the_secret_or_the_notice() {
    let pro = holding(&[until(in_a_month(), "production")]);
    let answers = Answers::none()
        .then(ANA_THERE, 200, &pro)
        .then(ANA_THERE, 503, &json!({}))
        .then(ANA_THERE, 503, &json!({}));
    let source = answers.play().await;
    let (app, token) = with_ana(&source).await;
    let capture = Capture::default();
    // Down to `debug`, the lowest level any deployment is run at to look for a fault.
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::DEBUG)
        .with_writer(capture.clone())
        .finish();
    let logging = tracing::subscriber::set_default(subscriber);

    let names = json!({ "app_user_id": ANA_THERE, "price": "body-marker" });
    let read = notify(&app, notice("evt_1", "INITIAL_PURCHASE", &names)).await;
    let failed = notify(&app, notice("evt_2", "RENEWAL", &names)).await;
    app.postgres
        .psql("ALTER TABLE barras.subscriptions RENAME TO hidden");
    let unread = app.send("GET", "/me", &token, None).await;
    drop(logging);

    assert_eq!((read.status, failed.status, unread.status), (200, 503, 503));
    let log = String::from_utf8(capture.0.lock().unwrap().clone()).unwrap();
    assert!(log.contains("request failed"), "{log}");
    let bare = ANA_THERE.replace('-', "");
    for hidden in [ANA_THERE, bare.as_str(), KEY, SECRET, "body-marker"] {
        assert!(!log.contains(hidden), "{hidden}: {log}");
    }
}
