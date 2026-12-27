//! The identity routes (BAR-14 spec §3.11; BAR-95 plan R2, R5; BAR-97 spec §3.19), over identity's
//! use cases on its fakes: each answers its shape in camelCase, each of its codes at its status, a
//! body that breaks a domain type's rule as a field of `VALIDATION_FAILED`, and its operation lists
//! its codes.

use std::sync::Arc;
use std::time::Duration;

use barras_identity::application::{RequestDeletionInput, SetAccountDetailsInput};
use barras_identity::domain::deletion::DeletionTiming;
use barras_identity::domain::device_name::DeviceName;
use barras_identity::domain::email_address::EmailAddress;
use barras_identity::domain::passkey::PasskeyId;
use barras_identity::domain::provider::Provider;
use barras_identity::domain::provider_identity::ProviderIdentity;
use barras_identity::domain::rotation::GRACE;
use barras_identity::domain::sign_in::SignedIn;
use barras_identity::testing::{FakeIssuer, Fakes, Limit, PEER, credential};
use barras_kernel::{
    Clock, Entitlements, FixedTokens, PersonName, PhoneNumber, Plan, Principal, Role, SessionId,
    UserId,
};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};
use time::OffsetDateTime;
use utoipa::openapi::OpenApi;
use utoipa::openapi::path::{HttpMethod, Operation};

use super::support::{assert_error, fixture_metrics};
use crate::testing::{TestClient, TestRequest, TestResponse};
use crate::{HttpApp, IdentityUseCases, identity_routes, metadata_problems};

/// The one token the verifier accepts, which belongs to the user that `Fixture::signed_in` makes.
const TOKEN: &str = "token-of-the-fixture";

const ADDRESS: &str = "ana@example.com";

/// The instant of the fakes' clock, as the routes write it.
const EPOCH: &str = "1970-01-01T00:00:00.000Z";

const REGISTRATION_OPTIONS: &str = "/api/v1/auth/passkeys/registration/options";
const REGISTRATION: &str = "/api/v1/auth/passkeys/registration";
const SIGN_IN_OPTIONS: &str = "/api/v1/auth/passkeys/sign-in/options";
const PASSKEY_SIGN_IN: &str = "/api/v1/auth/passkeys/sign-in";
const CONSENTS: &str = "/api/v1/me/consents";
const SESSIONS: &str = "/api/v1/me/sessions";
/// The route of one session, as the document names it.
const SESSION: &str = "/api/v1/me/sessions/{sessionId}";
const END_OTHERS: &str = "/api/v1/me/sessions/end-others";
const PASSKEYS: &str = "/api/v1/me/passkeys";
/// The route of one passkey, as the document names it.
const PASSKEY: &str = "/api/v1/me/passkeys/{passkeyId}";
const DELETION: &str = "/api/v1/me/deletion";

/// Every route that signs a person in.
const SIGN_INS: [&str; 4] = [
    "/api/v1/auth/email/verify",
    "/api/v1/auth/apple",
    "/api/v1/auth/google",
    PASSKEY_SIGN_IN,
];

/// The app of the identity routes over the fakes, and the fakes, which a test steers.
struct Fixture {
    fakes: Fakes,
    app: HttpApp,
    client: TestClient,
}

impl Fixture {
    fn new() -> Self {
        Self::with_tokens(Fakes::default(), FixedTokens::new())
    }

    /// A fixture whose `TOKEN` belongs to a user who has signed in, and what the sign-in gave. The
    /// token names no time of sign-in, so it registers no passkey.
    async fn signed_in() -> (Self, SignedIn) {
        Self::signed_in_with(Fakes::default(), |_| None).await
    }

    /// The same, with a token whose session started at the clock's time: recent enough to register
    /// a passkey.
    async fn signed_in_now() -> (Self, SignedIn) {
        Self::signed_in_with(Fakes::default(), Some).await
    }

    /// The same over `fakes`, as a test has prepared them.
    async fn signed_in_with(
        fakes: Fakes,
        signed_in_at: fn(OffsetDateTime) -> Option<OffsetDateTime>,
    ) -> (Self, SignedIn) {
        let signed_in = fakes.sign_in(&address()).await.unwrap();
        let principal = Principal {
            user_id: signed_in.user.id,
            session_id: FakeIssuer::asker(&signed_in.access_token).session,
            role: Role::Trader,
            entitlements: Entitlements::lite(),
            expires_at: fakes.clock.now() + time::Duration::minutes(15),
            signed_in_at: signed_in_at(fakes.clock.now()),
        };
        let fixture = Self::with_tokens(fakes, FixedTokens::new().with(TOKEN, principal));
        (fixture, signed_in)
    }

    fn with_tokens(fakes: Fakes, tokens: FixedTokens) -> Self {
        let clock: Arc<dyn Clock> = fakes.clock.clone();
        let app = HttpApp::builder(fixture_metrics())
            .routes(identity_routes(use_cases(&fakes)))
            .authentication(Arc::new(tokens), clock)
            .build()
            .unwrap();
        let client = TestClient::new(&app);
        Self { fakes, app, client }
    }

    async fn post(&self, path: &str, body: Value) -> TestResponse {
        self.client
            .send(TestRequest::new("POST", path).json(&body))
            .await
    }

    async fn post_signed_in(&self, path: &str, body: Value) -> TestResponse {
        self.client
            .send(
                TestRequest::new("POST", path)
                    .header("authorization", &format!("Bearer {TOKEN}"))
                    .json(&body),
            )
            .await
    }

    /// A POST with no body, as the options routes take.
    async fn post_nothing(&self, path: &str) -> TestResponse {
        self.client.send(TestRequest::new("POST", path)).await
    }

    async fn post_nothing_signed_in(&self, path: &str) -> TestResponse {
        self.client
            .send(
                TestRequest::new("POST", path).header("authorization", &format!("Bearer {TOKEN}")),
            )
            .await
    }

