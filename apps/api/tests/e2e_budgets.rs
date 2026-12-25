//! The routes of budgets (BAR-43 spec §3.6, §3.14), in-process through `TestClient`, on the app of
//! `support`, with a Postgres and a Valkey container of each test's own: a budget through its life,
//! its progress as expenses come, change and go, in its currency at the rate of each day, the month
//! and the week in the person's own zone, what the first budgets start from, and another person's budgets and categories never reached.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration test crate: every item is test code

mod support;

use barras_testkit::PostgresContainer;
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::macros::datetime;

use support::{ANA, App, BEA, assert_error};

/// Noon of Thursday 15 January 2026 in Bogotá.
const NOW: OffsetDateTime = datetime!(2026-01-15 17:00 UTC);

const TODAY: &str = "2026-01-15T11:00:00-05:00";

async fn at(now: OffsetDateTime) -> App {
    App::start_on(PostgresContainer::start().await, now).await
}

async fn cash(app: &App, token: &str, currency: &str) -> String {
    let body =
        json!({ "name": "Billetera", "kind": "cash", "currency": currency, "balance": "100" });
    let account = app.record(token, "/accounts", body).await;
    account["id"].as_str().unwrap().to_owned()
}

fn code(code: &str) -> Value {
    json!({ "code": code })
}

fn expense(account: &str, category: &Value, amount: &str, at: &str) -> Value {
    json!({
        "accountId": account,
        "kind": "expense",
        "amount": amount,
        "category": category,
        "occurredAt": at
    })
}

/// Records an expense: its id.
async fn spend(app: &App, token: &str, expense: Value) -> String {
    let recorded = app.record(token, "/transactions", expense).await;
    let id = recorded["transaction"]["id"].as_str();
    id.unwrap().to_owned()
}

fn budget(category: &Value, period: &str, limit: &str, currency: &str) -> Value {
    json!({ "category": category, "period": period, "limit": limit, "currency": currency })
}

fn progress(spent: &str, remaining: &str, percent: &str) -> Value {
    json!({ "spent": spent, "remaining": remaining, "percent": percent, "unconverted": [] })
}

/// The progress of each budget of the person's, in the order they were made.
async fn listed(app: &App, token: &str) -> Vec<Value> {
    let mut budgets = app.get(token, "/budgets").await["budgets"].take();
    let budgets = budgets.as_array_mut().unwrap();
    budgets
        .iter_mut()
        .map(|one| one["progress"].take())
        .collect()
}

fn path(budget: &Value) -> String {
    format!("/budgets/{}", budget["id"].as_str().unwrap())
}

#[tokio::test]
async fn a_budget_follows_its_expenses_below_at_and_past_its_limit_until_it_is_deleted() {
    let app = at(NOW).await;
    let ana = app.sign_in(ANA).await;
    let account = cash(&app, &ana, "COP").await;
    let groceries = code("groceries");
    let new = budget(&groceries, "month", "100", "COP");
    let made = app.post(&ana, "/budgets", new.clone()).await;
    assert_eq!(made["progress"], progress("0.00", "100.00", "0.00"));
    app.post(
        &ana,
        "/budgets",
        budget(&Value::Null, "month", "300", "COP"),
    )
    .await;

    spend(&app, &ana, expense(&account, &groceries, "60", TODAY)).await;
    let other = spend(&app, &ana, expense(&account, &groceries, "40", TODAY)).await;
    let (met, all) = (
        progress("100.00", "0.00", "100.00"),
        progress("100.00", "200.00", "33.33"),
    );
    assert_eq!(listed(&app, &ana).await, [met, all.clone()]);
    spend(&app, &ana, expense(&account, &groceries, "0.01", TODAY)).await;
    let passed = progress("100.01", "-0.01", "100.01");
    assert_eq!(listed(&app, &ana).await[0], passed);

    // Edited out of the category, it leaves the budget on it and not the total.
    let edited = expense(&account, &code("dining"), "39.99", TODAY);
    let edit = format!("/transactions/{other}");
    let edit = app.send("PUT", &edit, &ana, Some(edited)).await;
    assert_eq!(edit.status, 200);
    let left = progress("60.01", "39.99", "60.01");
    assert_eq!(listed(&app, &ana).await, [left.clone(), all]);

    // One on the category already, which a deletion frees.
    let again = app.send("POST", "/budgets", &ana, Some(new.clone())).await;
    assert_error(&again, 409, "BUDGET_EXISTS");
    let change = json!({ "limit": "50", "currency": "COP" });
    let changed = app.send("PUT", &path(&made), &ana, Some(change)).await;
    assert_eq!(changed.status, 200);
    let changed = changed.json()["data"].take();
    assert_eq!(changed["limit"], json!("50.00"));
    assert_eq!(changed["progress"], progress("60.01", "-10.01", "120.02"));
    let deleted = app.send("DELETE", &path(&made), &ana, None).await;
    assert_eq!(deleted.status, 200);
    let gone = app.send("DELETE", &path(&made), &ana, None).await;
    assert_error(&gone, 404, "BUDGET_NOT_FOUND");
    let made = app.post(&ana, "/budgets", new).await;
    assert_eq!(made["progress"], left);
}

