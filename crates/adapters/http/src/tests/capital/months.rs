//! The route of a month (BAR-43 spec §3.14): its shape, its query's rules, the plan's limit and its
//! codes. `e2e_months` of `barras-api` drives it against the real stores.

use barras_capital::domain::exchange_rate::{Attribution, ExchangeRate, PesosPerUnit};
use barras_kernel::Currency;
use serde_json::json;
use time::macros::date;
use utoipa::openapi::path::HttpMethod;

use super::{
    Fixture, IS_NOT_VALID, IS_REQUIRED, PRO_TOKEN, assert_fields, cash, codes_and_statuses,
};
use crate::tests::support::assert_error;

const PATH: &str = "/api/v1/months";

#[tokio::test]
async fn a_month_answers_its_figures_in_each_currency_and_whom_the_rates_are_owed_to() {
    let fixture = Fixture::new();
    fixture.fakes.rates.put(ExchangeRate {
        day: date!(2026 - 11 - 02),
        currency: Currency::USD,
        pesos: PesosPerUnit::new("4000".parse().unwrap()).unwrap(),
        attributions: vec![Attribution {
            source: "The rates",
            text: "Rates of the source",
            link: "https://rates.example",
        }],
    });
    let account = fixture.created(cash()).await;
    // Two days, and the first has no rate.
    for (amount, at) in [
        ("1", "2026-11-01T12:00:00Z"),
        ("2.5", "2026-11-02T12:00:00Z"),
    ] {
        let body = json!({
            "accountId": account,
            "kind": "expense",
            "amount": amount,
            "category": { "code": "groceries" },
            "occurredAt": at
        });
        let recorded = fixture
            .send("POST", "/api/v1/transactions", Some(body))
            .await;
        assert_eq!(recorded.status, 201, "{}", recorded.json());
    }

    let month = fixture
        .send("GET", &format!("{PATH}?month=2026-11"), None)
        .await;

    assert_eq!(month.status, 200, "{}", month.json());
    let figures = |currency: &str, spent: &str| {
        json!({
            "currency": currency,
            "income": "0.00",
            "expenses": spent,
            "left": format!("-{spent}"),
            "byCategory": [
                { "category": { "code": "groceries", "id": null }, "amount": spent }
            ]
        })
    };
    assert_eq!(
        month.json()["data"],
        json!({
            "month": "2026-11",
            "figures": [figures("COP", "10000.00"), figures("USD", "2.50")],
            "unconverted": [figures("USD", "1.00")],
            "sources": [{
                "source": "The rates",
                "text": "Rates of the source",
                "link": "https://rates.example"
            }]
        })
    );
}

#[tokio::test]
async fn the_month_must_be_there_and_be_one() {
    let fixture = Fixture::new();
    for (query, message) in [
        ("", IS_REQUIRED),
        ("?month=", IS_NOT_VALID),
        ("?month=2026-13", IS_NOT_VALID),
        ("?month=2026-11-01", IS_NOT_VALID),
    ] {
        let refused = fixture.send("GET", &format!("{PATH}{query}"), None).await;
        assert_fields(&refused, &json!({ "month": [message] }));
    }
}

#[tokio::test]
async fn an_older_month_needs_a_plan_and_an_outage_has_its_code() {
    let fixture = Fixture::new();
    let older = format!("{PATH}?month=2026-09");
    let refused = fixture.send("GET", &older, None).await;
    assert_error(&refused, 403, "PLAN_REQUIRED");
    let pro = Fixture::request("GET", &older, PRO_TOKEN, None);
    let shown = fixture.client.send(pro).await;
    assert_eq!(shown.status, 200, "{}", shown.json());
    assert_eq!(shown.json()["data"]["month"], json!("2026-09"));

    fixture.fakes.transactions.outage.set(true);
    let current = format!("{PATH}?month=2026-11");
    let down = fixture.send("GET", &current, None).await;
    assert_error(&down, 503, "CAPITAL_UNAVAILABLE");
}

#[test]
fn it_lists_its_codes_and_documents_their_statuses() {
    let fixture = Fixture::new();
    let expected = json!({
        "codes": [
            "CAPITAL_UNAVAILABLE",
            "PERMISSION_DENIED",
            "PLAN_REQUIRED",
            "TOKEN_EXPIRED",
            "UNAUTHENTICATED",
            "VALIDATION_FAILED",
        ],
        "tag": ["capital"],
        "statuses": ["200", "401", "403", "422", "503"],
    });
    let document = fixture.app.openapi();
    assert_eq!(
        codes_and_statuses(document, PATH, HttpMethod::Get),
        expected
    );
}
