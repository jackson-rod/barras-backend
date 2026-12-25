//! The routes of budgets (BAR-43 spec §3.6, §3.14), over the module's use cases on its fakes: each
//! answers its shape in camelCase, a body that breaks a rule names every field it breaks at once,
//! each of the module's codes answers its status, and another person's id answers as none.

use std::sync::Arc;

use barras_budgets::domain::budget::{BudgetCategory, CategoryId};
use barras_budgets::domain::spending::{CategorySpent, CurrencySpent};
use barras_budgets::domain::start::{Declared, DeclaredIncome};
use barras_budgets::testing::Fakes;
use barras_kernel::{
    Clock, Currency, Entitlements, ExpenseCategory, Figure, FixedTokens, Principal, Role,
    SessionId, UserId,
};
use rust_decimal::Decimal;
use serde_json::{Value, json};
use time::Duration;

use super::support::{assert_error, fixture_metrics};
use crate::testing::{TestClient, TestRequest, TestResponse};
use crate::{BudgetsUseCases, HttpApp, budgets_routes, metadata_problems};

const TOKEN: &str = "token-of-the-fixture";
const OTHER_TOKEN: &str = "token-of-another-person";

/// An id that names nothing.
const UNKNOWN_ID: &str = "0193a5b8-7c2e-7d4f-8a1b-3c5d7e9f0a1b";

/// The app of the routes over the fakes, which a test steers, as `user`, its person.
struct Fixture {
    user: UserId,
    fakes: Fakes,
    app: HttpApp,
    client: TestClient,
}

impl Fixture {
    fn new() -> Self {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let principal = |user_id| Principal {
            user_id,
            session_id: SessionId::generate(),
            role: Role::Trader,
            entitlements: Entitlements::lite(),
            expires_at: fakes.clock.now() + Duration::minutes(15),
            signed_in_at: None,
        };
        let tokens = FixedTokens::new()
            .with(TOKEN, principal(user))
            .with(OTHER_TOKEN, principal(UserId::generate()));
        let clock: Arc<dyn Clock> = fakes.clock.clone();
        let app = HttpApp::builder(fixture_metrics())
            .routes(budgets_routes(use_cases(&fakes)))
            .authentication(Arc::new(tokens), clock)
            .build()
            .unwrap();
        let client = TestClient::new(&app);
        Self {
            user,
            fakes,
            app,
            client,
        }
    }

    async fn send(
        &self,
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
        self.client.send(request).await
    }

    async fn post(&self, body: Value) -> TestResponse {
        self.send("POST", "/budgets", TOKEN, Some(body)).await
    }
}

fn use_cases(fakes: &Fakes) -> BudgetsUseCases {
    BudgetsUseCases {
        list: fakes.list_budgets(),
        start: fakes.get_start(),
        create: fakes.create_budget(),
        update: fakes.update_budget(),
        delete: fakes.delete_budget(),
    }
}

fn on_groceries() -> Value {
    json!({
        "category": { "code": "groceries" },
        "period": "month",
        "limit": "200",
        "currency": "COP"
    })
}

fn figure(units: i64) -> Figure {
    Figure::of_sum(Decimal::from(units)).unwrap()
}

/// `units` spent on groceries, in `currency`.
fn groceries(currency: Currency, units: i64) -> CurrencySpent {
    CurrencySpent {
        currency,
        total: figure(units),
        by_category: vec![CategorySpent {
            category: BudgetCategory::Default(ExpenseCategory::Groceries),
            amount: figure(units),
        }],
    }
}

#[tokio::test]
async fn a_budget_is_created_listed_changed_and_deleted() {
    let fixture = Fixture::new();
    fixture.fakes.spending.change(fixture.user, |spending| {
        spending.month.converted = vec![groceries(Currency::COP, 250)];
        spending.month.unconverted = vec![groceries(Currency::VES, 3)];
    });

    let created = fixture.post(on_groceries()).await;
    assert_eq!(created.status, 201);
    let mut budget = created.json()["data"].take();
    let id = budget["id"].as_str().unwrap().to_owned();
    let expected = json!({
        "id": id,
        "category": { "code": "groceries", "id": null },
        "period": "month",
        "limit": "200.00",
        "currency": "COP",
        "progress": {
            "spent": "250.00",
            "remaining": "-50.00",
            "percent": "125.00",
            "unconverted": [{ "currency": "VES", "amount": "3.00" }]
        }
    });
    assert_eq!(budget, expected);

    let listed = fixture.send("GET", "/budgets", TOKEN, None).await;
    assert_eq!(listed.status, 200);
    assert_eq!(
        listed.json()["data"],
        json!({
            "month": { "first": "2026-12-01", "last": "2026-12-31" },
            "week": { "first": "2026-12-21", "last": "2026-12-27" },
            "budgets": [expected],
            "sources": [{
                "source": "The bank",
                "text": "Rates of the bank",
                "link": "https://bank.example"
            }]
        })
    );

    // In a currency without every rate its month needs: no progress.
    let path = format!("/budgets/{id}");
    let change = json!({ "limit": "5.5", "currency": "USD" });
    let changed = fixture.send("PUT", &path, TOKEN, Some(change)).await;
    assert_eq!(changed.status, 200);
    budget["limit"] = json!("5.50");
    budget["currency"] = json!("USD");
    budget["progress"] = Value::Null;
    assert_eq!(changed.json()["data"], budget);

    let deleted = fixture.send("DELETE", &path, TOKEN, None).await;
    assert_eq!(
        (deleted.status, &deleted.json()["data"]),
        (200, &Value::Null)
    );
    let again = fixture.send("DELETE", &path, TOKEN, None).await;
    assert_error(&again, 404, "BUDGET_NOT_FOUND");
}

