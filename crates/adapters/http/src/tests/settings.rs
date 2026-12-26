//! The onboarding and settings routes (BAR-96 spec §3.4-3.7, §3.13; BAR-19 plan S10, S11; BAR-97
//! spec §3.13), over
//! the settings module's use cases on its fakes: each answers its shape in camelCase, a body
//! that breaks a rule names every field it breaks at once, each of the module's codes answers
//! its status, and each operation lists its codes.

use std::sync::Arc;

use barras_kernel::fixed_code::FixedCode;
use barras_kernel::{
    Clock, Entitlements, FixedTokens, Institution, Principal, Role, SessionId, UserId,
};
use barras_settings::application::ListOptions;
use barras_settings::domain::crypto::Crypto;
use barras_settings::domain::expense_kind::ExpenseKind;
use barras_settings::domain::picks::Goals;
use barras_settings::testing::{Fakes, UNKNOWN_TIME_ZONE};
use serde_json::{Value, json};
use utoipa::openapi::OpenApi;
use utoipa::openapi::path::{HttpMethod, Operation};

use super::support::{assert_error, fixture_metrics};
use crate::testing::{TestClient, TestRequest, TestResponse};
use crate::{HttpApp, SettingsUseCases, metadata_problems, settings_routes};

/// The one token the verifier accepts, which belongs to the fixture's user.
const TOKEN: &str = "token-of-the-fixture";

/// The instant of the fakes' clock, as the routes write it.
const EPOCH: &str = "1970-01-01T00:00:00.000Z";

/// The session of the fixture's user, which `TOKEN` names.
const SESSION: &str = "0193a5b8-7c2e-7d4f-8a1b-000000000001";

/// A push token in the form the app's `getExpoPushTokenAsync` gives today.
const PUSH_TOKEN: &str = "ExponentPushToken[xxxxxxxxxxxxxxxxxxxxxx]";

const IS_REQUIRED: &str = "is required";
const IS_NOT_VALID: &str = "is not valid";
const IS_NOT_ACCEPTED: &str = "is not one of the accepted values";