    /// The id of a ceremony started at `path`, signed in or not as the route asks.
    async fn ceremony_started(&self, path: &str) -> String {
        let started = if path == REGISTRATION_OPTIONS {
            self.post_nothing_signed_in(path).await
        } else {
            self.post_nothing(path).await
        };
        assert_eq!(started.status, 200, "{path}");
        started.json()["data"]["ceremonyId"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    async fn get_signed_in(&self, path: &str) -> TestResponse {
        self.client
            .send(TestRequest::new("GET", path).header("authorization", &format!("Bearer {TOKEN}")))
            .await
    }

    async fn delete_signed_in(&self, path: &str) -> TestResponse {
        self.client
            .send(
                TestRequest::new("DELETE", path)
                    .header("authorization", &format!("Bearer {TOKEN}")),
            )
            .await
    }

    /// Closes the session `id` names, as the user of `TOKEN`.
    async fn close_session(&self, id: &str) -> TestResponse {
        self.delete_signed_in(&format!("{SESSIONS}/{id}")).await
    }

    /// Removes the passkey `id` names, as the user of `TOKEN`.
    async fn remove_passkey(&self, id: &str) -> TestResponse {
        self.delete_signed_in(&format!("{PASSKEYS}/{id}")).await
    }

    /// The passkeys listed to the user of `TOKEN`, in their order.
    async fn passkeys(&self) -> Vec<Value> {
        let response = self.get_signed_in(PASSKEYS).await;
        assert_eq!(response.status, 200);
        let data = response.json()["data"].clone();
        data["passkeys"].as_array().unwrap().clone()
    }

    /// The ids of those passkeys.
    async fn passkey_ids(&self) -> Vec<String> {
        let passkeys = self.passkeys().await;
        let ids = passkeys.iter().map(|passkey| passkey["id"].as_str());
        ids.map(|id| id.unwrap().to_owned()).collect()
    }

    /// The ids of the sessions listed to the user of `TOKEN`, in their order, and whether each is
    /// the current one.
    async fn listed(&self) -> Vec<(String, bool)> {
        let response = self.get_signed_in(SESSIONS).await;
        assert_eq!(response.status, 200);
        let listed = &response.json()["data"]["sessions"];
        let sessions = listed.as_array().unwrap().iter();
        sessions
            .map(|session| {
                let id = session["id"].as_str().unwrap().to_owned();
                (id, session["current"].as_bool().unwrap())
            })
            .collect()
    }

    /// Asks for a code for `ADDRESS` through the use case, and answers the code mailed.
    async fn mailed_code(&self) -> String {
        self.fakes
            .request_email_code()
            .execute(barras_identity::application::RequestEmailCodeInput {
                email: address(),
                consent: self.fakes.consent(),
                peer: PEER,
            })
            .await
            .unwrap();
        let code = self.fakes.mailer.code_sent_to(&address()).unwrap();
        code.as_str().to_owned()
    }

    fn now(&self) -> OffsetDateTime {
        self.fakes.clock.now()
    }

    /// A nonce issued through the use case, as the app would hold it.
    async fn issued_nonce(&self) -> String {
        let issued = self.fakes.issue_nonce().execute(PEER).await.unwrap();
        issued.nonce.as_str().to_owned()
    }

    /// Signs in at `path` with an ID token the verifier vouches for as it is told, a nonce issued
    /// for it, and `consent`.
    async fn sign_in_with(&self, path: &str, consent: &str) -> TestResponse {
        let nonce = self.issued_nonce().await;
        self.post(
            path,
            json!({ "idToken": "eyJ.eyJ.sig", "nonce": nonce, "consentVersion": consent }),
        )
        .await
    }

    /// A body that the sign-in at `path` accepts, with no `deviceName`, for the user of
    /// `signed_in`, who holds the passkey of `credential(1)`.
    async fn accepted_sign_in(&self, path: &str, user: UserId) -> Value {
        let provider = match path {
            "/api/v1/auth/email/verify" => {
                return json!({ "email": ADDRESS, "code": self.mailed_code().await });
            }
            PASSKEY_SIGN_IN => {
                return sign_in_body(&self.ceremony_started(SIGN_IN_OPTIONS).await, 1, user);
            }
            "/api/v1/auth/apple" => Provider::Apple,
            _ => Provider::Google,
        };
        self.fakes.verifier.vouch_for(ana_on(provider, true));
        let nonce = self.issued_nonce().await;
        json!({ "idToken": "eyJ.eyJ.sig", "nonce": nonce, "consentVersion": "v1" })
    }
}

fn use_cases(fakes: &Fakes) -> IdentityUseCases {
    IdentityUseCases {
        get_consent: fakes.get_consent(),
        request_email_code: fakes.request_email_code(),
        verify_email_code: fakes.verify_email_code(),
        refresh_session: fakes.refresh_session(),
        sign_out: fakes.sign_out(),
        get_me: fakes.get_me(),
        issue_nonce: fakes.issue_nonce(),
        sign_in_with_provider: fakes.sign_in_with_provider(),
        accept_consent: fakes.accept_consent(),
        list_consents: fakes.list_consents(),
        start_passkey_registration: fakes.start_passkey_registration(),
        register_passkey: fakes.register_passkey(),
        start_passkey_sign_in: fakes.start_passkey_sign_in(),
        sign_in_with_passkey: fakes.sign_in_with_passkey(),
        list_sessions: fakes.list_sessions(),
        close_session: fakes.close_session(),
        close_other_sessions: fakes.close_other_sessions(),
        list_passkeys: fakes.list_passkeys(),
        remove_passkey: fakes.remove_passkey(),
        request_deletion: fakes.request_deletion(),
        cancel_deletion: fakes.cancel_deletion(),
    }
}

fn address() -> EmailAddress {
    EmailAddress::parse(ADDRESS).unwrap()
}

/// A code that is not `code`.
fn other_than(code: &str) -> &'static str {
    if code == "123456" { "654321" } else { "123456" }
}

fn assert_fields(response: &TestResponse, fields: &Value) {
    assert_error(response, 422, "VALIDATION_FAILED");
    assert_eq!(response.json()["error"]["fields"], *fields);
}

/// Ana as `provider` vouches for her, under `ADDRESS`, verified or not.
fn ana_on(provider: Provider, email_verified: bool) -> ProviderIdentity {
    ProviderIdentity {
        provider,
        subject: "000123.ana".to_owned(),
        email: Some(ADDRESS.to_owned()),
        email_verified,
        hosted_domain: Some("example.com".to_owned()),
    }
}

/// The `Me` of the user `signed_in` gave, as the routes write it.
fn me_of(signed_in: &SignedIn, consent: &str, consent_current: bool) -> Value {
    json!({
        "id": signed_in.user.id.to_string(),
        "email": ADDRESS,
        "role": "trader",
        "plan": "LITE",
        "planExpiresAt": null,
        "consentVersion": consent,
        "consentCurrent": consent_current,
        "createdAt": EPOCH,
        "name": null,
        "phone": null,
        "deletionDueAt": null,
    })
}

#[tokio::test]
async fn the_consent_answers_its_version_text_and_time() {
    let fixture = Fixture::new();

    let response = fixture.client.get("/api/v1/consent").await;

    assert_eq!(response.status, 200);
    assert_eq!(
        response.json()["data"],
        json!({ "version": "v1", "text": "El consentimiento v1.", "publishedAt": EPOCH })
    );
}

#[tokio::test]
async fn the_consent_answers_503_while_the_catalog_is_down() {
    let fixture = Fixture::new();
    fixture.fakes.catalog.outage.set(true);

    let response = fixture.client.get("/api/v1/consent").await;

    assert_error(&response, 503, "IDENTITY_UNAVAILABLE");
}

#[tokio::test]
async fn a_code_request_answers_null_and_mails_a_code() {
    let fixture = Fixture::new();

    let response = fixture
        .post(
            "/api/v1/auth/email/code",
            json!({ "email": ADDRESS, "consentVersion": "v1" }),
        )
        .await;

    assert_eq!(response.status, 200);
    assert_eq!(response.json()["data"], Value::Null);
    assert!(fixture.fakes.mailer.code_sent_to(&address()).is_some());
}

#[tokio::test]
async fn a_code_request_under_an_old_consent_answers_409() {
    let fixture = Fixture::new();
    fixture.fakes.catalog.publish("v2", fixture.now());

    let response = fixture
        .post(
            "/api/v1/auth/email/code",
            json!({ "email": ADDRESS, "consentVersion": "v1" }),
        )
        .await;

    assert_error(&response, 409, "CONSENT_OUTDATED");
    assert!(fixture.fakes.mailer.sent().is_empty());
}

#[tokio::test]
async fn every_field_a_domain_type_refuses_is_a_field_of_the_422() {
    let fixture = Fixture::new();

    let response = fixture
        .post(
            "/api/v1/auth/email/code",
            json!({ "email": "ana.example.com", "consentVersion": "V 1" }),
        )
        .await;

    assert_fields(
        &response,
        &json!({ "consentVersion": ["is not valid"], "email": ["is not valid"] }),
    );
    assert!(fixture.fakes.mailer.sent().is_empty());
}

#[tokio::test]
async fn a_code_request_over_the_limit_answers_429_with_retry_after() {
    let fixture = Fixture::new();
    fixture
        .fakes
        .limits
        .refuse(Limit::CodeRequestsFrom(PEER), Duration::from_secs(42));

    let response = fixture
        .post(
            "/api/v1/auth/email/code",
            json!({ "email": ADDRESS, "consentVersion": "v1" }),
        )
        .await;

    assert_error(&response, 429, "RATE_LIMITED");
    assert_eq!(response.header("retry-after"), Some("42"));
}

#[tokio::test]
async fn a_code_request_answers_503_while_the_limits_cannot_be_checked() {
    let fixture = Fixture::new();
    fixture.fakes.limits.outage.set(true);

    let response = fixture
        .post(
            "/api/v1/auth/email/code",
            json!({ "email": ADDRESS, "consentVersion": "v1" }),
        )
        .await;

    assert_error(&response, 503, "SIGN_IN_UNAVAILABLE");
}

#[tokio::test]
async fn the_code_mailed_signs_a_new_user_up() {
    let fixture = Fixture::new();
    let code = fixture.mailed_code().await;

    let response = fixture
        .post(
            "/api/v1/auth/email/verify",
            json!({ "email": ADDRESS, "code": code }),
        )
        .await;

    assert_eq!(response.status, 200);
    let data = response.json()["data"].clone();
    let user_id = data["user"]["id"].as_str().unwrap().to_owned();
    assert!(
        data["accessToken"]
            .as_str()
            .unwrap()
            .starts_with(&format!("{user_id}/trader/LITE/"))
    );
    assert_eq!(data["accessTokenExpiresAt"], "1970-01-01T00:15:00.000Z");
    assert_eq!(data["refreshToken"].as_str().unwrap().len(), 43);
    assert_eq!(data["newUser"], true);
    let me = fixture.fakes.get_me();
    let account = me
        .execute(barras_kernel::UserId::parse(&user_id).unwrap())
        .await
        .unwrap();
    assert_eq!(account.email, address());
    assert_eq!(
        data["user"],
        json!({
            "id": user_id,
            "email": ADDRESS,
            "role": "trader",
            "plan": "LITE",
            "planExpiresAt": null,
            "consentVersion": "v1",
            "consentCurrent": true,
            "createdAt": EPOCH,
            "name": null,
            "phone": null,
            "deletionDueAt": null,
        })
    );
}

#[tokio::test]
async fn me_shows_the_plan_until_its_end_and_lite_from_then_on() {
    let (fixture, signed_in) = Fixture::signed_in().await;
    let end = fixture.fakes.clock.now() + time::Duration::minutes(1);
    let pro = Entitlements::new(Plan::Pro, Some(end));
    fixture.fakes.plans.put(signed_in.user.id, pro);

    let before = fixture.get_signed_in("/api/v1/me").await.json();
    fixture.fakes.clock.set(end);
    let after = fixture.get_signed_in("/api/v1/me").await.json();

    assert_eq!(before["data"]["plan"], "PRO");
    assert_eq!(before["data"]["planExpiresAt"], "1970-01-01T00:01:00.000Z");
    assert_eq!(after["data"]["plan"], "LITE");
    assert_eq!(after["data"]["planExpiresAt"], Value::Null);
}

#[tokio::test]
async fn a_wrong_code_answers_401_with_the_bearer_challenge() {
    let fixture = Fixture::new();
    let code = fixture.mailed_code().await;

    let response = fixture
        .post(
            "/api/v1/auth/email/verify",
            json!({ "email": ADDRESS, "code": other_than(&code) }),
        )
        .await;

    assert_error(&response, 401, "CODE_INVALID");
    assert_eq!(response.header("www-authenticate"), Some("Bearer"));
}

#[tokio::test]
async fn a_code_never_sent_answers_401_code_expired() {
    let fixture = Fixture::new();

    let response = fixture
        .post(
            "/api/v1/auth/email/verify",
            json!({ "email": ADDRESS, "code": "123456" }),
        )
        .await;

    assert_error(&response, 401, "CODE_EXPIRED");
}

#[tokio::test]
async fn a_code_that_is_not_six_digits_is_a_field_of_the_422() {
    let fixture = Fixture::new();

    let response = fixture
        .post(
            "/api/v1/auth/email/verify",
            json!({ "email": ADDRESS, "code": "12345" }),
        )
        .await;

    assert_fields(&response, &json!({ "code": ["is not valid"] }));
}

#[tokio::test]
async fn a_code_signed_under_an_old_consent_answers_409() {
    let fixture = Fixture::new();
    let code = fixture.mailed_code().await;
    fixture.fakes.catalog.publish("v2", fixture.now());

    let response = fixture
        .post(
            "/api/v1/auth/email/verify",
            json!({ "email": ADDRESS, "code": code }),
        )
        .await;

    assert_error(&response, 409, "CONSENT_OUTDATED");
}

#[tokio::test]
async fn a_verify_over_the_limit_answers_429_with_retry_after() {
    let fixture = Fixture::new();
    let code = fixture.mailed_code().await;
    fixture
        .fakes
        .limits
        .refuse(Limit::VerifiesFrom(PEER), Duration::from_secs(9));

    let response = fixture
        .post(
            "/api/v1/auth/email/verify",
            json!({ "email": ADDRESS, "code": code }),
        )
        .await;

    assert_error(&response, 429, "RATE_LIMITED");
    assert_eq!(response.header("retry-after"), Some("9"));
}

#[tokio::test]
async fn a_verify_answers_503_while_the_challenges_are_down() {
    let fixture = Fixture::new();
    let code = fixture.mailed_code().await;
    fixture.fakes.challenges.outage.set(true);

    let response = fixture
        .post(
            "/api/v1/auth/email/verify",
            json!({ "email": ADDRESS, "code": code }),
        )
        .await;

    assert_error(&response, 503, "SIGN_IN_UNAVAILABLE");
}

#[tokio::test]
async fn a_verify_answers_503_while_the_accounts_are_down() {
    let fixture = Fixture::new();
    let code = fixture.mailed_code().await;
    fixture.fakes.database.outage.set(true);

    let response = fixture
        .post(
            "/api/v1/auth/email/verify",
            json!({ "email": ADDRESS, "code": code }),
        )
        .await;

    assert_error(&response, 503, "IDENTITY_UNAVAILABLE");
}

#[tokio::test]
async fn a_refresh_rotates_the_token_and_the_old_one_past_its_grace_ends_the_session() {
    let (fixture, signed_in) = Fixture::signed_in().await;
    let old = signed_in.refresh_token.as_str();

    let response = fixture
        .post("/api/v1/auth/refresh", json!({ "refreshToken": old }))
        .await;

    assert_eq!(response.status, 200);
    let data = response.json()["data"].clone();
    assert_eq!(data["newUser"], false);
    assert_ne!(data["refreshToken"], old);
    assert_eq!(data["user"], me_of(&signed_in, "v1", true));
    fixture
        .fakes
        .clock
        .advance(GRACE + time::Duration::seconds(1));
    let reused = fixture
        .post("/api/v1/auth/refresh", json!({ "refreshToken": old }))
        .await;
    assert_error(&reused, 401, "SESSION_ENDED");
    assert_eq!(reused.header("www-authenticate"), Some("Bearer"));
}

#[tokio::test]
async fn a_refresh_token_of_the_wrong_shape_is_a_field_of_the_422() {
    let fixture = Fixture::new();

    let response = fixture
        .post("/api/v1/auth/refresh", json!({ "refreshToken": "short" }))
        .await;

    assert_fields(&response, &json!({ "refreshToken": ["is not valid"] }));
}

#[tokio::test]
async fn a_refresh_answers_503_while_the_sessions_are_down() {
    let (fixture, signed_in) = Fixture::signed_in().await;
    fixture.fakes.database.outage.set(true);

    let response = fixture
        .post(
            "/api/v1/auth/refresh",
            json!({ "refreshToken": signed_in.refresh_token.as_str() }),
        )
        .await;

    assert_error(&response, 503, "IDENTITY_UNAVAILABLE");
}

#[tokio::test]
async fn a_sign_out_answers_null_and_ends_the_session() {
    let (fixture, signed_in) = Fixture::signed_in().await;
    let token = signed_in.refresh_token.as_str();

    let response = fixture
        .post("/api/v1/auth/sign-out", json!({ "refreshToken": token }))
        .await;

    assert_eq!(response.status, 200);
    assert_eq!(response.json()["data"], Value::Null);
    let refreshed = fixture
        .post("/api/v1/auth/refresh", json!({ "refreshToken": token }))
        .await;
    assert_error(&refreshed, 401, "SESSION_ENDED");
}

#[tokio::test]
async fn a_sign_out_with_a_token_no_session_holds_answers_null() {
    let fixture = Fixture::new();

    let response = fixture
        .post(
            "/api/v1/auth/sign-out",
            json!({ "refreshToken": "A".repeat(43) }),
        )
        .await;

    assert_eq!(response.status, 200);
    assert_eq!(response.json()["data"], Value::Null);
}

#[tokio::test]
async fn a_sign_out_refuses_a_token_of_the_wrong_shape() {
    let fixture = Fixture::new();

    let response = fixture
        .post("/api/v1/auth/sign-out", json!({ "refreshToken": "A=" }))
        .await;

    assert_fields(&response, &json!({ "refreshToken": ["is not valid"] }));
}

#[tokio::test]
async fn a_sign_out_answers_503_while_the_sessions_are_down() {
    let fixture = Fixture::new();
    fixture.fakes.database.outage.set(true);

    let response = fixture
        .post(
            "/api/v1/auth/sign-out",
            json!({ "refreshToken": "A".repeat(43) }),
        )
        .await;

    assert_error(&response, 503, "IDENTITY_UNAVAILABLE");
}

#[tokio::test]
async fn me_answers_the_signed_in_user() {
    let (fixture, signed_in) = Fixture::signed_in().await;

    let response = fixture.get_signed_in("/api/v1/me").await;

    assert_eq!(response.status, 200);
    assert_eq!(response.json()["data"], me_of(&signed_in, "v1", true));
}

#[tokio::test]
async fn me_answers_the_name_and_the_phone_number_once_they_are_set() {
    let (fixture, signed_in) = Fixture::signed_in().await;
    fixture
        .fakes
        .set_account_details()
        .execute(SetAccountDetailsInput {
            user: signed_in.user.id,
            name: PersonName::parse("Ana María").unwrap(),
            phone: Some(PhoneNumber::parse("+573001234567").unwrap()),
        })
        .await
        .unwrap();

    let response = fixture.get_signed_in("/api/v1/me").await;

    assert_eq!(response.status, 200);
    let mut expected = me_of(&signed_in, "v1", true);
    expected["name"] = json!("Ana María");
    expected["phone"] = json!("+573001234567");
    assert_eq!(response.json()["data"], expected);
}

#[tokio::test]
async fn me_without_a_token_answers_401() {
    let fixture = Fixture::new();

    let response = fixture.client.get("/api/v1/me").await;

    assert_error(&response, 401, "UNAUTHENTICATED");
    assert_eq!(response.header("www-authenticate"), Some("Bearer"));
}

#[tokio::test]
async fn me_of_a_person_who_is_gone_answers_401_and_sends_them_to_sign_in() {
    let fakes = Fakes::default();
    let gone = Principal {
        user_id: UserId::generate(),
        session_id: SessionId::generate(),
        role: Role::Trader,
        entitlements: Entitlements::lite(),
        expires_at: fakes.clock.now() + time::Duration::minutes(15),
        signed_in_at: None,
    };
    let fixture = Fixture::with_tokens(fakes, FixedTokens::new().with(TOKEN, gone));

    let response = fixture.get_signed_in("/api/v1/me").await;

    assert_error(&response, 401, "SESSION_ENDED");
    assert_eq!(response.header("www-authenticate"), Some("Bearer"));
}

#[tokio::test]
async fn me_answers_503_while_the_accounts_are_down() {
    let (fixture, _) = Fixture::signed_in().await;
    fixture.fakes.database.outage.set(true);

    let response = fixture.get_signed_in("/api/v1/me").await;

    assert_error(&response, 503, "IDENTITY_UNAVAILABLE");
}

#[tokio::test]
async fn accepting_the_current_consent_makes_it_current() {
    let (fixture, signed_in) = Fixture::signed_in().await;
    fixture.fakes.catalog.publish("v2", fixture.now());
    let before = fixture.get_signed_in("/api/v1/me").await;

    let response = fixture
        .post_signed_in("/api/v1/me/consent", json!({ "consentVersion": "v2" }))
        .await;

    assert_eq!(
        before.json()["data"],
        me_of(&signed_in, "v1", false),
        "a new version leaves the user's behind"
    );
    assert_eq!(response.status, 200);
    assert_eq!(response.json()["data"], me_of(&signed_in, "v2", true));
}

#[tokio::test]
async fn accepting_an_old_consent_answers_409() {
    let (fixture, _) = Fixture::signed_in().await;
    fixture.fakes.catalog.publish("v2", fixture.now());

    let response = fixture
        .post_signed_in("/api/v1/me/consent", json!({ "consentVersion": "v1" }))
        .await;

    assert_error(&response, 409, "CONSENT_OUTDATED");
}

#[tokio::test]
async fn accepting_a_version_of_the_wrong_shape_is_a_field_of_the_422() {
    let (fixture, _) = Fixture::signed_in().await;

    let response = fixture
        .post_signed_in("/api/v1/me/consent", json!({ "consentVersion": "" }))
        .await;

    assert_fields(&response, &json!({ "consentVersion": ["is not valid"] }));
}

#[tokio::test]
async fn the_consents_answer_the_text_of_each_the_last_accepted_first_and_which_is_current() {
    let (fixture, _) = Fixture::signed_in().await;
    fixture.fakes.clock.advance(time::Duration::MINUTE);
    fixture.fakes.catalog.publish("v2", fixture.now());
    let first = |current| {
        json!({
            "version": "v1",
            "text": "El consentimiento v1.",
            "acceptedAt": EPOCH,
            "current": current,
        })
    };

    let behind = fixture.get_signed_in(CONSENTS).await;
    let accepted = fixture
        .post_signed_in("/api/v1/me/consent", json!({ "consentVersion": "v2" }))
        .await;
    let response = fixture.get_signed_in(CONSENTS).await;

    assert_eq!(behind.status, 200);
    assert_eq!(
        behind.json()["data"],
        json!({ "consents": [first(false)] }),
        "a newer version published leaves none current"
    );
    assert_eq!(accepted.status, 200);
    assert_eq!(response.status, 200);
    assert_eq!(
        response.json()["data"],
        json!({ "consents": [
            {
                "version": "v2",
                "text": "El consentimiento v2.",
                "acceptedAt": "1970-01-01T00:01:00.000Z",
                "current": true,
            },
            first(false),
        ] })
    );
}

#[tokio::test]
async fn the_consents_answer_503_while_the_accounts_are_down() {
    let (fixture, _) = Fixture::signed_in().await;
    fixture.fakes.database.outage.set(true);

    let response = fixture.get_signed_in(CONSENTS).await;

    assert_error(&response, 503, "IDENTITY_UNAVAILABLE");
}

#[tokio::test]
async fn the_sessions_answer_the_last_used_first_and_which_one_asks() {
    let (fixture, signed_in) = Fixture::signed_in().await;
    let asker = FakeIssuer::asker(&signed_in.access_token);
    fixture.fakes.clock.advance(time::Duration::MINUTE);
    let mut body = fixture.accepted_sign_in(SIGN_INS[0], asker.user).await;
    body["deviceName"] = json!("Pixel 9 Pro");
    assert_eq!(fixture.post(SIGN_INS[0], body).await.status, 200);
    let listed = fixture.fakes.list_sessions().execute(asker).await.unwrap();
    let pixel = listed[0].session.id;
    fixture.fakes.clock.advance(time::Duration::MINUTE);
    let refresh_token = signed_in.refresh_token.as_str();
    let refreshed = fixture
        .post(
            "/api/v1/auth/refresh",
            json!({ "refreshToken": refresh_token }),
        )
        .await;
    assert_eq!(refreshed.status, 200);

    let response = fixture.get_signed_in(SESSIONS).await;

    assert_eq!(response.status, 200);
    assert_eq!(
        response.json()["data"],
        json!({ "sessions": [
            {
                "id": asker.session.to_string(),
                "deviceName": null,
                "createdAt": EPOCH,
                "lastUsedAt": "1970-01-01T00:02:00.000Z",
                "current": true,
            },
            {
                "id": pixel.to_string(),
                "deviceName": "Pixel 9 Pro",
                "createdAt": "1970-01-01T00:01:00.000Z",
                "lastUsedAt": "1970-01-01T00:01:00.000Z",
                "current": false,
            },
        ] })
    );
}

#[tokio::test]
async fn closing_another_session_answers_null_and_leaves_the_one_that_asks() {
    let (fixture, signed_in) = Fixture::signed_in().await;
    let asker = FakeIssuer::asker(&signed_in.access_token);
    let other = fixture.fakes.asker(ADDRESS).await;

    let response = fixture.close_session(&other.session.to_string()).await;

    assert_eq!(response.status, 200);
    assert_eq!(response.json()["data"], Value::Null);
    assert_eq!(fixture.listed().await, [(asker.session.to_string(), true)]);
}

/// The access token outlives its session by at most its own 15 minutes, and reads until then
/// (ADR-0047).
#[tokio::test]
async fn a_session_closes_itself_and_its_access_token_still_reads_the_list() {
    let (fixture, signed_in) = Fixture::signed_in().await;
    let asker = FakeIssuer::asker(&signed_in.access_token);
    let other = fixture.fakes.asker(ADDRESS).await;

    let response = fixture.close_session(&asker.session.to_string()).await;

    assert_eq!(response.status, 200);
    assert_eq!(fixture.listed().await, [(other.session.to_string(), false)]);
}

#[tokio::test]
async fn closing_a_session_that_is_not_a_live_one_of_the_user_s_answers_404() {
    let (fixture, _) = Fixture::signed_in().await;
    let closed = fixture.fakes.asker(ADDRESS).await.session;
    let of_another = fixture.fakes.asker("eva@example.com").await.session;
    assert_eq!(fixture.close_session(&closed.to_string()).await.status, 200);

    for id in [closed, of_another, SessionId::generate()] {
        let response = fixture.close_session(&id.to_string()).await;

        assert_error(&response, 404, "SESSION_NOT_FOUND");
    }
}

#[tokio::test]
async fn closing_a_session_whose_id_is_not_a_canonical_uuid_answers_404_route_not_found() {
    let (fixture, _) = Fixture::signed_in().await;
    let other = fixture.fakes.asker(ADDRESS).await.session.to_string();

    for id in [other.to_uppercase(), other.replace('-', ""), "x".to_owned()] {
        let response = fixture.close_session(&id).await;

        assert_error(&response, 404, "ROUTE_NOT_FOUND");
    }
    assert_eq!(fixture.listed().await.len(), 2);
}

#[tokio::test]
async fn ending_the_others_answers_how_many_it_closed_and_leaves_the_one_that_asks() {
    let (fixture, signed_in) = Fixture::signed_in().await;
    let asker = FakeIssuer::asker(&signed_in.access_token);
    for address in [ADDRESS, ADDRESS, "eva@example.com"] {
        fixture.fakes.asker(address).await;
    }

    let first = fixture.post_nothing_signed_in(END_OTHERS).await;
    let again = fixture.post_nothing_signed_in(END_OTHERS).await;

    assert_eq!(first.status, 200);
    assert_eq!(first.json()["data"], json!({ "ended": 2 }));
    assert_eq!(again.json()["data"], json!({ "ended": 0 }));
    assert_eq!(fixture.listed().await, [(asker.session.to_string(), true)]);
}

/// The session that asks is judged first: one that has ended learns nothing of the others.
#[tokio::test]
async fn an_ended_session_closes_none_and_answers_401_with_the_bearer_challenge() {
    let (fixture, signed_in) = Fixture::signed_in().await;
    let asker = FakeIssuer::asker(&signed_in.access_token);
    let other = fixture.fakes.asker(ADDRESS).await;
    fixture
        .fakes
        .close_session()
        .execute(other, asker.session)
        .await
        .unwrap();

    for response in [
        fixture.close_session(&other.session.to_string()).await,
        fixture
            .close_session(&SessionId::generate().to_string())
            .await,
        fixture.post_nothing_signed_in(END_OTHERS).await,
    ] {
        assert_error(&response, 401, "SESSION_ENDED");
        assert_eq!(response.header("www-authenticate"), Some("Bearer"));
    }
    assert_eq!(fixture.listed().await, [(other.session.to_string(), false)]);
}

#[tokio::test]
async fn the_routes_of_the_sessions_answer_503_while_the_sessions_are_down() {
    let (fixture, signed_in) = Fixture::signed_in().await;
    let asker = FakeIssuer::asker(&signed_in.access_token);
    fixture.fakes.database.outage.set(true);

    for response in [
        fixture.get_signed_in(SESSIONS).await,
        fixture.close_session(&asker.session.to_string()).await,
        fixture.post_nothing_signed_in(END_OTHERS).await,
    ] {
        assert_error(&response, 503, "IDENTITY_UNAVAILABLE");
    }
}

#[tokio::test]
async fn the_passkeys_answer_the_oldest_first_with_their_name_and_their_last_use() {
    let (fixture, signed_in) = Fixture::signed_in_now().await;
    let user = signed_in.user.id;
    let ceremony = fixture.ceremony_started(REGISTRATION_OPTIONS).await;
    let mut body = registration_body(&ceremony, 1);
    body["deviceName"] = json!("Pixel 9 Pro");
    let registered = fixture.post_signed_in(REGISTRATION, body).await;
    assert_eq!(registered.status, 200);
    fixture.fakes.clock.advance(time::Duration::MINUTE);
    let newer = fixture.fakes.hold_passkey(user, 2);
    fixture.fakes.clock.advance(time::Duration::MINUTE);
    let ceremony = fixture.ceremony_started(SIGN_IN_OPTIONS).await;
    let body = sign_in_body(&ceremony, 1, user);
    assert_eq!(fixture.post(PASSKEY_SIGN_IN, body).await.status, 200);

    let response = fixture.get_signed_in(PASSKEYS).await;

    assert_eq!(response.status, 200);
    assert_eq!(
        response.json()["data"],
        json!({ "passkeys": [
            {
                "id": registered.json()["data"]["id"],
                "deviceName": "Pixel 9 Pro",
                "createdAt": EPOCH,
                "lastUsedAt": "1970-01-01T00:02:00.000Z",
            },
            {
                "id": newer.to_string(),
                "deviceName": null,
                "createdAt": "1970-01-01T00:01:00.000Z",
                "lastUsedAt": null,
            },
        ] })
    );
}

/// The person's only passkey can be removed: they sign in another way (BAR-97 spec §3.5).
#[tokio::test]
async fn removing_passkeys_answers_null_down_to_the_last_and_ends_no_session() {
    let (fixture, signed_in) = Fixture::signed_in_now().await;
    let [first, last] = [1, 2].map(|byte| fixture.fakes.hold_passkey(signed_in.user.id, byte));

    let response = fixture.remove_passkey(&first.to_string()).await;

    assert_eq!(response.status, 200);
    assert_eq!(response.json()["data"], Value::Null);
    assert_eq!(fixture.passkey_ids().await, [last.to_string()]);
    assert_eq!(fixture.remove_passkey(&last.to_string()).await.status, 200);
    assert_eq!(fixture.passkeys().await, Vec::<Value>::new());
    assert_eq!(fixture.listed().await.len(), 1);
}

#[tokio::test]
async fn removing_a_passkey_the_user_does_not_hold_answers_404() {
    let (fixture, signed_in) = Fixture::signed_in_now().await;
    let removed = fixture.fakes.hold_passkey(signed_in.user.id, 1);
    let eva = fixture.fakes.asker("eva@example.com").await.user;
    let of_another = fixture.fakes.hold_passkey(eva, 2);
    let response = fixture.remove_passkey(&removed.to_string()).await;
    assert_eq!(response.status, 200);

    for id in [removed, of_another, PasskeyId::generate()] {
        let response = fixture.remove_passkey(&id.to_string()).await;

        assert_error(&response, 404, "PASSKEY_NOT_FOUND");
    }
}

#[tokio::test]
async fn removing_a_passkey_whose_id_is_not_a_canonical_uuid_answers_404_route_not_found() {
    let (fixture, signed_in) = Fixture::signed_in_now().await;
    let held = fixture.fakes.hold_passkey(signed_in.user.id, 1).to_string();

    for id in [held.to_uppercase(), held.replace('-', ""), "x".to_owned()] {
        let response = fixture.remove_passkey(&id).await;

        assert_error(&response, 404, "ROUTE_NOT_FOUND");
    }
    assert_eq!(fixture.passkey_ids().await, [held]);
}

/// The token alone refuses first, whatever the session and the passkey are (BAR-28 plan R1).
#[tokio::test]
async fn a_token_without_a_recent_sign_in_removes_no_passkey() {
    let (fixture, signed_in) = Fixture::signed_in().await;
    let held = fixture.fakes.hold_passkey(signed_in.user.id, 1).to_string();
    let asker = FakeIssuer::asker(&signed_in.access_token);

    let live = fixture.remove_passkey(&held).await;
    let closed = fixture.close_session(&asker.session.to_string()).await;
    assert_eq!(closed.status, 200);
    let ended = fixture.remove_passkey(&held).await;

    assert_error(&live, 403, "RECENT_SIGN_IN_REQUIRED");
    assert_error(&ended, 403, "RECENT_SIGN_IN_REQUIRED");
    assert_eq!(fixture.passkey_ids().await, [held]);
}

/// The session that asks is judged before the passkey: one that has ended learns nothing of it.
/// Its access token still reads the list (ADR-0047).
#[tokio::test]
async fn an_ended_session_removes_no_passkey_and_answers_401_with_the_bearer_challenge() {
    let (fixture, signed_in) = Fixture::signed_in_now().await;
    let held = fixture.fakes.hold_passkey(signed_in.user.id, 1).to_string();
    let asker = FakeIssuer::asker(&signed_in.access_token);
    let closed = fixture.close_session(&asker.session.to_string()).await;
    assert_eq!(closed.status, 200);

    for id in [held.clone(), PasskeyId::generate().to_string()] {
        let response = fixture.remove_passkey(&id).await;

        assert_error(&response, 401, "SESSION_ENDED");
        assert_eq!(response.header("www-authenticate"), Some("Bearer"));
    }
    assert_eq!(fixture.passkey_ids().await, [held]);
}

#[tokio::test]
async fn the_passkeys_are_neither_read_nor_removed_while_the_store_is_down() {
    let (fixture, signed_in) = Fixture::signed_in_now().await;
    let held = fixture.fakes.hold_passkey(signed_in.user.id, 1).to_string();
    fixture.fakes.database.outage.set(true);

    for response in [
        fixture.get_signed_in(PASSKEYS).await,
        fixture.remove_passkey(&held).await,
    ] {
        assert_error(&response, 503, "IDENTITY_UNAVAILABLE");
    }
}

/// Each timing is due at its time from the clock's, and the request ends the session that asked
/// (BAR-97 spec §3.10).
#[tokio::test]
async fn asking_for_the_deletion_answers_when_it_is_due_and_ends_the_session_that_asked() {
    for (timing, due) in [
        ("in_30_days", "1970-01-31T00:00:00.000Z"),
        ("in_24_hours", "1970-01-02T00:00:00.000Z"),
    ] {
        let (fixture, signed_in) = Fixture::signed_in_now().await;

        let response = fixture
            .post_signed_in(DELETION, json!({ "timing": timing }))
            .await;

        assert_eq!(response.status, 200, "{timing}");
        assert_eq!(
            response.json()["data"],
            json!({ "dueAt": due, "appleLinked": false })
        );
        assert!(
            fixture
                .fakes
                .database
                .pending_deletion(signed_in.user.id)
                .is_some()
        );
        let again = fixture
            .post_signed_in(DELETION, json!({ "timing": timing }))
            .await;
        assert_error(&again, 401, "SESSION_ENDED");
    }
}

/// Only the person can unlink Apple, so the answer says when they sign in with it (BAR-97 spec
/// §3.12).
#[tokio::test]
async fn asking_for_the_deletion_of_an_account_linked_to_apple_says_so() {
    let (fixture, _) = Fixture::signed_in_now().await;
    fixture
        .fakes
        .verifier
        .vouch_for(ana_on(Provider::Apple, true));
    let linked = fixture.sign_in_with("/api/v1/auth/apple", "v1").await;
    assert_eq!(linked.status, 200);

    let response = fixture
        .post_signed_in(DELETION, json!({ "timing": "in_30_days" }))
        .await;

    assert_eq!(response.status, 200);
    assert_eq!(response.json()["data"]["appleLinked"], true);
}

#[tokio::test]
async fn a_deletion_without_a_timing_it_knows_answers_422_on_its_field() {
    let (fixture, signed_in) = Fixture::signed_in_now().await;

    for (body, message) in [
        (json!({}), "is required"),
        (json!({ "timing": null }), "is not valid"),
        (
            json!({ "timing": "in_72_hours" }),
            "is not one of the accepted values",
        ),
        (
            json!({ "timing": "in30_days" }),
            "is not one of the accepted values",
        ),
        (
            json!({ "timing": "IN_30_DAYS" }),
            "is not one of the accepted values",
        ),
        (json!({ "timing": 30 }), "is not valid"),
    ] {
        let response = fixture.post_signed_in(DELETION, body.clone()).await;

        assert_fields(&response, &json!({ "timing": [message] }));
    }
    assert!(
        fixture
            .fakes
            .database
            .pending_deletion(signed_in.user.id)
            .is_none()
    );
    assert_eq!(fixture.listed().await.len(), 1);
}

/// A stolen access token alone opens no deletion (BAR-97 spec §3.10).
#[tokio::test]
async fn a_token_without_a_recent_sign_in_asks_for_no_deletion() {
    let (fixture, signed_in) = Fixture::signed_in().await;

    let response = fixture
        .post_signed_in(DELETION, json!({ "timing": "in_24_hours" }))
        .await;

    assert_error(&response, 403, "RECENT_SIGN_IN_REQUIRED");
    assert!(
        fixture
            .fakes
            .database
            .pending_deletion(signed_in.user.id)
            .is_none()
    );
    assert_eq!(fixture.listed().await.len(), 1);
}

/// An access token outlives its session, so a closed one neither asks for a deletion nor cancels
/// one (ADR-0047).
#[tokio::test]
async fn an_ended_session_neither_asks_for_a_deletion_nor_cancels_one() {
    let (fixture, signed_in) = Fixture::signed_in_now().await;
    let asker = FakeIssuer::asker(&signed_in.access_token);
    let closed = fixture.close_session(&asker.session.to_string()).await;
    assert_eq!(closed.status, 200);

    for response in [
        fixture
            .post_signed_in(DELETION, json!({ "timing": "in_30_days" }))
            .await,
        fixture.delete_signed_in(DELETION).await,
    ] {
        assert_error(&response, 401, "SESSION_ENDED");
        assert_eq!(response.header("www-authenticate"), Some("Bearer"));
    }
    assert!(
        fixture
            .fakes
            .database
            .pending_deletion(signed_in.user.id)
            .is_none()
    );
}

/// Signing in again shows the deletion pending, and cancelling it answers the account with none,
/// as it does when none is pending (BAR-97 spec §3.10).
#[tokio::test]
async fn a_deletion_pending_shows_on_the_account_until_it_is_cancelled() {
    let fakes = Fakes::default();
    let asked = RequestDeletionInput {
        asker: fakes.asker(ADDRESS).await,
        signed_in_at: Some(fakes.clock.now()),
        timing: DeletionTiming::In24Hours,
    };
    fakes.request_deletion().execute(asked).await.unwrap();
    let (fixture, signed_in) = Fixture::signed_in_with(fakes, |_| None).await;
    let due = json!("1970-01-02T00:00:00.000Z");
    let code = fixture.mailed_code().await;
    let verified = fixture
        .post(
            "/api/v1/auth/email/verify",
            json!({ "email": ADDRESS, "code": code }),
        )
        .await;
    assert_eq!(verified.json()["data"]["user"]["deletionDueAt"], due);
    let me = fixture.get_signed_in("/api/v1/me").await;
    assert_eq!(me.json()["data"]["deletionDueAt"], due);

    let cancelled = fixture.delete_signed_in(DELETION).await;
    let again = fixture.delete_signed_in(DELETION).await;

    assert_eq!(cancelled.status, 200);
    assert_eq!(cancelled.json()["data"], me_of(&signed_in, "v1", true));
    assert_eq!(again.json()["data"], me_of(&signed_in, "v1", true));
    let me = fixture.get_signed_in("/api/v1/me").await;
    assert_eq!(me.json()["data"], me_of(&signed_in, "v1", true));
}

#[tokio::test]
async fn no_deletion_is_asked_for_or_cancelled_while_a_store_is_down() {
    for outage in [
        |fakes: &Fakes| fakes.database.outage.set(true),
        |fakes: &Fakes| fakes.database.deletion_outage.set(true),
    ] {
        let (fixture, _) = Fixture::signed_in_now().await;
        outage(&fixture.fakes);

        for response in [
            fixture
                .post_signed_in(DELETION, json!({ "timing": "in_30_days" }))
                .await,
            fixture.delete_signed_in(DELETION).await,
        ] {
            assert_error(&response, 503, "IDENTITY_UNAVAILABLE");
        }
    }
}

#[test]
fn the_consents_the_sessions_the_passkeys_and_the_deletion_are_under_the_account_s_permissions() {
    let fixture = Fixture::new();
    let document = fixture.app.openapi();

    for (path, method, permission) in [
        (CONSENTS, HttpMethod::Get, "account:read"),
        (SESSIONS, HttpMethod::Get, "account:read"),
        (SESSION, HttpMethod::Delete, "account:write"),
        (END_OTHERS, HttpMethod::Post, "account:write"),
        (PASSKEYS, HttpMethod::Get, "account:read"),
        (PASSKEY, HttpMethod::Delete, "account:write"),
        (DELETION, HttpMethod::Post, "account:write"),
        (DELETION, HttpMethod::Delete, "account:write"),
    ] {
        let extensions = operation(document, path, method).extensions.as_ref();
        assert_eq!(
            extensions.unwrap().get("x-permission"),
            Some(&json!(permission)),
            "{path}"
        );
    }
}

fn operation<'a>(document: &'a OpenApi, path: &str, method: HttpMethod) -> &'a Operation {
    document.paths.get_path_operation(path, method).unwrap()
}

