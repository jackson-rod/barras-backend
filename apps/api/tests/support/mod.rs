//! What the tests of capital's routes and of Home share: the app `build_app` wires, with identity's,
//! capital's and markets' ports wired as the binary wires them, on containers of the test's own.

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
    BillingPorts, BudgetsPorts, CapitalPorts, Dependencies, GoalsPorts, IdentityCrypto,
    IdentityPorts, MarketsPorts, NewsPorts, SettingsPorts, build_app,
};
use barras_identity::domain::email_address::EmailAddress;
use barras_identity::domain::provider::Provider;
use barras_identity::testing::{FakeMailer, FakeSecurityEvents};
use barras_kernel::{FixedClock, uuid_at};
use barras_testkit::{PostgresContainer, ValkeyContainer};
use serde_json::{Value, json};
use time::OffsetDateTime;

pub const ANA: &str = "ana@barras.test";
pub const BEA: &str = "bea@barras.test";

/// The version of the consent that every migration publishes.
const DRAFT_1: &str = "draft-1";

/// The app with identity and capital on containers of the test's own.
pub struct App {
    pub client: TestClient,
    mailer: Arc<FakeMailer>,
    /// The time of the app's clock, which stands still.
    #[allow(dead_code)] // each test file compiles its own copy, and not every one reads it
    pub now: OffsetDateTime,
    /// The app's database, for what no route writes.
    #[allow(dead_code)] // each test file compiles its own copy, and not every one reads it
    pub postgres: PostgresContainer,
    /// The whole app, for a test that serves it on a real socket; `client` reaches the same one.
    #[allow(dead_code)] // each test file compiles its own copy, and not every one reads it
    pub served: barras_api::App,
    _valkey: ValkeyContainer,
}

/// A refresher that is never there: no test signs in with Apple or Google.
struct NoRefresher;

impl KeyMissing for NoRefresher {
    fn key_missing(&self, _provider: Provider) {}
}

impl App {
    /// The app on a database that holds nothing but what the migrations write, now.
    #[allow(dead_code)] // each test file compiles its own copy, and not every one calls it
    pub async fn start() -> Self {
        Self::start_on(PostgresContainer::start().await, OffsetDateTime::now_utc()).await
    }

    /// The app on `postgres`, with every migration applied, at the time `now`.
    pub async fn start_on(postgres: PostgresContainer, now: OffsetDateTime) -> Self {
        Self::start_with(postgres, now, |billing, _| billing).await
    }

    /// The same, with the billing that `switch` makes of the one that is off.
    pub async fn start_with(
        postgres: PostgresContainer,
        now: OffsetDateTime,
        switch: impl FnOnce(BillingPorts, &Valkey) -> BillingPorts,
    ) -> Self {
        let valkey = ValkeyContainer::start().await;
        let url = DatabaseUrl::parse(postgres.url()).unwrap();
        migrate(&url).await.unwrap();
        let pools = Pools::new("barras-api", &url, &url, NonZeroU32::new(10).unwrap());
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
        let clock = Arc::new(FixedClock::new(now));
        let billing = BillingPorts::wire(&pools, Arc::clone(&clock) as _);
        let billing = switch(billing, &valkey_client);
        let identity = IdentityPorts::wire(
            &pools,
            &valkey_client,
            crypto,
            Arc::clone(&mailer) as _,
            Arc::new(FakeSecurityEvents::default()),
            &billing,
            Arc::clone(&clock) as _,
        )
        .unwrap();
        // On identity's clock and markets' catalog, as the binary wires it.
        let settings = SettingsPorts::wire(
            &pools,
            identity.set_account_details(),
            Arc::clone(&clock) as _,
        );
        let news = NewsPorts::wire(&pools, Arc::clone(&clock) as _);
        let markets = MarketsPorts::wire(&pools, Arc::clone(&clock) as _, &news);
        let draft_key = HmacKey::parse(&keys.draft_key).unwrap();
        let capital = CapitalPorts::wire(
            &pools,
            &valkey_client,
            Arc::clone(&clock) as _,
            &markets,
            draft_key,
        )
        .unwrap();
        let budgets = BudgetsPorts::wire(&pools, Arc::clone(&clock) as _, &capital, &settings);
        let goals = GoalsPorts::wire(&pools, Arc::clone(&clock) as _, &capital, &settings);
        let dependencies = Dependencies {
            verifier: tokens,
            identity,
            capital,
            billing,
            budgets,
            goals,
            settings,
            markets,
            valkey: Some(valkey_client),
            ..Dependencies::offline().unwrap()
        };
        let served = build_app(dependencies).unwrap();
        Self {
            client: TestClient::new(served.http()),
            served,
            mailer,
            now,
            postgres,
            _valkey: valkey,
        }
    }

    /// Signs `email` up with a code sent to it: the access token it answers.
    pub async fn sign_in(&self, email: &str) -> String {
        let session = self.sign_in_whole(email).await;
        session["accessToken"].as_str().unwrap().to_owned()
    }

    /// The same, answering all that the sign-in does, its refresh token included.
    pub async fn sign_in_whole(&self, email: &str) -> Value {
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
        signed_in.json()["data"].take()
    }

    pub async fn send(
        &self,
        method: &str,
        path: &str,
        token: &str,
        body: Option<Value>,
    ) -> TestResponse {
        signed_in(&self.client, method, path, token, body).await
    }

    /// The data of the 201 that `body`, sent to `path`, is answered.
    pub async fn post(&self, token: &str, path: &str, body: Value) -> Value {
        let response = self.send("POST", path, token, Some(body)).await;
        assert_eq!(response.status, 201, "{}", response.json());
        response.json()["data"].take()
    }

    /// `body` as the app sends it the first time, under a new id by its clock.
    #[allow(dead_code)] // each test file compiles its own copy, and not every one calls it
    pub fn identified(&self, body: Value) -> Value {
        identified(body, self.now)
    }

    /// The data of the 201 that a record made from `body` under a new id is answered.
    #[allow(dead_code)] // each test file compiles its own copy, and not every one calls it
    pub async fn record(&self, token: &str, path: &str, body: Value) -> Value {
        self.post(token, path, self.identified(body)).await
    }

    /// The data of the 200 that a read of `path` is answered.
    #[allow(dead_code)] // each test file compiles its own copy, and not every one calls it
    pub async fn get(&self, token: &str, path: &str) -> Value {
        let response = self.send("GET", path, token, None).await;
        assert_eq!(response.status, 200, "{}", response.json());
        response.json()["data"].take()
    }
}

/// `body` under a new id made at `now`, unless it holds one.
#[allow(dead_code)] // each test file compiles its own copy, and not every one calls it
pub fn identified(mut body: Value, now: OffsetDateTime) -> Value {
    let fields = body.as_object_mut().unwrap();
    fields
        .entry("id")
        .or_insert_with(|| json!(uuid_at(now).to_string()));
    body
}

/// What `method` on `path`, under `/api/v1`, answers to the bearer of `token`.
pub async fn signed_in(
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
pub fn assert_error(response: &TestResponse, status: u16, code: &str) {
    assert_eq!(
        (response.status, response.error_code().as_deref()),
        (status, Some(code)),
        "{}",
        response.json()
    );
}