/// The six steps after the name, each with a body that every rule accepts.
fn steps() -> [(&'static str, Value); 6] {
    [
        (
            "/api/v1/onboarding/preferences",
            json!({ "displayCurrency": "COP", "cryptos": ["btc", "sol"], "stockInterest": "interested" }),
        ),
        (
            "/api/v1/onboarding/institutions",
            json!({ "institutions": ["nu", "bancolombia"] }),
        ),
        (
            "/api/v1/onboarding/income",
            json!({ "currency": "COP", "net": "4500000.00", "gross": "5200000.50" }),
        ),
        (
            "/api/v1/onboarding/fixed-expenses",
            json!({ "kinds": ["housing", "debt"], "currency": "COP", "monthlyTotal": "1800000.00" }),
        ),
        (
            "/api/v1/onboarding/budget-plan",
            json!({ "plan": "custom", "spending": 50, "saving": 30, "investing": 20 }),
        ),
        (
            "/api/v1/onboarding/goals",
            json!({ "goals": ["grow_money", "control_spending"] }),
        ),
    ]
}

/// The app of the settings routes over the fakes, a user whom `TOKEN` names, and the fakes,
/// which a test steers.
struct Fixture {
    fakes: Fakes,
    user: UserId,
    app: HttpApp,
    client: TestClient,
}

impl Fixture {
    fn new() -> Self {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let principal = Principal {
            user_id: user,
            session_id: SessionId::parse(SESSION).unwrap(),
            role: Role::Trader,
            entitlements: Entitlements::lite(),
            expires_at: fakes.clock.now() + time::Duration::minutes(15),
            signed_in_at: None,
        };
        let clock: Arc<dyn Clock> = fakes.clock.clone();
        let app = HttpApp::builder(fixture_metrics())
            .routes(settings_routes(use_cases(&fakes)))
            .authentication(Arc::new(FixedTokens::new().with(TOKEN, principal)), clock)
            .build()
            .unwrap();
        let client = TestClient::new(&app);
        Self {
            fakes,
            user,
            app,
            client,
        }
    }

    /// A fixture whose user has saved the first step, so that every other step is open.
    async fn named() -> Self {
        let fixture = Self::new();
        let named = fixture
            .send(
                "PUT",
                "/api/v1/onboarding/name",
                Some(json!({ "name": "Ana" })),
            )
            .await;
        assert_eq!(named.status, 200);
        fixture
    }

    async fn send(&self, method: &str, path: &str, body: Option<Value>) -> TestResponse {
        let request =
            TestRequest::new(method, path).header("authorization", &format!("Bearer {TOKEN}"));
        let request = match body {
            Some(body) => request.json(&body),
            None => request,
        };
        self.client.send(request).await
    }

    async fn get(&self, path: &str) -> TestResponse {
        self.send("GET", path, None).await
    }

    async fn put(&self, path: &str, body: Value) -> TestResponse {
        self.send("PUT", path, Some(body)).await
    }
}

fn use_cases(fakes: &Fakes) -> SettingsUseCases {
    SettingsUseCases {
        get_onboarding: fakes.get_onboarding(),
        save_name: fakes.save_name(),
        save_step: fakes.save_step(),
        complete_onboarding: fakes.complete_onboarding(),
        get_settings: fakes.get_settings(),
        set_display_currency: fakes.set_display_currency(),
        set_language: fakes.set_language(),
        set_home_period: fakes.set_home_period(),
        set_time_zone: fakes.set_time_zone(),
        set_notification: fakes.set_notification(),
        mark_tour_seen: fakes.mark_tour_seen(),
        keep_push_token: fakes.keep_push_token(),
        forget_push_token: fakes.forget_push_token(),
        list_options: ListOptions,
    }
}

fn assert_fields(response: &TestResponse, fields: &Value) {
    assert_error(response, 422, "VALIDATION_FAILED");
    assert_eq!(response.json()["error"]["fields"], *fields);
}

#[tokio::test]
async fn the_name_is_kept_and_answers_the_progress() {
    let fixture = Fixture::new();

    let response = fixture
        .put(
            "/api/v1/onboarding/name",
            json!({ "name": "  Ana María ", "phone": "+573001234567" }),
        )
        .await;

    assert_eq!(response.status, 200);
    assert_eq!(
        response.json()["data"],
        json!({ "lastStep": 1, "completedAt": null })
    );
    let (name, phone) = fixture.fakes.accounts.of(fixture.user).unwrap();
    assert_eq!(name.as_str(), "Ana María");
    assert_eq!(phone.unwrap().as_str(), "+573001234567");
}

#[tokio::test]
async fn a_name_without_a_phone_number_clears_it() {
    let fixture = Fixture::new();

    let response = fixture
        .put(
            "/api/v1/onboarding/name",
            json!({ "name": "Ana", "phone": null }),
        )
        .await;

    assert_eq!(response.status, 200);
    let (_, phone) = fixture.fakes.accounts.of(fixture.user).unwrap();
    assert!(phone.is_none());
}

#[tokio::test]
async fn a_missing_name_is_required() {
    let fixture = Fixture::new();

    let response = fixture
        .put(
            "/api/v1/onboarding/name",
            json!({ "phone": "+573001234567" }),
        )
        .await;

    assert_fields(&response, &json!({ "name": [IS_REQUIRED] }));
}

#[tokio::test]
async fn a_broken_name_and_phone_number_answer_both_and_quote_neither() {
    let fixture = Fixture::new();
    let name = "Valentina\u{7}Restrepo";
    let phone = "+0573001234567";

    let response = fixture
        .put(
            "/api/v1/onboarding/name",
            json!({ "name": name, "phone": phone }),
        )
        .await;

    assert_fields(
        &response,
        &json!({ "name": [IS_NOT_VALID], "phone": [IS_NOT_VALID] }),
    );
    let body = String::from_utf8_lossy(response.bytes()).into_owned();
    for quoted in ["Valentina", "Restrepo", "0573001234567"] {
        assert!(!body.contains(quoted), "{quoted}");
    }
    assert!(fixture.fakes.accounts.of(fixture.user).is_none());
}

#[tokio::test]
async fn a_new_person_s_onboarding_answers_every_part_unanswered() {
    let fixture = Fixture::new();

    let response = fixture.get("/api/v1/onboarding").await;

    assert_eq!(response.status, 200);
    assert_eq!(
        response.json()["data"],
        json!({
            "progress": { "lastStep": 0, "completedAt": null },
            "preferences": { "displayCurrency": null, "cryptos": null, "stockInterest": null },
            "institutions": { "institutions": null },
            "income": { "currency": null, "net": null, "gross": null },
            "fixedExpenses": { "kinds": null, "currency": null, "monthlyTotal": null },
            "budgetPlan": { "plan": null, "spending": null, "saving": null, "investing": null },
            "goals": { "goals": null }
        })
    );
}

#[tokio::test]
async fn each_step_is_kept_and_the_onboarding_answers_it_as_it_was_sent() {
    let fixture = Fixture::named().await;

    for (path, body) in steps() {
        let response = fixture.put(path, body).await;
        assert_eq!(response.status, 200, "{path}");
    }
    let response = fixture.get("/api/v1/onboarding").await;

    assert_eq!(response.status, 200);
    assert_eq!(
        response.json()["data"],
        json!({
            "progress": { "lastStep": 7, "completedAt": null },
            "preferences": { "displayCurrency": "COP", "cryptos": ["btc", "sol"], "stockInterest": "interested" },
            "institutions": { "institutions": ["nu", "bancolombia"] },
            "income": { "currency": "COP", "net": "4500000.00", "gross": "5200000.50" },
            "fixedExpenses": { "kinds": ["housing", "debt"], "currency": "COP", "monthlyTotal": "1800000.00" },
            "budgetPlan": { "plan": "custom", "spending": 50, "saving": 30, "investing": 20 },
            "goals": { "goals": ["grow_money", "control_spending"] }
        })
    );
}

#[tokio::test]
async fn each_part_of_the_onboarding_is_a_body_its_step_accepts() {
    let fixture = Fixture::named().await;
    fixture
        .put(
            "/api/v1/onboarding/budget-plan",
            json!({ "plan": "balanced" }),
        )
        .await;
    for (path, body) in steps() {
        if !path.ends_with("budget-plan") {
            fixture.put(path, body).await;
        }
    }
    let onboarding = fixture.get("/api/v1/onboarding").await.json()["data"].clone();

    for (part, path) in [
        ("preferences", "/api/v1/onboarding/preferences"),
        ("institutions", "/api/v1/onboarding/institutions"),
        ("income", "/api/v1/onboarding/income"),
        ("fixedExpenses", "/api/v1/onboarding/fixed-expenses"),
        ("budgetPlan", "/api/v1/onboarding/budget-plan"),
        ("goals", "/api/v1/onboarding/goals"),
    ] {
        let response = fixture.put(path, onboarding[part].clone()).await;
        assert_eq!(response.status, 200, "{part}");
    }
    assert_eq!(
        fixture.get("/api/v1/onboarding").await.json()["data"],
        onboarding
    );
}

#[tokio::test]
async fn a_fixed_plan_answers_its_plan_without_its_split() {
    let fixture = Fixture::named().await;

    let saved = fixture
        .put("/api/v1/onboarding/budget-plan", json!({ "plan": "saver" }))
        .await;
    let onboarding = fixture.get("/api/v1/onboarding").await;

    assert_eq!(saved.status, 200);
    assert_eq!(
        onboarding.json()["data"]["budgetPlan"],
        json!({ "plan": "saver", "spending": null, "saving": null, "investing": null })
    );
}

#[tokio::test]
async fn a_skip_clears_a_step_and_moves_the_progress() {
    let fixture = Fixture::named().await;
    fixture
        .put(
            "/api/v1/onboarding/income",
            json!({ "currency": "COP", "net": "100" }),
        )
        .await;

    let skipped = fixture.put("/api/v1/onboarding/income", json!({})).await;
    let onboarding = fixture.get("/api/v1/onboarding").await;

    assert_eq!(skipped.status, 200);
    assert_eq!(
        skipped.json()["data"],
        json!({ "lastStep": 4, "completedAt": null })
    );
    assert_eq!(
        onboarding.json()["data"]["income"],
        json!({ "currency": null, "net": null, "gross": null })
    );
}

#[tokio::test]
async fn an_empty_list_is_an_answer_of_none() {
    let fixture = Fixture::named().await;

    let saved = fixture
        .put(
            "/api/v1/onboarding/institutions",
            json!({ "institutions": [] }),
        )
        .await;
    let onboarding = fixture.get("/api/v1/onboarding").await;

    assert_eq!(saved.status, 200);
    assert_eq!(
        onboarding.json()["data"]["institutions"],
        json!({ "institutions": [] })
    );
}

#[tokio::test]
async fn every_step_and_the_completion_before_the_name_answer_name_required() {
    let fixture = Fixture::new();

    for (path, body) in steps() {
        let response = fixture.put(path, body).await;
        assert_error(&response, 409, "ONBOARDING_NAME_REQUIRED");
    }
    let completed = fixture
        .send("POST", "/api/v1/onboarding/complete", None)
        .await;

    assert_error(&completed, 409, "ONBOARDING_NAME_REQUIRED");
    assert!(!fixture.fakes.store.holds(fixture.user));
}

#[tokio::test]
async fn the_completion_answers_its_time() {
    let fixture = Fixture::named().await;

    let response = fixture
        .send("POST", "/api/v1/onboarding/complete", None)
        .await;

    assert_eq!(response.status, 200);
    assert_eq!(
        response.json()["data"],
        json!({ "lastStep": 1, "completedAt": EPOCH })
    );
}

#[tokio::test]
async fn a_currency_off_the_list_is_not_accepted_on_every_body_that_takes_one() {
    let fixture = Fixture::named().await;

    for (path, body, key) in [
        (
            "/api/v1/onboarding/preferences",
            json!({ "displayCurrency": "GBP" }),
            "displayCurrency",
        ),
        (
            "/api/v1/onboarding/income",
            json!({ "currency": "GBP", "net": "100" }),
            "currency",
        ),
        (
            "/api/v1/onboarding/fixed-expenses",
            json!({ "kinds": [], "currency": "GBP", "monthlyTotal": "100" }),
            "currency",
        ),
        (
            "/api/v1/settings/display-currency",
            json!({ "displayCurrency": "GBP" }),
            "displayCurrency",
        ),
    ] {
        let response = fixture.put(path, body).await;
        assert_fields(&response, &json!({ key: [IS_NOT_ACCEPTED] }));
    }
}

#[tokio::test]
async fn a_code_outside_its_catalog_is_not_accepted_at_its_field_or_item() {
    let fixture = Fixture::named().await;

    let response = fixture
        .put(
            "/api/v1/onboarding/preferences",
            json!({ "displayCurrency": "usd", "cryptos": ["btc", "doge"], "stockInterest": "maybe" }),
        )
        .await;

    assert_fields(
        &response,
        &json!({
            "displayCurrency": [IS_NOT_ACCEPTED],
            "cryptos[1]": [IS_NOT_ACCEPTED],
            "stockInterest": [IS_NOT_ACCEPTED]
        }),
    );
}

#[tokio::test]
async fn a_code_twice_in_a_list_is_refused_at_the_later_one() {
    let fixture = Fixture::named().await;

    for (path, body, key) in [
        (
            "/api/v1/onboarding/preferences",
            json!({ "cryptos": ["btc", "eth", "btc"] }),
            "cryptos[2]",
        ),
        (
            "/api/v1/onboarding/institutions",
            json!({ "institutions": ["nu", "nu"] }),
            "institutions[1]",
        ),
        (
            "/api/v1/onboarding/fixed-expenses",
            json!({ "kinds": ["debt", "health", "debt"], "currency": "COP", "monthlyTotal": "1" }),
            "kinds[2]",
        ),
        (
            "/api/v1/onboarding/goals",
            json!({ "goals": ["grow_money", "grow_money"] }),
            "goals[1]",
        ),
    ] {
        let response = fixture.put(path, body).await;
        assert_fields(&response, &json!({ key: [IS_NOT_VALID] }));
    }
}

#[tokio::test]
async fn an_unknown_item_of_each_list_is_not_accepted() {
    let fixture = Fixture::named().await;

    for (path, body, key) in [
        (
            "/api/v1/onboarding/institutions",
            json!({ "institutions": ["nu", "chase"] }),
            "institutions[1]",
        ),
        (
            "/api/v1/onboarding/fixed-expenses",
            json!({ "kinds": ["rent"], "currency": "COP", "monthlyTotal": "1" }),
            "kinds[0]",
        ),
        (
            "/api/v1/onboarding/goals",
            json!({ "goals": ["get_rich"] }),
            "goals[0]",
        ),
    ] {
        let response = fixture.put(path, body).await;
        assert_fields(&response, &json!({ key: [IS_NOT_ACCEPTED] }));
    }
}

#[tokio::test]
async fn an_income_requires_its_currency_and_net_once_any_field_is_answered() {
    let fixture = Fixture::named().await;

    let response = fixture
        .put("/api/v1/onboarding/income", json!({ "gross": "100" }))
        .await;

    assert_fields(
        &response,
        &json!({ "currency": [IS_REQUIRED], "net": [IS_REQUIRED] }),
    );
}

#[tokio::test]
async fn an_income_names_every_field_it_breaks_at_once() {
    let fixture = Fixture::named().await;

    let response = fixture
        .put(
            "/api/v1/onboarding/income",
            json!({ "currency": "GBP", "net": "0", "gross": "1.234" }),
        )
        .await;

    assert_fields(
        &response,
        &json!({
            "currency": [IS_NOT_ACCEPTED],
            "net": [IS_NOT_VALID],
            "gross": [IS_NOT_VALID]
        }),
    );
}

#[tokio::test]
async fn an_amount_in_the_wrong_form_or_not_above_zero_is_not_valid() {
    let fixture = Fixture::named().await;

    for net in ["-5", "0.00", "1,000", "1e3", "", "1234567890123456789"] {
        let response = fixture
            .put(
                "/api/v1/onboarding/income",
                json!({ "currency": "COP", "net": net }),
            )
            .await;
        assert_fields(&response, &json!({ "net": [IS_NOT_VALID] }));
    }
}

#[tokio::test]
async fn a_gross_under_the_net_is_not_valid() {
    let fixture = Fixture::named().await;

    let response = fixture
        .put(
            "/api/v1/onboarding/income",
            json!({ "currency": "COP", "net": "200", "gross": "199.99" }),
        )
        .await;

    assert_fields(&response, &json!({ "gross": [IS_NOT_VALID] }));
}

#[tokio::test]
async fn fixed_expenses_require_each_field_missing_once_any_is_answered() {
    let fixture = Fixture::named().await;

    for (body, missing) in [
        (json!({ "kinds": [] }), json!(["currency", "monthlyTotal"])),
        (
            json!({ "currency": "COP", "monthlyTotal": "10" }),
            json!(["kinds"]),
        ),
        (
            json!({ "monthlyTotal": "10" }),
            json!(["currency", "kinds"]),
        ),
    ] {
        let response = fixture.put("/api/v1/onboarding/fixed-expenses", body).await;
        let fields: serde_json::Map<String, Value> = missing
            .as_array()
            .unwrap()
            .iter()
            .map(|key| (key.as_str().unwrap().to_owned(), json!([IS_REQUIRED])))
            .collect();
        assert_fields(&response, &Value::Object(fields));
    }
}

#[tokio::test]
async fn fixed_expenses_name_every_field_they_break_at_once() {
    let fixture = Fixture::named().await;

    let response = fixture
        .put(
            "/api/v1/onboarding/fixed-expenses",
            json!({ "kinds": ["rent", "debt"], "currency": "EURO", "monthlyTotal": "-1" }),
        )
        .await;

    assert_fields(
        &response,
        &json!({
            "kinds[0]": [IS_NOT_ACCEPTED],
            "currency": [IS_NOT_ACCEPTED],
            "monthlyTotal": [IS_NOT_VALID]
        }),
    );
}

#[tokio::test]
async fn a_budget_plan_keys_each_rule_at_its_shares() {
    let fixture = Fixture::named().await;

    for (body, fields) in [
        (
            json!({ "plan": "balanced", "spending": 60, "investing": 15 }),
            json!({ "spending": [IS_NOT_VALID], "investing": [IS_NOT_VALID] }),
        ),
        (json!({ "saving": 30 }), json!({ "plan": [IS_REQUIRED] })),
        (
            json!({ "plan": "custom", "spending": 60, "saving": 40 }),
            json!({ "investing": [IS_REQUIRED] }),
        ),
        (
            json!({ "plan": "custom", "spending": 62, "saving": 20, "investing": 18 }),
            json!({ "spending": [IS_NOT_VALID], "investing": [IS_NOT_VALID] }),
        ),
        (
            json!({ "plan": "custom", "spending": 65, "saving": 20, "investing": 15 }),
            json!({ "spending": [IS_NOT_VALID] }),
        ),
        (
            json!({ "plan": "custom", "spending": 60, "saving": 20, "investing": 15 }),
            json!({
                "spending": [IS_NOT_VALID],
                "saving": [IS_NOT_VALID],
                "investing": [IS_NOT_VALID]
            }),
        ),
        (
            json!({ "plan": "lavish" }),
            json!({ "plan": [IS_NOT_ACCEPTED] }),
        ),
    ] {
        let response = fixture.put("/api/v1/onboarding/budget-plan", body).await;
        assert_fields(&response, &fields);
    }
}

#[tokio::test]
async fn goals_take_one_to_four() {
    let fixture = Fixture::named().await;

    let four = fixture
        .put(
            "/api/v1/onboarding/goals",
            json!({ "goals": ["control_spending", "save_for_goal", "grow_money", "get_out_of_debt"] }),
        )
        .await;

    assert_eq!(four.status, 200);
    for goals in [
        json!([]),
        json!([
            "control_spending",
            "save_for_goal",
            "grow_money",
            "get_out_of_debt",
            "grow_money"
        ]),
    ] {
        let response = fixture
            .put("/api/v1/onboarding/goals", json!({ "goals": goals }))
            .await;
        assert_fields(&response, &json!({ "goals": [IS_NOT_VALID] }));
    }
}

#[tokio::test]
async fn too_many_goals_are_refused_before_an_unknown_one() {
    let fixture = Fixture::named().await;

    let response = fixture
        .put(
            "/api/v1/onboarding/goals",
            json!({ "goals": ["control_spending", "save_for_goal", "grow_money", "get_out_of_debt", "get_rich"] }),
        )
        .await;

    assert_fields(&response, &json!({ "goals": [IS_NOT_VALID] }));
}

// A body of 1 MiB holds about 200,000 empty strings: one key each would answer megabytes.
#[tokio::test]
async fn a_list_longer_than_its_catalog_names_the_list_alone() {
    let fixture = Fixture::named().await;
    let long = json!(vec![""; 10_000]);

    for (path, body, key) in [
        (
            "/api/v1/onboarding/preferences",
            json!({ "cryptos": long }),
            "cryptos",
        ),
        (
            "/api/v1/onboarding/institutions",
            json!({ "institutions": long }),
            "institutions",
        ),
        (
            "/api/v1/onboarding/fixed-expenses",
            json!({ "kinds": long, "currency": "COP", "monthlyTotal": "1" }),
            "kinds",
        ),
        (
            "/api/v1/onboarding/goals",
            json!({ "goals": long }),
            "goals",
        ),
    ] {
        let response = fixture.put(path, body).await;
        assert_fields(&response, &json!({ key: [IS_NOT_VALID] }));
    }
}

#[tokio::test]
async fn a_field_no_body_takes_is_a_malformed_request() {
    let fixture = Fixture::named().await;

    for (path, body) in [
        (
            "/api/v1/onboarding/name",
            json!({ "name": "Ana", "risk": "high" }),
        ),
        (
            "/api/v1/onboarding/preferences",
            json!({ "displayCurency": "USD" }),
        ),
        ("/api/v1/onboarding/institutions", json!({ "risk": "high" })),
        (
            "/api/v1/onboarding/income",
            json!({ "currency": "COP", "net": "10", "risk": "high" }),
        ),
        ("/api/v1/onboarding/fixed-expenses", json!({ "kind": [] })),
        (
            "/api/v1/onboarding/budget-plan",
            json!({ "plan": "saver", "risk": "high" }),
        ),
        (
            "/api/v1/onboarding/goals",
            json!({ "goal": ["grow_money"] }),
        ),
        (
            "/api/v1/settings/display-currency",
            json!({ "currency": "USD" }),
        ),
        ("/api/v1/settings/language", json!({ "lang": "es" })),
        (
            "/api/v1/settings/home-period",
            json!({ "period": "seven_days" }),
        ),
        (
            "/api/v1/settings/notifications",
            json!({ "kind": "news", "enabled": true, "channel": "sms" }),
        ),
        (
            "/api/v1/settings/push-token",
            json!({ "token": PUSH_TOKEN, "platform": "ios" }),
        ),
    ] {
        let response = fixture.put(path, body).await;
        assert_error(&response, 400, "MALFORMED_REQUEST");
    }
    let tour = fixture
        .send(
            "POST",
            "/api/v1/settings/tours-seen",
            Some(json!({ "tour": "home", "risk": "high" })),
        )
        .await;
    assert_error(&tour, 400, "MALFORMED_REQUEST");
}

#[tokio::test]
async fn every_route_that_reads_the_store_answers_unavailable_while_it_is_down() {
    let fixture = Fixture::named().await;
    fixture.fakes.store.outage.set(true);
    let mut requests = vec![
        ("GET", "/api/v1/onboarding", None),
        (
            "PUT",
            "/api/v1/onboarding/name",
            Some(json!({ "name": "Ana" })),
        ),
        ("POST", "/api/v1/onboarding/complete", None),
        ("GET", "/api/v1/settings", None),
        (
            "PUT",
            "/api/v1/settings/display-currency",
            Some(json!({ "displayCurrency": "EUR" })),
        ),
        (
            "PUT",
            "/api/v1/settings/language",
            Some(json!({ "language": "en" })),
        ),
        (
            "PUT",
            "/api/v1/settings/home-period",
            Some(json!({ "homePeriod": "thirty_days" })),
        ),
        (
            "PUT",
            "/api/v1/settings/time-zone",
            Some(json!({ "timeZone": "Europe/Madrid" })),
        ),
        (
            "PUT",
            "/api/v1/settings/notifications",
            Some(json!({ "kind": "news", "enabled": true })),
        ),
        (
            "POST",
            "/api/v1/settings/tours-seen",
            Some(json!({ "tour": "home" })),
        ),
    ];
    requests.extend(steps().map(|(path, body)| ("PUT", path, Some(body))));

    for (method, path, body) in requests {
        let response = fixture.send(method, path, body).await;
        assert_error(&response, 503, "SETTINGS_UNAVAILABLE");
    }
}

// The push token's store is a port of its own: while it is down, keeping and forgetting a token
// answer unavailable.
#[tokio::test]
async fn the_push_token_s_routes_answer_unavailable_while_its_store_is_down() {
    let fixture = Fixture::new();
    fixture.fakes.device_tokens.outage.set(true);

    let kept = fixture
        .put(
            "/api/v1/settings/push-token",
            json!({ "token": PUSH_TOKEN }),
        )
        .await;
    let forgotten = fixture
        .send("DELETE", "/api/v1/settings/push-token", None)
        .await;

    assert_error(&kept, 503, "SETTINGS_UNAVAILABLE");
    assert_error(&forgotten, 503, "SETTINGS_UNAVAILABLE");
}

#[tokio::test]
async fn the_name_answers_unavailable_while_the_account_cannot_be_written() {
    let fixture = Fixture::new();
    fixture.fakes.accounts.outage.set(true);

    let response = fixture
        .put("/api/v1/onboarding/name", json!({ "name": "Ana" }))
        .await;

    assert_error(&response, 503, "SETTINGS_UNAVAILABLE");
}

#[tokio::test]
async fn a_new_person_s_settings_answer_the_default_currency_in_force() {
    let fixture = Fixture::new();

    let response = fixture.get("/api/v1/settings").await;

    assert_eq!(response.status, 200);
    assert_eq!(
        response.json()["data"],
        json!({
            "displayCurrency": "USD",
            "language": null,
            "homePeriod": "one_day",
            "timeZone": "America/Bogota",
            "toursSeen": [],
            "notifications": defaults(),
            "onboarding": { "lastStep": 0, "completedAt": null }
        })
    );
}

#[tokio::test]
async fn the_display_currency_is_set_and_cleared_back_to_the_default() {
    let fixture = Fixture::new();

    let set = fixture
        .put(
            "/api/v1/settings/display-currency",
            json!({ "displayCurrency": "COP" }),
        )
        .await;
    let cleared = fixture
        .put(
            "/api/v1/settings/display-currency",
            json!({ "displayCurrency": null }),
        )
        .await;

    assert_eq!(set.status, 200);
    assert_eq!(set.json()["data"]["displayCurrency"], "COP");
    assert_eq!(cleared.status, 200);
    assert_eq!(cleared.json()["data"]["displayCurrency"], "USD");
}

#[tokio::test]
async fn the_language_is_set_and_cleared_back_to_the_phone_s() {
    let fixture = Fixture::new();

    let set = fixture
        .put("/api/v1/settings/language", json!({ "language": "en" }))
        .await;
    let cleared = fixture.put("/api/v1/settings/language", json!({})).await;
    let refused = fixture
        .put("/api/v1/settings/language", json!({ "language": "fr" }))
        .await;

    assert_eq!(set.json()["data"]["language"], "en");
    assert_eq!(cleared.status, 200);
    assert_eq!(cleared.json()["data"]["language"], Value::Null);
    assert_fields(&refused, &json!({ "language": [IS_NOT_ACCEPTED] }));
}

#[tokio::test]
async fn each_period_of_home_is_set_and_null_or_absent_goes_back_to_one_day() {
    let fixture = Fixture::new();

    for code in ["seven_days", "thirty_days", "one_day"] {
        let set = fixture
            .put(
                "/api/v1/settings/home-period",
                json!({ "homePeriod": code }),
            )
            .await;
        assert_eq!(set.status, 200);
        assert_eq!(set.json()["data"]["homePeriod"], code);
    }
    for body in [json!({ "homePeriod": null }), json!({})] {
        let set = fixture
            .put(
                "/api/v1/settings/home-period",
                json!({ "homePeriod": "thirty_days" }),
            )
            .await;
        assert_eq!(set.json()["data"]["homePeriod"], "thirty_days");
        let cleared = fixture.put("/api/v1/settings/home-period", body).await;
        assert_eq!(cleared.status, 200);
        assert_eq!(cleared.json()["data"]["homePeriod"], "one_day");
    }
    let refused = fixture
        .put(
            "/api/v1/settings/home-period",
            json!({ "homePeriod": "one_year" }),
        )
        .await;

    assert_fields(&refused, &json!({ "homePeriod": [IS_NOT_ACCEPTED] }));
    let settings = fixture.get("/api/v1/settings").await;
    assert_eq!(settings.json()["data"]["homePeriod"], "one_day");
}

#[tokio::test]
async fn the_time_zone_is_set_and_null_or_absent_goes_back_to_bogota() {
    const PATH: &str = "/api/v1/settings/time-zone";
    let fixture = Fixture::new();

    for body in [json!({ "timeZone": null }), json!({})] {
        let set = fixture
            .put(PATH, json!({ "timeZone": "Europe/Madrid" }))
            .await;
        assert_eq!(set.status, 200);
        assert_eq!(set.json()["data"]["timeZone"], "Europe/Madrid");
        let cleared = fixture.put(PATH, body).await;
        assert_eq!(cleared.status, 200);
        assert_eq!(cleared.json()["data"]["timeZone"], "America/Bogota");
    }
}

// The body's reader refuses the shape and the store the name: the app meets one field either way.
#[tokio::test]
async fn a_time_zone_malformed_or_unknown_is_refused_at_its_field() {
    let fixture = Fixture::new();

    for (name, message) in [
        ("America Bogota", IS_NOT_VALID),
        ("", IS_NOT_VALID),
        (UNKNOWN_TIME_ZONE, IS_NOT_ACCEPTED),
    ] {
        let refused = fixture
            .put("/api/v1/settings/time-zone", json!({ "timeZone": name }))
            .await;
        assert_fields(&refused, &json!({ "timeZone": [message] }));
    }

    assert!(!fixture.fakes.store.holds(fixture.user));
}

/// The four kinds in their order, each at its default: a new person's switches.
fn defaults() -> Value {
    json!([
        { "kind": "price_alerts", "enabled": true },
        { "kind": "trends", "enabled": true },
        { "kind": "news", "enabled": false },
        { "kind": "goals", "enabled": true }
    ])
}

#[tokio::test]
async fn a_switch_moved_is_answered_beside_the_other_kinds_and_read_back() {
    let fixture = Fixture::new();

    let news = fixture
        .put(
            "/api/v1/settings/notifications",
            json!({ "kind": "news", "enabled": true }),
        )
        .await;
    let price_alerts = fixture
        .put(
            "/api/v1/settings/notifications",
            json!({ "kind": "price_alerts", "enabled": false }),
        )
        .await;
    let settings = fixture.get("/api/v1/settings").await;

    assert_eq!(news.status, 200);
    assert_eq!(
        news.json()["data"]["notifications"],
        json!([
            { "kind": "price_alerts", "enabled": true },
            { "kind": "trends", "enabled": true },
            { "kind": "news", "enabled": true },
            { "kind": "goals", "enabled": true }
        ])
    );
    let moved = json!([
        { "kind": "price_alerts", "enabled": false },
        { "kind": "trends", "enabled": true },
        { "kind": "news", "enabled": true },
        { "kind": "goals", "enabled": true }
    ]);
    assert_eq!(price_alerts.json()["data"]["notifications"], moved);
    assert_eq!(settings.json()["data"]["notifications"], moved);
}

// A switch has two positions, so `null` means nothing: both fields are required (BAR-97 spec
// §3.14; BAR-31 plan S12).
#[tokio::test]
async fn a_switch_requires_a_kind_of_the_four_and_its_position() {
    let fixture = Fixture::new();

    for (body, fields) in [
        (
            json!({}),
            json!({ "kind": [IS_REQUIRED], "enabled": [IS_REQUIRED] }),
        ),
        (
            json!({ "kind": null, "enabled": true }),
            json!({ "kind": [IS_REQUIRED] }),
        ),
        (
            json!({ "kind": "news" }),
            json!({ "enabled": [IS_REQUIRED] }),
        ),
        (
            json!({ "kind": "news", "enabled": null }),
            json!({ "enabled": [IS_REQUIRED] }),
        ),
        (
            json!({ "kind": "sms", "enabled": true }),
            json!({ "kind": [IS_NOT_ACCEPTED] }),
        ),
        (
            json!({ "kind": "sms" }),
            json!({ "kind": [IS_NOT_ACCEPTED], "enabled": [IS_REQUIRED] }),
        ),
        (
            json!({ "kind": 1, "enabled": true }),
            json!({ "kind": ["expected a string"] }),
        ),
        (
            json!({ "kind": "news", "enabled": "yes" }),
            json!({ "enabled": ["expected a boolean"] }),
        ),
    ] {
        let response = fixture.put("/api/v1/settings/notifications", body).await;
        assert_fields(&response, &fields);
    }
    let settings = fixture.get("/api/v1/settings").await;
    assert_eq!(settings.json()["data"]["notifications"], defaults());
}

#[tokio::test]
async fn a_tour_seen_twice_is_kept_once() {
    let fixture = Fixture::new();

    for _ in 0..2 {
        let response = fixture
            .send(
                "POST",
                "/api/v1/settings/tours-seen",
                Some(json!({ "tour": "markets" })),
            )
            .await;
        assert_eq!(response.status, 200);
        assert_eq!(response.json()["data"], Value::Null);
    }
    let settings = fixture.get("/api/v1/settings").await;

    assert_eq!(settings.json()["data"]["toursSeen"], json!(["markets"]));
}

#[tokio::test]
async fn a_tour_is_required_and_from_its_catalog() {
    let fixture = Fixture::new();

    let missing = fixture
        .send("POST", "/api/v1/settings/tours-seen", Some(json!({})))
        .await;
    let unknown = fixture
        .send(
            "POST",
            "/api/v1/settings/tours-seen",
            Some(json!({ "tour": "casino" })),
        )
        .await;

    assert_fields(&missing, &json!({ "tour": [IS_REQUIRED] }));
    assert_fields(&unknown, &json!({ "tour": [IS_NOT_ACCEPTED] }));
}

fn session() -> SessionId {
    SessionId::parse(SESSION).unwrap()
}

/// Whether the answer's body holds `text` anywhere.
fn quotes(response: &TestResponse, text: &str) -> bool {
    String::from_utf8_lossy(response.bytes()).contains(text)
}

// A token is kept for the session that asks, the token's user its own, at the time of the clock;
// the answer holds nothing, the token least of all (BAR-97 spec §3.15; BAR-31 plan S12).
#[tokio::test]
async fn a_push_token_in_either_form_is_kept_for_the_asking_session() {
    let fixture = Fixture::new();
    let longest = format!("ExpoPushToken[{}]", "a".repeat(185));
    assert_eq!(longest.len(), 200);

    for token in [PUSH_TOKEN, "ExpoPushToken[b-1_c.d:e]", longest.as_str()] {
        let response = fixture
            .put("/api/v1/settings/push-token", json!({ "token": token }))
            .await;

        assert_eq!(response.status, 200, "{}", response.json());
        assert_eq!(response.json()["data"], Value::Null);
        assert!(!quotes(&response, token));
        let kept = fixture.fakes.device_tokens.kept(session()).unwrap();
        assert_eq!(
            (kept.user, kept.token.as_str(), kept.updated_at),
            (fixture.user, token, fixture.fakes.clock.now())
        );
    }
}

// Forgetting removes the session's token, and a session with none answers the same.
#[tokio::test]
async fn a_push_token_forgotten_is_gone_and_forgetting_it_again_answers_the_same() {
    let fixture = Fixture::new();
    let kept = fixture
        .put(
            "/api/v1/settings/push-token",
            json!({ "token": PUSH_TOKEN }),
        )
        .await;
    assert_eq!(kept.status, 200, "{}", kept.json());

    for _ in 0..2 {
        let response = fixture
            .send("DELETE", "/api/v1/settings/push-token", None)
            .await;

        assert_eq!(response.status, 200, "{}", response.json());
        assert_eq!(response.json()["data"], Value::Null);
        assert!(fixture.fakes.device_tokens.kept(session()).is_none());
    }
}

// The token is required and in one of R1's two forms; a refusal names the field alone, never
// quotes what was sent, and keeps nothing (BAR-31 plan R1).
#[tokio::test]
async fn a_push_token_is_required_and_in_one_of_its_two_forms() {
    let fixture = Fixture::new();
    let too_long = format!("ExponentPushToken[{}]", "a".repeat(182));
    assert_eq!(too_long.len(), 201);
    let mut refused = vec![
        (json!({}), IS_REQUIRED),
        (json!({ "token": null }), IS_REQUIRED),
        (json!({ "token": 5 }), "expected a string"),
    ];
    for text in [
        "ExponentPushToken",
        "ExponentPushToken[]",
        "ExponentPushToken[xxxx yyyy]",
        "ExponentPushToken[xxxx]tail",
        " ExponentPushToken[xxxx]",
        "0193a5b8-7c2e-7d4f-8a1b-000000000001",
        too_long.as_str(),
    ] {
        refused.push((json!({ "token": text }), IS_NOT_VALID));
    }

    for (body, message) in refused {
        let sent = body["token"].as_str().map(ToOwned::to_owned);
        let response = fixture.put("/api/v1/settings/push-token", body).await;

        assert_fields(&response, &json!({ "token": [message] }));
        if let Some(sent) = sent {
            assert!(!quotes(&response, &sent), "{sent}");
        }
    }
    assert!(fixture.fakes.device_tokens.kept(session()).is_none());
}

#[tokio::test]
async fn the_options_answer_each_catalog_in_order() {
    let fixture = Fixture::new();

    let response = fixture.get("/api/v1/options").await;

    assert_eq!(response.status, 200);
    assert_eq!(
        response.json()["data"],
        json!({
            "currencies": ["COP", "USD", "EUR", "VES"],
            "defaultDisplayCurrency": "USD",
            "cryptos": [
                { "code": "btc", "ticker": "BTC" },
                { "code": "eth", "ticker": "ETH" },
                { "code": "usdt", "ticker": "USDT" },
                { "code": "usdc", "ticker": "USDC" },
                { "code": "sol", "ticker": "SOL" },
                { "code": "other", "ticker": null }
            ],
            "stockInterests": ["already_invest", "interested", "not_now"],
            "institutions": [
                { "code": "bancolombia", "group": "bank", "name": "Bancolombia" },
                { "code": "davivienda", "group": "bank", "name": "Davivienda" },
                { "code": "banco_de_bogota", "group": "bank", "name": "Banco de Bogotá" },
                { "code": "bbva", "group": "bank", "name": "BBVA" },
                { "code": "scotiabank_colpatria", "group": "bank", "name": "Scotiabank Colpatria" },
                { "code": "nu", "group": "neobank_or_wallet", "name": "Nu" },
                { "code": "nequi", "group": "neobank_or_wallet", "name": "Nequi" },
                { "code": "daviplata", "group": "neobank_or_wallet", "name": "Daviplata" },
                { "code": "lulo_bank", "group": "neobank_or_wallet", "name": "Lulo Bank" },
                { "code": "rappipay", "group": "neobank_or_wallet", "name": "RappiPay" },
                { "code": "binance", "group": "exchange_or_broker", "name": "Binance" },
                { "code": "bitso", "group": "exchange_or_broker", "name": "Bitso" },
                { "code": "buda", "group": "exchange_or_broker", "name": "Buda" },
                { "code": "trii", "group": "exchange_or_broker", "name": "trii" },
                { "code": "other", "group": "other", "name": null }
            ],
            "expenseKinds": [
                "housing", "utilities", "groceries", "transport", "internet_and_phone", "health",
                "education", "debt", "subscriptions", "insurance", "other"
            ],
            "budgetPlans": [
                { "code": "balanced", "spending": 60, "saving": 25, "investing": 15 },
                { "code": "saver", "spending": 55, "saving": 35, "investing": 10 },
                { "code": "investor", "spending": 55, "saving": 15, "investing": 30 },
                { "code": "custom", "spending": null, "saving": null, "investing": null }
            ],
            "goals": ["control_spending", "save_for_goal", "grow_money", "get_out_of_debt"],
            "languages": ["es", "en"],
            "homePeriods": ["one_day", "seven_days", "thirty_days"],
            "tours": ["home", "markets", "indicators", "news", "capital", "goals"]
        })
    );
}

fn operation<'a>(document: &'a OpenApi, path: &str, method: HttpMethod) -> &'a Operation {
    document.paths.get_path_operation(path, method).unwrap()
}