#[tokio::test]
async fn an_expense_counts_at_the_rate_of_its_day_and_one_without_a_rate_is_said_apart() {
    let app = at(NOW).await;
    app.postgres.psql(
        "INSERT INTO barras.fx_rates (currency, valid_on, cop_per_unit, source, fetched_at) \
         VALUES ('USD', '2026-01-02', 4000.55, 'datos_gov_co', now()), \
                ('USD', '2026-01-13', 5000, 'datos_gov_co', now())",
    );
    let ana = app.sign_in(ANA).await;
    let (pesos, dollars) = (cash(&app, &ana, "COP").await, cash(&app, &ana, "USD").await);
    let bolivares = cash(&app, &ana, "VES").await;
    let dining = code("dining");
    for (account, amount, at) in [
        (&dollars, "1.01", "2026-01-05T12:00:00-05:00"),
        (&dollars, "2", TODAY),
        (&pesos, "1000", TODAY),
        (&bolivares, "7", TODAY),
    ] {
        spend(&app, &ana, expense(account, &dining, amount, at)).await;
    }
    // Every expense is of the one category, so its budgets and those on everything count alike.
    for (category, period, limit, currency) in [
        (&dining, "month", "20000", "COP"),
        (&dining, "week", "20000", "COP"),
        (&Value::Null, "month", "10", "USD"),
        (&Value::Null, "week", "10", "VES"),
    ] {
        let new = budget(category, period, limit, currency);
        app.post(&ana, "/budgets", new).await;
    }
    let shown = listed(&app, &ana).await;

    let left_out = json!([{ "currency": "VES", "amount": "7.00" }]);
    // 1.01 × 4,000.55 is 4,040.5555, rounded once, by itself.
    assert_eq!(
        shown[0],
        json!({
            "spent": "15040.56",
            "remaining": "4959.44",
            "percent": "75.20",
            "unconverted": left_out
        })
    );
    assert_eq!(shown[1]["spent"], json!("11000.00"));
    assert_eq!(shown[2]["spent"], json!("3.21"));
    // No rate of the bolívar at all: no progress, rather than one with a part missing.
    assert_eq!(shown[3], Value::Null);
    let january = app.get(&ana, "/months?month=2026-01").await;
    let figures = january["figures"].as_array().unwrap();
    assert_eq!(figures[0]["expenses"], shown[0]["spent"]);
    assert_eq!(figures[1]["expenses"], shown[2]["spent"]);
    let sources = app.get(&ana, "/budgets").await["sources"].take();
    assert_eq!(sources, january["sources"]);
}

#[tokio::test]
async fn a_salary_of_a_day_without_a_rate_leaves_a_budget_in_dollars_its_progress() {
    let app = at(NOW).await;
    app.postgres.psql(
        "INSERT INTO barras.fx_rates (currency, valid_on, cop_per_unit, source, fetched_at) \
         VALUES ('USD', '2026-01-02', 4000, 'datos_gov_co', now())",
    );
    let ana = app.sign_in(ANA).await;
    let (pesos, dollars) = (cash(&app, &ana, "COP").await, cash(&app, &ana, "USD").await);
    let salary = json!({
        "accountId": pesos,
        "kind": "income",
        "amount": "4000000",
        "category": code("salary"),
        "occurredAt": "2026-01-01T12:00:00-05:00"
    });
    app.record(&ana, "/transactions", salary).await;
    spend(&app, &ana, expense(&dollars, &code("dining"), "3", TODAY)).await;

    let total = budget(&Value::Null, "month", "10", "USD");
    let made = app.post(&ana, "/budgets", total).await;

    assert_eq!(made["progress"], progress("3.00", "7.00", "30.00"));
}

#[tokio::test]
async fn the_month_and_the_week_are_those_of_the_person_s_zone() {
    // 23:30 of Wednesday 31 December 2025 in Bogotá, and 1 January in UTC.
    let app = at(datetime!(2026-01-01 04:30 UTC)).await;
    let ana = app.sign_in(ANA).await;
    let account = cash(&app, &ana, "COP").await;
    for (amount, at) in [
        ("1", "2025-12-01T00:00:00-05:00"),
        ("10", "2025-12-28T23:59:59-05:00"),
        ("100", "2025-12-29T00:00:00-05:00"),
        ("1000", "2025-12-31T23:30:00-05:00"),
    ] {
        spend(&app, &ana, expense(&account, &code("other"), amount, at)).await;
    }
    for period in ["month", "week"] {
        let total = budget(&Value::Null, period, "2222", "COP");
        app.post(&ana, "/budgets", total).await;
    }
    let shown = app.get(&ana, "/budgets").await;
    let week = json!({ "first": "2025-12-29", "last": "2026-01-04" });
    let december = json!({ "first": "2025-12-01", "last": "2025-12-31" });
    assert_eq!((&shown["month"], &shown["week"]), (&december, &week));
    let of_both = [
        progress("1111.00", "1111.00", "50.00"),
        progress("1100.00", "1122.00", "49.50"),
    ];
    assert_eq!(listed(&app, &ana).await, of_both);

    app.postgres.psql(
        "INSERT INTO barras.user_settings (user_id, time_zone, created_at, updated_at) \
         SELECT id, 'UTC', now(), now() FROM barras.users \
         ON CONFLICT (user_id) DO UPDATE SET time_zone = 'UTC'",
    );
    let shown = app.get(&ana, "/budgets").await;
    let january = json!({ "first": "2026-01-01", "last": "2026-01-31" });
    assert_eq!((&shown["month"], &shown["week"]), (&january, &week));
    // The 28th's last second is the 29th in UTC, so the week gains it.
    let of_both = [
        progress("1000.00", "1222.00", "45.00"),
        progress("1110.00", "1112.00", "49.95"),
    ];
    assert_eq!(listed(&app, &ana).await, of_both);
}