#[tokio::test]
async fn a_nonce_answers_its_value_and_expiry_and_is_kept() {
    let fixture = Fixture::new();

    let response = fixture
        .client
        .send(TestRequest::new("POST", "/api/v1/auth/nonce"))
        .await;

    assert_eq!(response.status, 200);
    let data = response.json()["data"].clone();
    assert_eq!(data["nonce"].as_str().unwrap().len(), 43);
    assert_eq!(data["expiresAt"], "1970-01-01T00:10:00.000Z");
    assert_eq!(fixture.fakes.nonces.held(), 1);
}

#[tokio::test]
async fn a_nonce_over_the_limit_answers_429_with_retry_after() {
    let fixture = Fixture::new();
    fixture
        .fakes
        .limits
        .refuse(Limit::SignInsFrom(PEER), Duration::from_secs(42));

    let response = fixture
        .client
        .send(TestRequest::new("POST", "/api/v1/auth/nonce"))
        .await;

    assert_error(&response, 429, "RATE_LIMITED");
    assert_eq!(response.header("retry-after"), Some("42"));
    assert_eq!(fixture.fakes.nonces.held(), 0);
}

#[tokio::test]
async fn a_nonce_answers_503_while_the_nonces_are_down() {
    let fixture = Fixture::new();
    fixture.fakes.nonces.outage.set(true);

    let response = fixture
        .client
        .send(TestRequest::new("POST", "/api/v1/auth/nonce"))
        .await;

    assert_error(&response, 503, "SIGN_IN_UNAVAILABLE");
}