/// The codes an operation lists, in order, its tag, and the statuses it documents.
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
    let read = (
        json!([
            "PERMISSION_DENIED",
            "RATE_LIMITED",
            "SETTINGS_UNAVAILABLE",
            "TOKEN_EXPIRED",
            "UNAUTHENTICATED"
        ]),
        json!(["200", "401", "403", "429", "503"]),
    );
    let write = (
        json!([
            "PERMISSION_DENIED",
            "RATE_LIMITED",
            "SETTINGS_UNAVAILABLE",
            "TOKEN_EXPIRED",
            "UNAUTHENTICATED",
            "VALIDATION_FAILED"
        ]),
        json!(["200", "401", "403", "422", "429", "503"]),
    );
    let step = (
        json!([
            "ONBOARDING_NAME_REQUIRED",
            "PERMISSION_DENIED",
            "RATE_LIMITED",
            "SETTINGS_UNAVAILABLE",
            "TOKEN_EXPIRED",
            "UNAUTHENTICATED",
            "VALIDATION_FAILED"
        ]),
        json!(["200", "401", "403", "409", "422", "429", "503"]),
    );
    let complete = (
        json!([
            "ONBOARDING_NAME_REQUIRED",
            "PERMISSION_DENIED",
            "RATE_LIMITED",
            "SETTINGS_UNAVAILABLE",
            "TOKEN_EXPIRED",
            "UNAUTHENTICATED"
        ]),
        json!(["200", "401", "403", "409", "429", "503"]),
    );
    let options = (
        json!([
            "PERMISSION_DENIED",
            "RATE_LIMITED",
            "TOKEN_EXPIRED",
            "UNAUTHENTICATED"
        ]),
        json!(["200", "401", "403", "429"]),
    );
    let mut expected = vec![
        ("/api/v1/onboarding", HttpMethod::Get, read.clone()),
        ("/api/v1/onboarding/name", HttpMethod::Put, write.clone()),
        (
            "/api/v1/onboarding/complete",
            HttpMethod::Post,
            complete.clone(),
        ),
        ("/api/v1/settings", HttpMethod::Get, read.clone()),
        (
            "/api/v1/settings/display-currency",
            HttpMethod::Put,
            write.clone(),
        ),
        ("/api/v1/settings/language", HttpMethod::Put, write.clone()),
        (
            "/api/v1/settings/home-period",
            HttpMethod::Put,
            write.clone(),
        ),
        ("/api/v1/settings/time-zone", HttpMethod::Put, write.clone()),
        (
            "/api/v1/settings/notifications",
            HttpMethod::Put,
            write.clone(),
        ),
        (
            "/api/v1/settings/tours-seen",
            HttpMethod::Post,
            write.clone(),
        ),
        (
            "/api/v1/settings/push-token",
            HttpMethod::Put,
            write.clone(),
        ),
        (
            "/api/v1/settings/push-token",
            HttpMethod::Delete,
            read.clone(),
        ),
        ("/api/v1/options", HttpMethod::Get, options.clone()),
    ];
    expected.extend(steps().map(|(path, _)| (path, HttpMethod::Put, step.clone())));

    for (path, method, (codes, statuses)) in expected {
        assert_eq!(
            codes_and_statuses(document, path, method),
            json!({ "codes": codes, "tag": ["settings"], "statuses": statuses }),
            "{path}"
        );
    }
    assert_eq!(metadata_problems(document), Vec::<String>::new());
}

