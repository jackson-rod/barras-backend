//! The routes of billing (BAR-53 spec §3.17) and the webhook's door (BAR-54 plan R8, R9), over the
//! module's use cases on its fakes: each route answers its shape, and each code its status; the
//! door hands over the bytes as they came, reads nothing before the signature is right, asks for no
//! bearer token, logs nothing of what it was sent, and is no operation of the document.

use std::sync::Arc;

use barras_billing::domain::billing_switch::BillingSwitch;
use barras_billing::domain::reading::CustomerAnswer;
use barras_billing::domain::subscription::{Subscription, SubscriptionState};
use barras_billing::testing::{FakeSignatures, Fakes, at_hour, customer_id, subscription};
use barras_kernel::{Clock, Entitlements, FixedTokens, Principal, Role, SessionId, UserId};
use serde_json::{Value, json};
use time::Duration;

use super::support::{assert_error, fixture_metrics, send_logged};
use crate::testing::{TestClient, TestRequest, TestResponse};
use crate::{
    ApiError, BillingUseCases, HttpApp, HttpAppBuilder, SubscriptionNotices, billing_routes,
    metadata_problems,
};

const TOKEN: &str = "token-of-the-fixture";
const DOOR: &str = SubscriptionNotices::PATH;
const SIGNATURE: &str = "X-RevenueCat-Webhook-Signature";

/// The builder of the app of the routes and the door over `fakes`, for `user`.
fn builder(fakes: &Fakes, user: UserId) -> HttpAppBuilder {
    let principal = Principal {
        user_id: user,
        session_id: SessionId::generate(),
        role: Role::Trader,
        entitlements: Entitlements::lite(),
        expires_at: fakes.clock.now() + Duration::minutes(15),
        signed_in_at: None,
    };
    let use_cases = BillingUseCases {
        get_subscription: fakes.get_subscription(),
        get_customer: fakes.get_customer(),
        sync: fakes.sync_subscription(),
    };
    HttpApp::builder(fixture_metrics())
        .routes(billing_routes(use_cases))
        .subscription_notices(SubscriptionNotices::new(fakes.handle_notice()))
        .authentication(
            Arc::new(FixedTokens::new().with(TOKEN, principal)),
            fakes.clock.clone(),
        )
}

fn app(fakes: &Fakes, user: UserId) -> HttpApp {
    builder(fakes, user).build().unwrap()
}

async fn ask(app: &HttpApp, method: &str, path: &str) -> TestResponse {
    let request = TestRequest::new(method, &format!("/api/v1/subscription{path}"))
        .header("authorization", &format!("Bearer {TOKEN}"));
    TestClient::new(app).send(request).await
}

/// A notice that names the customer of `byte`, as RevenueCat posts it, signed.
fn notice(byte: u8) -> TestRequest {
    let body = json!({
        "api_version": "1.0",
        "event": {
            "id": "n-1",
            "type": "RENEWAL",
            "app_user_id": "$RCAnonymousID:1",
            "aliases": [customer_id(byte).expose()],
            "price": 9.99,
        },
    });
    signed(body.to_string())
}

fn signed(body: impl Into<axum::body::Bytes>) -> TestRequest {
    TestRequest::new("POST", DOOR)
        .header(SIGNATURE, FakeSignatures::RIGHT)
        .body(body)
}

async fn post(app: &HttpApp, request: TestRequest) -> TestResponse {
    TestClient::new(app).send(request).await
}

#[tokio::test]
async fn somebody_with_no_subscription_reads_lite_and_nothing_else() {
    let fakes = Fakes::default();

    let answer = ask(&app(&fakes, UserId::generate()), "GET", "").await;

    assert_eq!(answer.status, 200);
    assert_eq!(
        answer.json()["data"],
        json!({
            "plan": "LITE",
            "planExpiresAt": null,
            "state": "none",
            "endsAt": null,
            "store": null,
            "managementUrl": null,
        })
    );
}

#[tokio::test]
async fn a_sync_reads_again_and_answers_what_a_read_then_answers() {
    let fakes = Fakes::default();
    let ana = fakes.customer(1);
    let app = app(&fakes, ana.user);
    let paid = Subscription {
        ends_at: Some(at_hour(48)),
        ..subscription("a")
    };
    let link = paid.management_link.clone().unwrap();
    fakes.revenuecat.know(ana.id, vec![paid]);

    let synced = ask(&app, "POST", "/sync").await;
    let read = ask(&app, "GET", "").await;

    assert_eq!(synced.status, 200);
    assert_eq!(synced.json()["data"], read.json()["data"]);
    let written = |hour| {
        let at = at_hour(hour).to_utc();
        format!("{}T{:02}:00:00.000Z", at.date(), at.hour())
    };
    assert_eq!(
        read.json()["data"],
        json!({
            "plan": "PRO",
            "planExpiresAt": written(72),
            "state": "active",
            "endsAt": written(48),
            "store": "app_store",
            "managementUrl": link.as_str(),
        })
    );
}