#[tokio::test]
async fn an_apple_token_signs_a_new_user_up_and_spends_its_nonce() {
    let fixture = Fixture::new();
    fixture
        .fakes
        .verifier
        .vouch_for(ana_on(Provider::Apple, true));

    let response = fixture.sign_in_with("/api/v1/auth/apple", "v1").await;

    assert_eq!(response.status, 200);
    let data = response.json()["data"].clone();
    let user_id = data["user"]["id"].as_str().unwrap();
    assert!(
        data["accessToken"]
            .as_str()
            .unwrap()
            .starts_with(&format!("{user_id}/trader/LITE/"))
    );
    assert_eq!(data["refreshToken"].as_str().unwrap().len(), 43);
    assert_eq!(data["newUser"], true);
    assert_eq!(data["user"]["email"], ADDRESS);
    assert_eq!(data["user"]["consentVersion"], "v1");
    assert_eq!(fixture.fakes.nonces.held(), 0);
}

#[tokio::test]
async fn a_google_token_signs_in_the_user_its_address_holds() {
    let (fixture, signed_in) = Fixture::signed_in().await;
    fixture
        .fakes
        .verifier
        .vouch_for(ana_on(Provider::Google, true));

    let response = fixture.sign_in_with("/api/v1/auth/google", "v1").await;

    assert_eq!(response.status, 200);
    let data = response.json()["data"].clone();
    assert_eq!(data["newUser"], false);
    assert_eq!(data["user"]["id"], signed_in.user.id.to_string());
}

