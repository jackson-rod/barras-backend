//! The route of a month (BAR-43 spec §3.5, §3.14), in-process through `TestClient`, on the app of
//! `support`, with a Postgres and a Valkey container of each test's own: what a person earned and
//! spent, in every currency at the rate of each day, the month in their own zone, another person's
//! never counted, and the months a plan holds.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration test crate: every item is test code

mod support;

use barras_testkit::PostgresContainer;
use serde_json::{Value, json};
use time::macros::datetime;

use support::{ANA, App, BEA, assert_error};

/// The app at noon of 15 January 2026 in Bogotá.
async fn in_january() -> App {
    let postgres = PostgresContainer::start().await;
    App::start_on(postgres, datetime!(2026-01-15 17:00 UTC)).await
}

async fn cash(app: &App, token: &str, currency: &str) -> String {
    let body =
        json!({ "name": "Billetera", "kind": "cash", "currency": currency, "balance": "100" });
    let account = app.record(token, "/accounts", body).await;
    account["id"].as_str().unwrap().to_owned()
}

/// Records some money of `kind` in `category`.
async fn record(
    app: &App,
    token: &str,
    account: &str,
    (kind, category): (&str, Value),
    amount: &str,
    at: &str,
) {
    let body = json!({
        "accountId": account,
        "kind": kind,
        "amount": amount,
        "category": category,
        "occurredAt": at
    });
    app.record(token, "/transactions", body).await;
}

#[tokio::test]
async fn a_month_shows_what_came_in_and_went_out_in_every_currency_at_the_rate_of_each_day() {
    let app = in_january().await;
    app.postgres.psql(
        "INSERT INTO barras.fx_rates (currency, valid_on, cop_per_unit, source, fetched_at) \
         VALUES ('USD', '2025-12-31', 4000, 'datos_gov_co', now()), \
                ('USD', '2026-01-10', 5000, 'datos_gov_co', now())",
    );
    let ana = app.sign_in(ANA).await;
    let bea = app.sign_in(BEA).await;
    let (pesos, dollars) = (cash(&app, &ana, "COP").await, cash(&app, &ana, "USD").await);
    let theirs = cash(&app, &bea, "COP").await;
    let pets = json!({ "kind": "expense", "name": "Mascotas" });
    let pets = app.post(&ana, "/categories", pets).await["id"].take();
    let dining = || ("expense", json!({ "code": "dining" }));
    let own = ("expense", json!({ "id": pets }));
    let salary = ("income", json!({ "code": "salary" }));

    // 23:30 of 31 December in Bogotá, and 1 January in UTC.
    let late = "2025-12-31T23:30:00-05:00";
    record(&app, &ana, &dollars, dining(), "1", late).await;
    let (early, noon) = ("2026-01-02T12:00:00-05:00", "2026-01-10T12:00:00-05:00");
    record(&app, &ana, &pesos, salary, "10000", early).await;
    record(&app, &ana, &dollars, dining(), "1", early).await;
    record(&app, &ana, &dollars, dining(), "2", noon).await;
    record(&app, &ana, &pesos, own, "1000", noon).await;
    record(&app, &bea, &theirs, dining(), "77", noon).await;

    let january = app.get(&ana, "/months?month=2026-01").await;
    let (dining, pets) = (
        json!({ "code": "dining", "id": null }),
        json!({ "code": null, "id": pets }),
    );
    assert_eq!(january["month"], json!("2026-01"));
    assert_eq!(
        january["figures"],
        json!([
            {
                "currency": "COP",
                "income": "10000.00",
                "expenses": "15000.00",
                "left": "-5000.00",
                "byCategory": [
                    { "category": dining, "amount": "14000.00" },
                    { "category": pets, "amount": "1000.00" }
                ]
            },
            {
                "currency": "USD",
                "income": "2.50",
                "expenses": "3.20",
                "left": "-0.70",
                "byCategory": [
                    { "category": dining, "amount": "3.00" },
                    { "category": pets, "amount": "0.20" }
                ]
            }
        ])
    );
    assert_eq!(january["unconverted"], json!([]));
    assert_eq!(january["sources"].as_array().unwrap().len(), 1);

    let spent = |month: &Value| month["figures"][0]["expenses"].clone();
    let december = app.get(&ana, "/months?month=2025-12").await;
    assert_eq!(spent(&december), json!("4000.00"));
    let of_bea = app.get(&bea, "/months?month=2026-01").await;
    assert_eq!(spent(&of_bea), json!("77.00"));

    // The month follows the zone the person sets, at once.
    app.postgres.psql(
        "INSERT INTO barras.user_settings (user_id, time_zone, created_at, updated_at) \
         SELECT id, 'UTC', now(), now() FROM barras.users \
         ON CONFLICT (user_id) DO UPDATE SET time_zone = 'UTC'",
    );
    let december = app.get(&ana, "/months?month=2025-12").await;
    assert_eq!(spent(&december), json!("0.00"));
    let january = app.get(&ana, "/months?month=2026-01").await;
    assert_eq!(spent(&january), json!("19000.00"));
}

#[tokio::test]
async fn lite_reads_the_current_month_the_one_before_and_those_to_come() {
    let app = in_january().await;
    let ana = app.sign_in(ANA).await;

    for month in ["2025-12", "2026-01", "2026-02"] {
        let shown = app.get(&ana, &format!("/months?month={month}")).await;
        assert_eq!(shown["figures"][0]["left"], json!("0.00"), "{month}");
    }
    let older = app.send("GET", "/months?month=2025-11", &ana, None).await;
    assert_error(&older, 403, "PLAN_REQUIRED");
}