#[tokio::test]
async fn another_person_s_budget_and_category_answer_as_none_and_an_archived_one_takes_no_new() {
    let app = at(NOW).await;
    let (ana, bea) = (app.sign_in(ANA).await, app.sign_in(BEA).await);
    let own = |kind: &str| json!({ "kind": kind, "name": "Mascotas" });
    let pets = app.post(&ana, "/categories", own("expense")).await["id"].take();
    let income = app.post(&ana, "/categories", own("income")).await["id"].take();
    let on = |id: &Value, period: &str| budget(&json!({ "id": id }), period, "10", "COP");

    let made = app.post(&ana, "/budgets", on(&pets, "month")).await;
    let refused = app.send("POST", "/budgets", &bea, Some(on(&pets, "month")));
    assert_error(&refused.await, 404, "CATEGORY_NOT_FOUND");
    let refused = app.send("POST", "/budgets", &ana, Some(on(&income, "month")));
    assert_error(&refused.await, 404, "CATEGORY_NOT_FOUND");

    let change = json!({ "limit": "1", "currency": "COP" });
    let refused = app.send("PUT", &path(&made), &bea, Some(change)).await;
    assert_error(&refused, 404, "BUDGET_NOT_FOUND");
    let refused = app.send("DELETE", &path(&made), &bea, None).await;
    assert_error(&refused, 404, "BUDGET_NOT_FOUND");
    assert_eq!(app.get(&bea, "/budgets").await["budgets"], json!([]));

    // Archived, it keeps its budget and takes no other.
    let archive = format!("/categories/{}/archive", pets.as_str().unwrap());
    let archived = app.send("POST", &archive, &ana, None).await;
    assert_eq!(archived.status, 200);
    let refused = app.send("POST", "/budgets", &ana, Some(on(&pets, "week")));
    assert_error(&refused.await, 404, "CATEGORY_NOT_FOUND");
    assert_eq!(app.get(&ana, "/budgets").await["budgets"], json!([made]));
}

#[tokio::test]
async fn two_creates_at_once_make_one_budget() {
    let app = at(NOW).await;
    let ana = app.sign_in(ANA).await;
    let new = || Some(budget(&Value::Null, "month", "10", "COP"));
    let (one, other) = tokio::join!(
        app.send("POST", "/budgets", &ana, new()),
        app.send("POST", "/budgets", &ana, new()),
    );
    let (made, refused) = if one.status == 201 {
        (one, other)
    } else {
        (other, one)
    };
    assert_eq!(made.status, 201);
    assert_error(&refused, 409, "BUDGET_EXISTS");
    assert_eq!(listed(&app, &ana).await.len(), 1);
}

#[tokio::test]
async fn the_start_is_what_the_person_said_at_the_onboarding() {
    let app = at(NOW).await;
    let (ana, bea) = (app.sign_in(ANA).await, app.sign_in(BEA).await);
    let nothing = json!({ "monthlyLimit": null, "categories": null });
    assert_eq!(app.get(&ana, "/budgets/start").await, nothing);

    for (step, answer) in [
        ("name", json!({ "name": "Ana" })),
        (
            "income",
            json!({ "currency": "COP", "net": "3500000.55", "gross": null }),
        ),
        (
            "fixed-expenses",
            json!({
                "kinds": ["housing", "subscriptions"],
                "currency": "COP",
                "monthlyTotal": "1200000"
            }),
        ),
        ("budget-plan", json!({ "plan": "saver" })),
    ] {
        let path = format!("/onboarding/{step}");
        let saved = app.send("PUT", &path, &ana, Some(answer)).await;
        assert_eq!(saved.status, 200, "{}", saved.json());
    }

    let start = app.get(&ana, "/budgets/start").await;
    // 55% of 3,500,000.55 is 1,925,000.3025.
    let expected = json!({
        "monthlyLimit": { "limit": "1925000.30", "currency": "COP" },
        "categories": [
            { "code": "housing", "id": null },
            { "code": "subscriptions", "id": null }
        ]
    });
    assert_eq!(start, expected);
    assert_eq!(app.get(&bea, "/budgets/start").await, nothing);
    assert_eq!(app.get(&ana, "/budgets").await["budgets"], json!([]));
}