#[tokio::test]
async fn a_token_the_verifier_refuses_answers_401_with_the_bearer_challenge() {
    let fixture = Fixture::new();

    let response = fixture.sign_in_with("/api/v1/auth/apple", "v1").await;

    assert_error(&response, 401, "ID_TOKEN_INVALID");
    assert_eq!(response.header("www-authenticate"), Some("Bearer"));
    assert_eq!(fixture.fakes.nonces.held(), 1);
}

#[tokio::test]
async fn a_nonce_never_issued_answers_401() {
    let fixture = Fixture::new();
    fixture
        .fakes
        .verifier
        .vouch_for(ana_on(Provider::Google, true));

    let response = fixture
        .post(
            "/api/v1/auth/google",
            json!({ "idToken": "eyJ.eyJ.sig", "nonce": "0".repeat(43), "consentVersion": "v1" }),
        )
        .await;

    assert_error(&response, 401, "ID_TOKEN_INVALID");
}

#[tokio::test]
async fn an_address_not_verified_answers_403() {
    let fixture = Fixture::new();
    fixture
        .fakes
        .verifier
        .vouch_for(ana_on(Provider::Apple, false));

    let response = fixture.sign_in_with("/api/v1/auth/apple", "v1").await;

    assert_error(&response, 403, "EMAIL_NOT_VERIFIED");
}