#[tokio::test]
async fn a_category_is_a_code_an_id_or_none_for_all_expenses() {
    let fixture = Fixture::new();
    let pets = CategoryId::generate();
    fixture.fakes.categories.add(fixture.user, pets);
    let with = |category: Option<Value>| {
        let mut body = on_groceries();
        match category {
            Some(category) => body["category"] = category,
            None => {
                body.as_object_mut().unwrap().remove("category");
            }
        }
        body
    };
    let own = json!({ "id": pets.to_string() });
    let created = fixture.post(with(Some(own))).await;
    assert_eq!(created.status, 201);
    let category = json!({ "code": null, "id": pets.to_string() });
    assert_eq!(created.json()["data"]["category"], category);

    let total = fixture.post(with(None)).await;
    assert_eq!(total.status, 201);
    assert_eq!(total.json()["data"]["category"], Value::Null);
    // `null` says the same as nothing.
    let again = fixture.post(with(Some(Value::Null))).await;
    assert_error(&again, 409, "BUDGET_EXISTS");

    let unknown = fixture.post(with(Some(json!({ "id": UNKNOWN_ID })))).await;
    assert_error(&unknown, 404, "CATEGORY_NOT_FOUND");
}

#[tokio::test]
async fn a_body_names_every_field_that_breaks_its_rule() {
    let fixture = Fixture::new();
    let refused = |body: Value| async {
        let response = fixture.post(body).await;
        assert_error(&response, 422, "VALIDATION_FAILED");
        response.json()["error"]["fields"].take()
    };
    let (required, accepted, valid) = (
        json!(["is required"]),
        json!(["is not one of the accepted values"]),
        json!(["is not valid"]),
    );
    assert_eq!(
        refused(json!({})).await,
        json!({ "period": required, "limit": required, "currency": required })
    );
    let wrong = json!({
        "category": { "code": "salary" },
        "period": "year",
        "limit": "0",
        "currency": "XXX"
    });
    assert_eq!(
        refused(wrong).await,
        json!({
            "category.code": accepted,
            "period": accepted,
            "limit": valid,
            "currency": accepted
        })
    );
    for (category, key) in [
        (json!({}), "category"),
        (json!({ "code": "groceries", "id": UNKNOWN_ID }), "category"),
        (json!({ "id": "pets" }), "category.id"),
    ] {
        let mut body = on_groceries();
        body["category"] = category;
        assert_eq!(refused(body).await, json!({ key: valid }));
    }

    let path = format!("/budgets/{UNKNOWN_ID}");
    let update = fixture.send("PUT", &path, TOKEN, Some(json!({ "limit": "-1" })));
    let update = update.await;
    assert_error(&update, 422, "VALIDATION_FAILED");
    let fields = json!({ "limit": valid, "currency": required });
    assert_eq!(update.json()["error"]["fields"], fields);
}

#[tokio::test]
async fn the_start_says_what_the_onboarding_holds_and_null_for_the_rest() {
    let fixture = Fixture::new();
    let start = async || {
        let response = fixture.send("GET", "/budgets/start", TOKEN, None).await;
        assert_eq!(response.status, 200);
        response.json()["data"].take()
    };
    let nothing = json!({ "monthlyLimit": null, "categories": null });
    assert_eq!(start().await, nothing);

    let declared = Declared {
        income: Some(DeclaredIncome {
            net: figure(5_000),
            currency: Currency::COP,
        }),
        spending_percent: Some(60),
        fixed_expenses: Some(vec![ExpenseCategory::Housing]),
    };
    fixture.fakes.profile.set(fixture.user, declared);
    let expected = json!({
        "monthlyLimit": { "limit": "3000.00", "currency": "COP" },
        "categories": [{ "code": "housing", "id": null }]
    });
    assert_eq!(start().await, expected);
}

#[tokio::test]
async fn another_person_s_budget_answers_as_one_that_does_not_exist() {
    let fixture = Fixture::new();
    let created = fixture.post(on_groceries()).await.json();
    let id = created["data"]["id"].as_str().unwrap();
    let change = json!({ "limit": "1", "currency": "COP" });
    for (token, id) in [(OTHER_TOKEN, id), (TOKEN, UNKNOWN_ID)] {
        let path = format!("/budgets/{id}");
        let changed = fixture
            .send("PUT", &path, token, Some(change.clone()))
            .await;
        assert_error(&changed, 404, "BUDGET_NOT_FOUND");
        let deleted = fixture.send("DELETE", &path, token, None).await;
        assert_error(&deleted, 404, "BUDGET_NOT_FOUND");
    }
}

#[tokio::test]
async fn an_outage_is_a_503_on_every_route() {
    let fixture = Fixture::new();
    fixture.fakes.budgets.outage.set(true);
    fixture.fakes.profile.outage.set(true);
    let path = format!("/budgets/{UNKNOWN_ID}");
    let change = json!({ "limit": "1", "currency": "COP" });
    for (method, path, body) in [
        ("GET", "/budgets", None),
        ("GET", "/budgets/start", None),
        ("POST", "/budgets", Some(on_groceries())),
        ("PUT", &path, Some(change)),
        ("DELETE", &path, None),
    ] {
        let response = fixture.send(method, path, TOKEN, body).await;
        assert_error(&response, 503, "BUDGETS_UNAVAILABLE");
    }
}

#[tokio::test]
async fn the_document_describes_every_route() {
    let fixture = Fixture::new();
    assert_eq!(
        metadata_problems(fixture.app.openapi()),
        Vec::<String>::new()
    );
}
