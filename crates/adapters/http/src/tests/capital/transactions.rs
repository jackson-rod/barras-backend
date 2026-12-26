//! The routes of income and expenses (BAR-43 spec §3.14): the shape each answers, the codes each
//! lists, and the one of an outage. `e2e_transactions` of `barras-api` drives every rule of theirs
//! against the real stores.

use serde_json::{Value, json};
use utoipa::openapi::path::HttpMethod;

use barras_kernel::uuid_at;
use time::Duration;

use super::{
    Fixture, IS_NOT_VALID, IS_REQUIRED, NOW, UNKNOWN_ID, assert_fields, cash, codes_and_statuses,
    identified, new_id, with,
};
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

    let recorded = fixture.send_new(PATH, expense(&account)).await;
    assert_eq!(recorded.status, 201, "{}", recorded.json());
    let recorded = recorded.json()["data"].take();
    let transaction = &recorded["transaction"];
    assert_eq!(transaction["amount"], json!("2.50"));
    assert_eq!(
        transaction["category"],
        json!({ "code": "groceries", "id": null })
    );
    assert_eq!(transaction["repeated"], json!(false));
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
async fn the_same_body_again_answers_200_with_the_same_record() {
    let fixture = Fixture::new();
    let account = fixture.created(cash()).await;
    let body = identified(expense(&account));

    let first = fixture.send("POST", PATH, Some(body.clone())).await;
    assert_eq!(first.status, 201, "{}", first.json());
    let first = first.json()["data"].take();
    assert_eq!(first["transaction"]["id"], body["id"]);
    let repeat = fixture.send("POST", PATH, Some(body.clone())).await;
    assert_eq!(repeat.status, 200, "{}", repeat.json());
    assert_eq!(repeat.json()["data"], first);

    let other = with(body.clone(), "amount", json!("3"));
    let taken = fixture.send("POST", PATH, Some(other)).await;
    assert_error(&taken, 409, "RECORD_ID_TAKEN");
    let path = format!("{PATH}/{}", body["id"].as_str().unwrap());
    assert_eq!(fixture.send("DELETE", &path, None).await.status, 200);
    let deleted = fixture.send("POST", PATH, Some(body)).await;
    assert_error(&deleted, 409, "RECORD_DELETED");
}

#[tokio::test]
async fn the_id_is_required_and_is_a_uuid_version_7_of_the_last_90_days() {
    let fixture = Fixture::new();
    let account = fixture.created(cash()).await;

    let without = fixture.send("POST", PATH, Some(expense(&account))).await;
    assert_fields(&without, &json!({ "id": [IS_REQUIRED] }));
    let not_valid = json!({ "id": [IS_NOT_VALID] });
    for id in [
        "7",
        "f47ac10b-58cc-4372-a567-0e02b2c3d479",
        &uuid_at(NOW - Duration::days(91)).to_string(),
        &uuid_at(NOW + Duration::days(2)).to_string(),
    ] {
        let body = with(expense(&account), "id", json!(id));
        let refused = fixture.send("POST", PATH, Some(body)).await;
        assert_fields(&refused, &not_valid);
    }
    // With another field that breaks its rule, both are named at once.
    let body = with(
        with(expense(&account), "id", json!("7")),
        "amount",
        json!("0"),
    );
    let refused = fixture.send("POST", PATH, Some(body)).await;
    let both = json!({ "id": [IS_NOT_VALID], "amount": [IS_NOT_VALID] });
    assert_fields(&refused, &both);
}

#[tokio::test]
async fn an_edit_takes_no_id_nor_a_repetition_in_its_body() {
    let fixture = Fixture::new();
    let account = fixture.created(cash()).await;
    let path = format!("{PATH}/{}", new_id());
    let repeats = with(expense(&account), "repeatsMonthly", json!(true));
    for body in [identified(expense(&account)), repeats] {
        let refused = fixture.send("PUT", &path, Some(body)).await;
        assert_error(&refused, 400, "MALFORMED_REQUEST");
    }
}

#[tokio::test]
async fn every_route_answers_unavailable_while_the_store_is_down() {
    let fixture = Fixture::new();
    fixture.fakes.transactions.outage.set(true);
    let one = format!("{PATH}/{UNKNOWN_ID}");

    for (method, path, body) in [
        ("GET", PATH, None),
        ("POST", PATH, Some(identified(expense(UNKNOWN_ID)))),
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
    let all = ["200", "401", "403", "404", "409", "422", "429", "503"];
    for (path, method, mut own, statuses) in [
        (
            PATH,
            HttpMethod::Get,
            vec![not_found, category, field],
            json!(["200", "401", "403", "404", "422", "429", "503"]),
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
                "RECORD_DELETED",
                "RECORD_ID_TAKEN",
                "REPETITION_LIMIT_REACHED",
                "TRANSACTION_LIMIT_REACHED",
            ],
            json!([
                "200", "201", "401", "403", "404", "409", "422", "429", "503"
            ]),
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
            json!(["200", "401", "403", "404", "409", "429", "503"]),
        ),
    ] {
        own.extend([
            "CAPITAL_UNAVAILABLE",
            "PERMISSION_DENIED",
            "RATE_LIMITED",
            "TOKEN_EXPIRED",
            "UNAUTHENTICATED",
        ]);
        own.sort_unstable();
        let expected = json!({ "codes": own, "tag": ["capital"], "statuses": statuses });
        assert_eq!(codes_and_statuses(document, path, method), expected);
    }
}