#[tokio::test]
async fn a_provider_sign_in_under_an_old_consent_answers_409() {
    let fixture = Fixture::new();
    fixture
        .fakes
        .verifier
        .vouch_for(ana_on(Provider::Apple, true));
    fixture.fakes.catalog.publish("v2", fixture.now());

    let response = fixture.sign_in_with("/api/v1/auth/apple", "v1").await;

    assert_error(&response, 409, "CONSENT_OUTDATED");
    assert_eq!(fixture.fakes.nonces.held(), 1);
}

#[tokio::test]
async fn every_field_of_a_provider_sign_in_that_breaks_its_rule_is_a_field_of_the_422() {
    let fixture = Fixture::new();

    for path in ["/api/v1/auth/apple", "/api/v1/auth/google"] {
        let response = fixture
            .post(
                path,
                json!({
                    "idToken": "",
                    "nonce": "a".repeat(42),
                    "consentVersion": "V 1",
                    "deviceName": "",
                }),
            )
            .await;

        assert_fields(
            &response,
            &json!({
                "consentVersion": ["is not valid"],
                "deviceName": ["is not valid"],
                "idToken": ["is not valid"],
                "nonce": ["is not valid"],
            }),
        );
    }
    let too_long = fixture
        .post(
            "/api/v1/auth/apple",
            json!({ "idToken": "a".repeat(8_193), "nonce": "0".repeat(43), "consentVersion": "v1" }),
        )
        .await;
    assert_fields(&too_long, &json!({ "idToken": ["is not valid"] }));
}

#[tokio::test]
async fn a_provider_sign_in_over_the_limit_answers_429_with_retry_after() {
    let fixture = Fixture::new();
    fixture
        .fakes
        .verifier
        .vouch_for(ana_on(Provider::Apple, true));
    let nonce = fixture.issued_nonce().await;
    fixture
        .fakes
        .limits
        .refuse(Limit::SignInsFrom(PEER), Duration::from_secs(42));

    let response = fixture
        .post(
            "/api/v1/auth/apple",
            json!({ "idToken": "eyJ.eyJ.sig", "nonce": nonce, "consentVersion": "v1" }),
        )
        .await;

    assert_error(&response, 429, "RATE_LIMITED");
    assert_eq!(response.header("retry-after"), Some("42"));
}

#[tokio::test]
async fn a_provider_sign_in_answers_503_until_the_keys_have_loaded() {
    let fixture = Fixture::new();
    fixture
        .fakes
        .verifier
        .vouch_for(ana_on(Provider::Google, true));
    fixture.fakes.verifier.outage.set(true);

    let response = fixture.sign_in_with("/api/v1/auth/google", "v1").await;

    assert_error(&response, 503, "SIGN_IN_UNAVAILABLE");
    assert_eq!(fixture.fakes.nonces.held(), 1);
}

#[tokio::test]
async fn a_provider_sign_in_answers_503_while_the_accounts_are_down() {
    let fixture = Fixture::new();
    fixture
        .fakes
        .verifier
        .vouch_for(ana_on(Provider::Google, true));
    fixture.fakes.database.outage.set(true);

    let response = fixture.sign_in_with("/api/v1/auth/google", "v1").await;

    assert_error(&response, 503, "IDENTITY_UNAVAILABLE");
}

/// The codes an operation lists, in order, and the statuses it documents.
fn codes_and_statuses(document: &OpenApi, path: &str, method: HttpMethod) -> Value {
    let operation = operation(document, path, method);
    let extensions = operation.extensions.as_ref().unwrap();
    let statuses: Vec<&String> = operation.responses.responses.keys().collect();
    json!({
        "codes": extensions.get("x-error-codes"),
        "tag": operation.tags,
        "statuses": statuses,
    })
}

