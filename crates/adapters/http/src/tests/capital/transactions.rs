//! The routes of income and expenses (BAR-43 spec §3.14): the shape each answers, the codes each
//! lists, and the one of an outage. `e2e_transactions` of `barras-api` drives every rule of theirs
//! against the real stores.

use serde_json::{Value, json};
use utoipa::openapi::path::HttpMethod;

use super::{Fixture, UNKNOWN_ID, cash, codes_and_statuses};
use crate::tests::support::assert_error;

const PATH: &str = "/api/v1/transactions";

fn expense(account: &str) -> Value {
    json!({
        "accountId": account,
        "kind": "expense",
        "amount": "2.5",
        "category": { "code": "groceries" },
        "occurredAt": "2026-11-01T12:00:00Z"
    })
}

#[tokio::test]
async fn a_write_answers_the_transaction_and_its_accounts_and_the_list_the_same() {
    let fixture = Fixture::new();
    let account = fixture.created(cash()).await;

    let recorded = fixture.send("POST", PATH, Some(expense(&account))).await;
    assert_eq!(recorded.status, 201, "{}", recorded.json());
    let recorded = recorded.json()["data"].take();
    let transaction = &recorded["transaction"];
    assert_eq!(transaction["amount"], json!("2.50"));
    assert_eq!(
        transaction["category"],
        json!({ "code": "groceries", "id": null })
    );
    assert_eq!(recorded["accounts"][0]["id"], json!(account));

    let listed = fixture.send("GET", PATH, None).await;
    let expected = json!({ "items": [transaction], "next": null });
    assert_eq!(listed.json()["data"], expected);

    let path = format!("{PATH}/{}", transaction["id"].as_str().unwrap());
    let edited = fixture.send("PUT", &path, Some(expense(&account))).await;
    assert_eq!(edited.status, 200, "{}", edited.json());
    assert_eq!(edited.json()["data"], recorded);
    let deleted = fixture.send("DELETE", &path, None).await;
    assert_eq!(deleted.status, 200, "{}", deleted.json());
    assert_eq!(deleted.json()["data"]["id"], json!(account));
}

#[tokio::test]
async fn every_route_answers_unavailable_while_the_store_is_down() {
    let fixture = Fixture::new();
    fixture.fakes.transactions.outage.set(true);
    let one = format!("{PATH}/{UNKNOWN_ID}");

    for (method, path, body) in [
        ("GET", PATH, None),
        ("POST", PATH, Some(expense(UNKNOWN_ID))),
        ("PUT", one.as_str(), Some(expense(UNKNOWN_ID))),
        ("DELETE", one.as_str(), None),
    ] {
        let response = fixture.send(method, path, body).await;
        assert_error(&response, 503, "CAPITAL_UNAVAILABLE");
    }
}

#[test]
fn every_route_lists_its_own_codes_and_documents_their_statuses() {
    let fixture = Fixture::new();
    let document = fixture.app.openapi();
    let one = format!("{PATH}/{{id}}");
    let (not_found, category) = ("ACCOUNT_NOT_FOUND", "CATEGORY_NOT_FOUND");
    let (range, date) = ("BALANCE_OUT_OF_RANGE", "TRANSACTION_DATE_NOT_VALID");
    let (transaction, field) = ("TRANSACTION_NOT_FOUND", "VALIDATION_FAILED");
    let all = ["200", "401", "403", "404", "409", "422", "503"];
    for (path, method, mut own, statuses) in [
        (
            PATH,
            HttpMethod::Get,
            vec![not_found, category, field],
            json!(["200", "401", "403", "404", "422", "503"]),
        ),
        (
            PATH,
            HttpMethod::Post,
            vec![
                not_found,
                category,
                range,
                date,
                field,
                "TRANSACTION_LIMIT_REACHED",
            ],
            json!(["201", "401", "403", "404", "409", "422", "503"]),
        ),
        (
            &one,
            HttpMethod::Put,
            vec![not_found, category, range, date, transaction, field],
            json!(all),
        ),
        (
            &one,
            HttpMethod::Delete,
            vec![not_found, range, transaction],
            json!(["200", "401", "403", "404", "409", "503"]),
        ),
    ] {
        own.extend([
            "CAPITAL_UNAVAILABLE",
            "PERMISSION_DENIED",
            "TOKEN_EXPIRED",
            "UNAUTHENTICATED",
        ]);
        own.sort_unstable();
        let expected = json!({ "codes": own, "tag": ["capital"], "statuses": statuses });
        assert_eq!(codes_and_statuses(document, path, method), expected);
    }
}