#[test]
fn the_schemas_keep_the_names_of_the_spec_and_the_plan() {
    let fixture = Fixture::new();
    let schemas = &fixture.app.openapi().components.as_ref().unwrap().schemas;

    for name in [
        "Onboarding",
        "OnboardingProgress",
        "OnboardingName",
        "OnboardingPreferences",
        "OnboardingInstitutions",
        "OnboardingIncome",
        "OnboardingFixedExpenses",
        "OnboardingBudgetPlan",
        "OnboardingGoals",
        "Settings",
        "SettingsDisplayCurrency",
        "SettingsLanguage",
        "SettingsHomePeriod",
        "SettingsTimeZone",
        "SettingsNotification",
        "NotificationSetting",
        "SettingsTourSeen",
        "SettingsPushToken",
        "Options",
        "OptionCrypto",
        "OptionInstitution",
        "OptionBudgetPlan",
    ] {
        assert!(schemas.contains_key(name), "{name}");
    }
}

// Both fields of a switch are required and never `null`, in the body and in the answer, though the
// body reads each as an `Option` to name every one missing at once.
#[test]
fn a_switch_s_schemas_require_its_kind_and_its_position() {
    let fixture = Fixture::new();
    let document = serde_json::to_value(fixture.app.openapi()).unwrap();
    let schemas = &document["components"]["schemas"];

    for schema in ["SettingsNotification", "NotificationSetting"] {
        assert_eq!(
            schemas[schema]["required"],
            json!(["kind", "enabled"]),
            "{schema}"
        );
        for (field, kind) in [("kind", "string"), ("enabled", "boolean")] {
            assert_eq!(
                schemas[schema]["properties"][field]["type"],
                json!(kind),
                "{schema}.{field}"
            );
        }
    }
    assert_eq!(
        schemas["Settings"]["properties"]["notifications"]["items"]["$ref"],
        "#/components/schemas/NotificationSetting"
    );
}