#[test]
fn every_route_lists_its_codes_and_documents_their_statuses() {
    let fixture = Fixture::new();
    let document = fixture.app.openapi();
    let provider_codes = json!([
        "CONSENT_OUTDATED",
        "EMAIL_NOT_VERIFIED",
        "IDENTITY_UNAVAILABLE",
        "ID_TOKEN_INVALID",
        "RATE_LIMITED",
        "SIGN_IN_UNAVAILABLE",
        "VALIDATION_FAILED"
    ]);
    let provider_statuses = json!(["200", "401", "403", "409", "422", "429", "503"]);
    let expected = [
        (
            "/api/v1/consent",
            HttpMethod::Get,
            json!(["IDENTITY_UNAVAILABLE"]),
            json!(["200", "503"]),
        ),
        (
            "/api/v1/auth/email/code",
            HttpMethod::Post,
            json!([
                "CONSENT_OUTDATED",
                "IDENTITY_UNAVAILABLE",
                "RATE_LIMITED",
                "SIGN_IN_UNAVAILABLE",
                "VALIDATION_FAILED"
            ]),
            json!(["200", "409", "422", "429", "503"]),
        ),
        (
            "/api/v1/auth/email/verify",
            HttpMethod::Post,
            json!([
                "CODE_EXPIRED",
                "CODE_INVALID",
                "CONSENT_OUTDATED",
                "IDENTITY_UNAVAILABLE",
                "RATE_LIMITED",
                "SIGN_IN_UNAVAILABLE",
                "VALIDATION_FAILED"
            ]),
            json!(["200", "401", "409", "422", "429", "503"]),
        ),
        (
            "/api/v1/auth/refresh",
            HttpMethod::Post,
            json!(["IDENTITY_UNAVAILABLE", "SESSION_ENDED", "VALIDATION_FAILED"]),
            json!(["200", "401", "422", "503"]),
        ),
        (
            "/api/v1/auth/sign-out",
            HttpMethod::Post,
            json!(["IDENTITY_UNAVAILABLE", "VALIDATION_FAILED"]),
            json!(["200", "422", "503"]),
        ),
        (
            "/api/v1/me",
            HttpMethod::Get,
            json!([
                "IDENTITY_UNAVAILABLE",
                "PERMISSION_DENIED",
                "RATE_LIMITED",
                "SESSION_ENDED",
                "TOKEN_EXPIRED",
                "UNAUTHENTICATED"
            ]),
            json!(["200", "401", "403", "429", "503"]),
        ),
        (
            "/api/v1/me/consent",
            HttpMethod::Post,
            json!([
                "CONSENT_OUTDATED",
                "IDENTITY_UNAVAILABLE",
                "PERMISSION_DENIED",
                "RATE_LIMITED",
                "TOKEN_EXPIRED",
                "UNAUTHENTICATED",
                "VALIDATION_FAILED"
            ]),
            json!(["200", "401", "403", "409", "422", "429", "503"]),
        ),
        (
            "/api/v1/auth/nonce",
            HttpMethod::Post,
            json!([
                "IDENTITY_UNAVAILABLE",
                "RATE_LIMITED",
                "SIGN_IN_UNAVAILABLE"
            ]),
            json!(["200", "429", "503"]),
        ),
        (
            "/api/v1/auth/apple",
            HttpMethod::Post,
            provider_codes.clone(),
            provider_statuses.clone(),
        ),
        (
            "/api/v1/auth/google",
            HttpMethod::Post,
            provider_codes,
            provider_statuses,
        ),
        (
            REGISTRATION_OPTIONS,
            HttpMethod::Post,
            json!([
                "IDENTITY_UNAVAILABLE",
                "PASSKEY_LIMIT_REACHED",
                "PERMISSION_DENIED",
                "RATE_LIMITED",
                "RECENT_SIGN_IN_REQUIRED",
                "SIGN_IN_UNAVAILABLE",
                "TOKEN_EXPIRED",
                "UNAUTHENTICATED"
            ]),
            json!(["200", "401", "403", "409", "429", "503"]),
        ),
        (
            REGISTRATION,
            HttpMethod::Post,
            json!([
                "IDENTITY_UNAVAILABLE",
                "PASSKEY_ALREADY_REGISTERED",
                "PASSKEY_INVALID",
                "PASSKEY_LIMIT_REACHED",
                "PERMISSION_DENIED",
                "RATE_LIMITED",
                "RECENT_SIGN_IN_REQUIRED",
                "SESSION_ENDED",
                "SIGN_IN_UNAVAILABLE",
                "TOKEN_EXPIRED",
                "UNAUTHENTICATED",
                "VALIDATION_FAILED"
            ]),
            json!(["200", "401", "403", "409", "422", "429", "503"]),
        ),
        (
            SIGN_IN_OPTIONS,
            HttpMethod::Post,
            json!([
                "IDENTITY_UNAVAILABLE",
                "RATE_LIMITED",
                "SIGN_IN_UNAVAILABLE"
            ]),
            json!(["200", "429", "503"]),
        ),
        (
            PASSKEY_SIGN_IN,
            HttpMethod::Post,
            json!([
                "IDENTITY_UNAVAILABLE",
                "PASSKEY_INVALID",
                "SIGN_IN_UNAVAILABLE",
                "VALIDATION_FAILED"
            ]),
            json!(["200", "401", "422", "503"]),
        ),
        (
            CONSENTS,
            HttpMethod::Get,
            json!([
                "IDENTITY_UNAVAILABLE",
                "PERMISSION_DENIED",
                "RATE_LIMITED",
                "TOKEN_EXPIRED",
                "UNAUTHENTICATED"
            ]),
            json!(["200", "401", "403", "429", "503"]),
        ),
        (
            SESSIONS,
            HttpMethod::Get,
            json!([
                "IDENTITY_UNAVAILABLE",
                "PERMISSION_DENIED",
                "RATE_LIMITED",
                "TOKEN_EXPIRED",
                "UNAUTHENTICATED"
            ]),
            json!(["200", "401", "403", "429", "503"]),
        ),
        (
            SESSION,
            HttpMethod::Delete,
            json!([
                "IDENTITY_UNAVAILABLE",
                "PERMISSION_DENIED",
                "RATE_LIMITED",
                "SESSION_ENDED",
                "SESSION_NOT_FOUND",
                "TOKEN_EXPIRED",
                "UNAUTHENTICATED"
            ]),
            json!(["200", "401", "403", "404", "429", "503"]),
        ),
        (
            END_OTHERS,
            HttpMethod::Post,
            json!([
                "IDENTITY_UNAVAILABLE",
                "PERMISSION_DENIED",
                "RATE_LIMITED",
                "SESSION_ENDED",
                "TOKEN_EXPIRED",
                "UNAUTHENTICATED"
            ]),
            json!(["200", "401", "403", "429", "503"]),
        ),
        (
            PASSKEYS,
            HttpMethod::Get,
            json!([
                "IDENTITY_UNAVAILABLE",
                "PERMISSION_DENIED",
                "RATE_LIMITED",
                "TOKEN_EXPIRED",
                "UNAUTHENTICATED"
            ]),
            json!(["200", "401", "403", "429", "503"]),
        ),
        (
            PASSKEY,
            HttpMethod::Delete,
            json!([
                "IDENTITY_UNAVAILABLE",
                "PASSKEY_NOT_FOUND",
                "PERMISSION_DENIED",
                "RATE_LIMITED",
                "RECENT_SIGN_IN_REQUIRED",
                "SESSION_ENDED",
                "TOKEN_EXPIRED",
                "UNAUTHENTICATED"
            ]),
            json!(["200", "401", "403", "404", "429", "503"]),
        ),
        (
            DELETION,
            HttpMethod::Post,
            json!([
                "IDENTITY_UNAVAILABLE",
                "PERMISSION_DENIED",
                "RATE_LIMITED",
                "RECENT_SIGN_IN_REQUIRED",
                "SESSION_ENDED",
                "TOKEN_EXPIRED",
                "UNAUTHENTICATED",
                "VALIDATION_FAILED"
            ]),
            json!(["200", "401", "403", "422", "429", "503"]),
        ),
        (
            DELETION,
            HttpMethod::Delete,
            json!([
                "IDENTITY_UNAVAILABLE",
                "PERMISSION_DENIED",
                "RATE_LIMITED",
                "SESSION_ENDED",
                "TOKEN_EXPIRED",
                "UNAUTHENTICATED"
            ]),
            json!(["200", "401", "403", "429", "503"]),
        ),
    ];

    for (path, method, codes, statuses) in expected {
        assert_eq!(
            codes_and_statuses(document, path, method),
            json!({ "codes": codes, "tag": ["identity"], "statuses": statuses }),
            "{path}"
        );
    }
    assert_eq!(metadata_problems(document), Vec::<String>::new());
}

#[test]
fn the_answers_are_registered_under_the_names_of_the_spec() {
    let fixture = Fixture::new();
    let schemas = &fixture.app.openapi().components.as_ref().unwrap().schemas;

    for name in [
        "AcceptedConsent",
        "AcceptedConsents",
        "AccountDeletion",
        "CeremonyStarted",
        "Consent",
        "DeletionRequest",
        "DeletionTiming",
        "IssuedNonce",
        "Me",
        "Passkey",
        "PasskeyRegistered",
        "Passkeys",
        "Session",
        "Sessions",
        "SessionsEnded",
        "SignedIn",
    ] {
        assert!(schemas.contains_key(name), "{name}");
    }
}