#[tokio::test]
async fn the_id_for_revenuecat_is_the_same_on_every_call() {
    let fakes = Fakes::default();
    let app = app(&fakes, UserId::generate());

    let first = ask(&app, "POST", "/customer").await;
    let again = ask(&app, "POST", "/customer").await;

    assert_eq!(first.status, 200);
    assert!(first.json()["data"]["customerId"].is_string());
    assert_eq!(first.json()["data"], again.json()["data"]);
}

#[tokio::test]
async fn a_sync_past_the_limit_answers_429_with_when_to_come_back() {
    let fakes = Fakes::default();
    let ana = fakes.customer(1);
    fakes.limit.refuse(std::time::Duration::from_secs(90));

    let answer = ask(&app(&fakes, ana.user), "POST", "/sync").await;

    assert_error(&answer, 429, "RATE_LIMITED");
    assert_eq!(answer.header("retry-after"), Some("90"));
}

#[tokio::test]
async fn billing_off_still_reads_the_plan_and_refuses_the_rest() {
    let fakes = Fakes {
        switch: BillingSwitch::Off,
        ..Fakes::default()
    };
    let app = app(&fakes, UserId::generate());

    assert_eq!(ask(&app, "GET", "").await.status, 200);
    for path in ["/customer", "/sync"] {
        assert_error(&ask(&app, "POST", path).await, 503, "BILLING_UNAVAILABLE");
    }
    assert_error(&post(&app, notice(1)).await, 503, "BILLING_UNAVAILABLE");
}

#[tokio::test]
async fn every_route_needs_a_token_and_says_when_billing_is_down() {
    let fakes = Fakes::default();
    fakes.database.outage.set(true);
    let app = app(&fakes, UserId::generate());

    for (method, path) in [("GET", ""), ("POST", "/customer"), ("POST", "/sync")] {
        let whole = format!("/api/v1/subscription{path}");
        let nobody = TestClient::new(&app)
            .send(TestRequest::new(method, &whole))
            .await;

        assert_error(&nobody, 401, "UNAUTHENTICATED");
        assert_error(&ask(&app, method, path).await, 503, "BILLING_UNAVAILABLE");
    }
}

#[tokio::test]
async fn a_signed_notice_has_its_people_read_and_answers_an_empty_envelope() {
    let fakes = Fakes::default();
    let ana = fakes.customer(1);
    fakes.revenuecat.know(ana.id, vec![subscription("a")]);

    let answer = post(&app(&fakes, ana.user), notice(1)).await;

    assert_eq!(answer.status, 200, "{}", answer.json());
    assert_eq!(answer.json()["data"], Value::Null);
    assert!(answer.header("x-request-id").is_some());
    assert_eq!(fakes.events.sent(), [ana.user]);
    assert_eq!(fakes.database.notices().len(), 1);
}

#[tokio::test]
async fn each_of_the_five_fields_names_somebody_and_any_may_be_missing_or_null() {
    let id = customer_id(1).expose().to_string();
    for (field, value) in [
        ("app_user_id", json!(id)),
        ("original_app_user_id", json!(id)),
        ("aliases", json!([id])),
        ("transferred_from", json!([id])),
        ("transferred_to", json!([id])),
    ] {
        let fakes = Fakes::default();
        let ana = fakes.customer(1);
        fakes.revenuecat.know(ana.id, vec![subscription("a")]);
        let mut event = json!({ "id": "n-1", "type": "TRANSFER", "aliases": null });
        event[field] = value;
        let body = json!({ "event": event }).to_string();

        let answer = post(&app(&fakes, ana.user), signed(body)).await;

        assert_eq!(answer.status, 200, "{field}");
        assert_eq!(fakes.revenuecat.asked().len(), 1, "{field}");
    }
}

#[tokio::test]
async fn a_notice_without_its_one_right_signature_is_refused_with_no_challenge_and_unread() {
    let fakes = Fakes::default();
    let ana = fakes.customer(1);
    let app = app(&fakes, ana.user);
    let bare = || TestRequest::new("POST", DOOR).body("not even JSON");
    let twice = bare()
        .header(SIGNATURE, FakeSignatures::RIGHT)
        .header(SIGNATURE, FakeSignatures::RIGHT);

    for request in [
        bare(),
        bare().header(SIGNATURE, "t=1,v1=00"),
        bare().header("authorization", &format!("Bearer {TOKEN}")),
        twice,
    ] {
        let answer = post(&app, request).await;

        assert_error(&answer, 401, "NOTICE_SIGNATURE_INVALID");
        assert_eq!(answer.header("www-authenticate"), None);
    }
    assert!(fakes.revenuecat.asked().is_empty());
}