// The token is required and never `null`, though the body reads it as an `Option` so that `null`
// answers `is required` as a missing token does.
#[test]
fn the_push_token_s_schema_requires_its_token() {
    let fixture = Fixture::new();
    let document = serde_json::to_value(fixture.app.openapi()).unwrap();
    let schema = &document["components"]["schemas"]["SettingsPushToken"];

    assert_eq!(schema["required"], json!(["token"]));
    assert_eq!(schema["properties"]["token"]["type"], json!("string"));
    assert_eq!(schema["properties"]["token"]["maxLength"], json!(200));
}

// `max_items` takes a literal alone, so this test holds each to its catalog.
#[test]
fn each_list_s_schema_bounds_its_items_as_its_body_does() {
    let fixture = Fixture::new();
    let document = serde_json::to_value(fixture.app.openapi()).unwrap();
    let schemas = &document["components"]["schemas"];

    for (schema, field, most) in [
        ("OnboardingPreferences", "cryptos", Crypto::ALL.len()),
        (
            "OnboardingInstitutions",
            "institutions",
            Institution::ALL.len(),
        ),
        ("OnboardingFixedExpenses", "kinds", ExpenseKind::ALL.len()),
        ("OnboardingGoals", "goals", Goals::MAX),
    ] {
        assert_eq!(
            schemas[schema]["properties"][field]["maxItems"],
            json!(most),
            "{schema}.{field}"
        );
    }
}