/// Bytes as WebAuthn's JSON writes them.
fn base64url(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// A registration's answer to `ceremony` that every rule accepts, for the credential `credential(byte)`.
fn registration_body(ceremony: &str, byte: u8) -> Value {
    let id = base64url(credential(byte).as_bytes());
    json!({
        "ceremonyId": ceremony,
        "credential": {
            "id": id,
            "rawId": id,
            "type": "public-key",
            "response": {
                "clientDataJSON": base64url(b"client data"),
                "attestationObject": base64url(b"attestation"),
            },
        },
    })
}

/// A sign-in's answer to `ceremony` that every rule accepts, by the credential `credential(byte)`
/// of `user`.
fn sign_in_body(ceremony: &str, byte: u8, user: UserId) -> Value {
    let id = base64url(credential(byte).as_bytes());
    json!({
        "ceremonyId": ceremony,
        "credential": {
            "id": id,
            "rawId": id,
            "type": "public-key",
            "response": {
                "clientDataJSON": base64url(b"client data"),
                "authenticatorData": base64url(b"authenticator data"),
                "signature": base64url(b"signature"),
                "userHandle": base64url(user.as_uuid().as_bytes()),
            },
        },
    })
}

#[tokio::test]
async fn a_registration_hands_on_its_options_as_an_object_and_registers_the_answer() {
    let (fixture, _) = Fixture::signed_in_now().await;

    let started = fixture.post_nothing_signed_in(REGISTRATION_OPTIONS).await;

    assert_eq!(started.status, 200);
    let data = started.json()["data"].clone();
    assert_eq!(data["options"], json!({ "ceremony": "registration" }));
    let ceremony = data["ceremonyId"].as_str().unwrap();
    assert_eq!(ceremony.len(), 43);

    let registered = fixture
        .post_signed_in(REGISTRATION, registration_body(ceremony, 1))
        .await;

    assert_eq!(registered.status, 200);
    let data = registered.json()["data"].clone();
    assert_eq!(data["id"].as_str().unwrap().len(), 36);
    assert_eq!(data["createdAt"], EPOCH);
    assert_eq!(fixture.fakes.ceremonies.held(), 0);
}

#[tokio::test]
async fn a_passkey_signs_in_the_user_it_was_registered_for() {
    let (fixture, signed_in) = Fixture::signed_in().await;
    let user = signed_in.user.id;
    fixture.fakes.hold_passkey(user, 1);

    let started = fixture.post_nothing(SIGN_IN_OPTIONS).await;

    assert_eq!(started.status, 200);
    let data = started.json()["data"].clone();
    assert_eq!(data["options"], json!({ "ceremony": "sign-in" }));
    let ceremony = data["ceremonyId"].as_str().unwrap();

    let response = fixture
        .post(PASSKEY_SIGN_IN, sign_in_body(ceremony, 1, user))
        .await;

    assert_eq!(response.status, 200);
    let data = response.json()["data"].clone();
    assert_eq!(data["user"]["id"], user.to_string());
    assert_eq!(data["newUser"], false);
    assert_eq!(data["refreshToken"].as_str().unwrap().len(), 43);
}

#[tokio::test]
async fn a_token_without_a_recent_sign_in_registers_no_passkey() {
    let (fixture, _) = Fixture::signed_in().await;

    let options = fixture.post_nothing_signed_in(REGISTRATION_OPTIONS).await;
    let registration = fixture
        .post_signed_in(REGISTRATION, registration_body(&"c".repeat(43), 1))
        .await;

    assert_error(&options, 403, "RECENT_SIGN_IN_REQUIRED");
    assert_error(&registration, 403, "RECENT_SIGN_IN_REQUIRED");
}

#[tokio::test]
async fn a_registration_keeps_its_device_name_trimmed_and_none_when_it_is_null_or_left_out() {
    let (fixture, _) = Fixture::signed_in_now().await;

    for (byte, sent, kept) in [
        (1, Some(json!(" Pixel 9 Pro ")), json!("Pixel 9 Pro")),
        (2, Some(Value::Null), Value::Null),
        (3, None, Value::Null),
    ] {
        let ceremony = fixture.ceremony_started(REGISTRATION_OPTIONS).await;
        let mut body = registration_body(&ceremony, byte);
        if let Some(sent) = sent {
            body["deviceName"] = sent;
        }

        let response = fixture.post_signed_in(REGISTRATION, body).await;

        assert_eq!(response.status, 200);
        let registered = response.json()["data"]["id"].clone();
        let listed = fixture.passkeys().await;
        let passkey = listed.iter().find(|passkey| passkey["id"] == registered);
        assert_eq!(passkey.unwrap()["deviceName"], kept);
    }
}

#[tokio::test]
async fn a_session_closed_after_the_options_registers_no_passkey() {
    let (fixture, _) = Fixture::signed_in_now().await;
    let ceremony = fixture.ceremony_started(REGISTRATION_OPTIONS).await;
    let (asking, _) = fixture.listed().await.remove(0);
    assert_eq!(fixture.close_session(&asking).await.status, 200);

    let response = fixture
        .post_signed_in(REGISTRATION, registration_body(&ceremony, 1))
        .await;

    assert_error(&response, 401, "SESSION_ENDED");
    assert_eq!(fixture.passkeys().await, Vec::<Value>::new());
}

#[tokio::test]
async fn every_field_of_a_registration_that_breaks_its_rule_is_a_field_of_the_422() {
    let (fixture, _) = Fixture::signed_in_now().await;
    let ceremony = fixture.ceremony_started(REGISTRATION_OPTIONS).await;

    let broken = fixture
        .post_signed_in(
            REGISTRATION,
            json!({
                "ceremonyId": "c".repeat(42),
                "credential": {
                    "id": "AQI",
                    "rawId": "AQI=",
                    "type": "Public-Key",
                    "response": { "clientDataJSON": "", "attestationObject": "AQ+/" },
                },
                "deviceName": " ",
            }),
        )
        .await;
    let mut other_id = registration_body(&ceremony, 1);
    other_id["credential"]["id"] = json!(base64url(credential(2).as_bytes()));
    let not_the_same = fixture.post_signed_in(REGISTRATION, other_id).await;

    assert_fields(
        &broken,
        &json!({
            "ceremonyId": ["is not valid"],
            "credential.rawId": ["is not valid"],
            "credential.type": ["is not valid"],
            "credential.response.clientDataJSON": ["is not valid"],
            "credential.response.attestationObject": ["is not valid"],
            "deviceName": ["is not valid"],
        }),
    );
    assert_fields(&not_the_same, &json!({ "credential.id": ["is not valid"] }));
    assert_eq!(fixture.fakes.ceremonies.held(), 1);
}

#[tokio::test]
async fn every_field_of_a_passkey_sign_in_that_breaks_its_rule_is_a_field_of_the_422() {
    let fixture = Fixture::new();
    let user = UserId::generate();
    let mut broken = sign_in_body(&"c".repeat(44), 1, user);
    broken["deviceName"] = json!("");
    broken["credential"]["response"]["signature"] = json!("");
    broken["credential"]["response"]["authenticatorData"] = json!("AQI=");
    broken["credential"]["response"]["userHandle"] = json!(base64url(&[1; 15]));
    let mut no_handle = sign_in_body(&"c".repeat(43), 1, user);
    no_handle["credential"]["response"]
        .as_object_mut()
        .unwrap()
        .remove("userHandle");

    let broken = fixture.post(PASSKEY_SIGN_IN, broken).await;
    let no_handle = fixture.post(PASSKEY_SIGN_IN, no_handle).await;

    assert_fields(
        &broken,
        &json!({
            "ceremonyId": ["is not valid"],
            "credential.response.authenticatorData": ["is not valid"],
            "credential.response.signature": ["is not valid"],
            "credential.response.userHandle": ["is not valid"],
            "deviceName": ["is not valid"],
        }),
    );
    assert_fields(
        &no_handle,
        &json!({ "credential.response.userHandle": ["is required"] }),
    );
}

#[tokio::test]
async fn every_sign_in_keeps_its_device_name_trimmed_and_none_when_it_is_null_or_left_out() {
    let (fixture, signed_in) = Fixture::signed_in().await;
    let user = signed_in.user.id;
    fixture.fakes.hold_passkey(user, 1);

    for path in SIGN_INS {
        for sent in [Some(json!(" Pixel 9 Pro ")), Some(Value::Null), None] {
            let mut body = fixture.accepted_sign_in(path, user).await;
            if let Some(sent) = sent {
                body["deviceName"] = sent;
            }

            let response = fixture.post(path, body).await;

            assert_eq!(response.status, 200, "{path}");
        }
    }

    // The first session is the fixture's own sign-in.
    let pixel = DeviceName::parse("Pixel 9 Pro").unwrap();
    let names = fixture.fakes.database.device_names_of(user);
    assert_eq!(
        names[1..],
        vec![[Some(pixel), None, None]; SIGN_INS.len()].concat()
    );
}

#[tokio::test]
async fn a_device_name_that_breaks_its_rule_is_a_field_of_the_422_and_signs_nobody_in() {
    let (fixture, signed_in) = Fixture::signed_in().await;
    let user = signed_in.user.id;
    fixture.fakes.hold_passkey(user, 1);
    let too_long = "a".repeat(65);

    for path in SIGN_INS {
        for broken in ["", "  ", "Pixel\n9", &too_long] {
            let mut body = fixture.accepted_sign_in(path, user).await;
            body["deviceName"] = json!(broken);

            let response = fixture.post(path, body).await;

            assert_fields(&response, &json!({ "deviceName": ["is not valid"] }));
        }
    }

    assert_eq!(fixture.fakes.database.device_names_of(user), [None]);
}

#[tokio::test]
async fn an_answer_to_no_live_ceremony_answers_401_passkey_invalid() {
    let (fixture, signed_in) = Fixture::signed_in_now().await;
    let nobody_started = "c".repeat(43);

    let registration = fixture
        .post_signed_in(REGISTRATION, registration_body(&nobody_started, 1))
        .await;
    let sign_in = fixture
        .post(
            PASSKEY_SIGN_IN,
            sign_in_body(&nobody_started, 1, signed_in.user.id),
        )
        .await;

    assert_error(&registration, 401, "PASSKEY_INVALID");
    assert_error(&sign_in, 401, "PASSKEY_INVALID");
}

#[tokio::test]
async fn a_credential_registered_already_answers_409() {
    let (fixture, signed_in) = Fixture::signed_in_now().await;
    fixture.fakes.hold_passkey(signed_in.user.id, 1);
    let ceremony = fixture.ceremony_started(REGISTRATION_OPTIONS).await;

    let response = fixture
        .post_signed_in(REGISTRATION, registration_body(&ceremony, 1))
        .await;

    assert_error(&response, 409, "PASSKEY_ALREADY_REGISTERED");
}

#[tokio::test]
async fn a_user_who_holds_5_passkeys_starts_no_registration() {
    let (fixture, signed_in) = Fixture::signed_in_now().await;
    for byte in 1..=5 {
        fixture.fakes.hold_passkey(signed_in.user.id, byte);
    }

    let response = fixture.post_nothing_signed_in(REGISTRATION_OPTIONS).await;

    assert_error(&response, 409, "PASSKEY_LIMIT_REACHED");
    assert_eq!(fixture.fakes.ceremonies.held(), 0);
}

#[tokio::test]
async fn the_options_over_the_limit_answer_429_with_retry_after() {
    let (fixture, _) = Fixture::signed_in_now().await;
    fixture
        .fakes
        .limits
        .refuse(Limit::SignInsFrom(PEER), Duration::from_secs(42));

    for response in [
        fixture.post_nothing_signed_in(REGISTRATION_OPTIONS).await,
        fixture.post_nothing(SIGN_IN_OPTIONS).await,
    ] {
        assert_error(&response, 429, "RATE_LIMITED");
        assert_eq!(response.header("retry-after"), Some("42"));
    }
    assert_eq!(fixture.fakes.ceremonies.held(), 0);
}

#[tokio::test]
async fn the_passkey_routes_answer_503_while_their_stores_are_down() {
    let (fixture, signed_in) = Fixture::signed_in_now().await;
    let ceremony = fixture.ceremony_started(SIGN_IN_OPTIONS).await;
    fixture.fakes.database.passkey_outage.set(true);
    let passkeys_down = fixture.post_nothing_signed_in(REGISTRATION_OPTIONS).await;
    fixture.fakes.database.passkey_outage.set(false);
    fixture.fakes.secrets.outage.set(true);
    let secrets_down = fixture
        .post(
            PASSKEY_SIGN_IN,
            sign_in_body(&ceremony, 1, signed_in.user.id),
        )
        .await;
    fixture.fakes.secrets.outage.set(false);
    fixture.fakes.ceremonies.outage.set(true);
    let ceremonies_down = fixture.post_nothing(SIGN_IN_OPTIONS).await;

    assert_error(&passkeys_down, 503, "IDENTITY_UNAVAILABLE");
    assert_error(&secrets_down, 503, "IDENTITY_UNAVAILABLE");
    assert_error(&ceremonies_down, 503, "SIGN_IN_UNAVAILABLE");
}