#[tokio::test]
async fn a_signed_body_that_cannot_be_read_answers_503_so_that_it_comes_again() {
    let fakes = Fakes::default();
    let app = app(&fakes, UserId::generate());

    for body in [
        "",
        "not JSON",
        "[]",
        r#"{"event":{"type":"RENEWAL"}}"#,
        r#"{"event":{"id":"","type":"RENEWAL"}}"#,
        r#"{"event":{"id":"n-1","type":""}}"#,
        r#"{"event":{"id":"n-1","type":"RENEWAL","aliases":"one"}}"#,
    ] {
        let answer = post(&app, signed(body)).await;

        assert_error(&answer, 503, "BILLING_UNAVAILABLE");
    }
}

#[tokio::test]
async fn a_notice_is_taken_up_to_256_kib_and_no_more() {
    let fakes = Fakes::default();
    let app = app(&fakes, UserId::generate());
    let start = r#"{"event":{"id":"n-1","type":"TEST"}"#;
    let of = |bytes: usize| format!("{start}{}}}", " ".repeat(bytes - start.len() - 1));

    let whole = post(&app, signed(of(256 * 1024))).await;
    let longer = post(&app, signed(of(256 * 1024 + 1))).await;

    assert_eq!(whole.status, 200);
    assert_error(&longer, 413, ApiError::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn nothing_of_a_notice_is_logged_when_it_fails_or_cannot_be_read() {
    let fakes = Fakes::default();
    let ana = fakes.customer(1);
    let app = app(&fakes, ana.user);
    fakes.revenuecat.fail(ana.id);
    let id = ana.id.expose().to_string();
    let unreadable = format!(r#"{{"event":{{"id":7,"type":"RENEWAL","app_user_id":"{id}"}}}}"#);

    for request in [notice(1), signed(unreadable)] {
        let (answer, lines) = send_logged(&TestClient::new(&app), request).await;

        assert_error(&answer, 503, "BILLING_UNAVAILABLE");
        let log = lines.join("\n");
        assert!(log.contains("request failed"), "{log}");
        for secret in [id.as_str(), "RENEWAL", "n-1", FakeSignatures::RIGHT] {
            assert!(!log.contains(secret), "{secret} is in {log}");
        }
    }
}

#[tokio::test]
async fn the_door_takes_post_alone_and_is_no_operation_of_the_document() {
    let fakes = Fakes::default();
    let app = app(&fakes, UserId::generate());

    let read = TestClient::new(&app).get(DOOR).await;

    assert_error(&read, 405, ApiError::METHOD_NOT_ALLOWED);
    let paths: Vec<_> = app.openapi().paths.paths.keys().collect();
    assert!(paths.iter().all(|path| !path.contains("webhooks")));
    assert!(
        !app.openapi_json()
            .unwrap()
            .contains("NOTICE_SIGNATURE_INVALID")
    );
    assert_eq!(metadata_problems(app.openapi()), Vec::<String>::new());
}

#[test]
fn an_app_given_the_webhook_twice_is_not_built() {
    let fakes = Fakes::default();
    let twice = builder(&fakes, UserId::generate())
        .subscription_notices(SubscriptionNotices::new(fakes.handle_notice()));

    let refused = twice.build().err().unwrap();

    assert_eq!(
        refused.problems(),
        ["a second webhook of RevenueCat: the app serves one"]
    );
}

#[tokio::test]
async fn a_payment_problem_and_a_customer_it_does_not_know_have_their_answers() {
    let fakes = Fakes::default();
    let ana = fakes.customer(1);
    let app = app(&fakes, ana.user);
    let unpaid = Subscription {
        gives_access: false,
        state: SubscriptionState::InBillingRetry,
        ..subscription("a")
    };
    fakes.revenuecat.know(ana.id, vec![unpaid]);

    let problem = ask(&app, "POST", "/sync").await;
    fakes.revenuecat.answer(ana.id, CustomerAnswer::Unknown);
    let unknown = ask(&app, "POST", "/sync").await;

    assert_eq!(problem.json()["data"]["state"], "payment_problem");
    assert_eq!(problem.json()["data"]["plan"], "LITE");
    assert_eq!(unknown.json()["data"]["state"], "none");
}
