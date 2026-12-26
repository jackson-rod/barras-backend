//! The routes of what repeats every month (BAR-43 spec §3.14, §3.17): the shape each answers, the
//! fields a change is judged by, the codes each lists, and the one of an outage. `e2e_repetitions`
//! of `barras-api` drives them against the real stores.

use serde_json::{Value, json};
use utoipa::openapi::path::HttpMethod;

use super::{
    Fixture, IS_NOT_ACCEPTED, IS_NOT_VALID, IS_REQUIRED, UNKNOWN_ID, assert_fields, cash,
    codes_and_statuses, with,
};
use crate::tests::support::assert_error;

const PATH: &str = "/api/v1/repetitions";

fn change(account: &str) -> Value {
    json!({
        "accountId": account,
        "amount": "3",
        "category": { "code": "other" },
        "day": 31
    })
}

/// Starts one with an expense of 1 November, and answers it as the list does.
async fn started(fixture: &Fixture, account: &str) -> Value {
    let rent = json!({
        "accountId": account,
        "kind": "expense",
        "amount": "2.5",
        "category": { "code": "housing" },
        "occurredAt": "2026-11-01T12:00:00Z",
        "note": "Arriendo",
        "repeatsMonthly": true
    });
    let recorded = fixture.send_new("/api/v1/transactions", rent).await;
    assert_eq!(recorded.status, 201, "{}", recorded.json());
    fixture.send("GET", PATH, None).await.json()["data"]["repetitions"][0].take()
}

#[tokio::test]
async fn one_is_listed_changed_and_stopped() {
    let fixture = Fixture::new();
    let account = fixture.created(cash()).await;

    let mut repetition = started(&fixture, &account).await;
    let id = repetition["id"].as_str().unwrap().to_owned();
    assert_eq!(
        repetition,
        json!({
            "id": id,
            "accountId": account,
            "kind": "expense",
            "amount": "2.50",
            "currency": "USD",
            "category": { "code": "housing", "id": null },
            "note": "Arriendo",
            "day": 1,
            "nextOn": "2026-12-01",
            "state": "active"
        })
    );

    let path = format!("{PATH}/{id}");
    let changed = fixture.send("PUT", &path, Some(change(&account))).await;
    assert_eq!(changed.status, 200, "{}", changed.json());
    for (field, value) in [
        ("amount", json!("3.00")),
        ("category", json!({ "code": "other", "id": null })),
        ("note", Value::Null),
        ("day", json!(31)),
        ("nextOn", json!("2026-12-31")),
    ] {
        repetition[field] = value;
    }
    assert_eq!(changed.json()["data"], repetition);

    assert_eq!(fixture.archive(&account).await.status, 409);
    fixture.hold(&account, "2.5", "0");
    assert_eq!(fixture.archive(&account).await.status, 200);
    let listed = fixture.send("GET", PATH, None).await;
    let archived = with(repetition, "nextOn", Value::Null);
    let archived = with(archived, "state", json!("account_archived"));
    assert_eq!(listed.json()["data"], json!({ "repetitions": [archived] }));

    let stopped = fixture.send("DELETE", &path, None).await;
    assert_eq!(stopped.status, 200, "{}", stopped.json());
    assert_eq!(stopped.json()["data"], Value::Null);
    let again = fixture.send("DELETE", &path, None).await;
    assert_error(&again, 404, "REPETITION_NOT_FOUND");
}

#[tokio::test]
async fn a_change_names_every_field_that_breaks_its_rule_and_takes_no_kind() {
    let fixture = Fixture::new();
    let account = fixture.created(cash()).await;
    let repetition = started(&fixture, &account).await;
    let path = format!("{PATH}/{}", repetition["id"].as_str().unwrap());

    let empty = fixture.send("PUT", &path, Some(json!({}))).await;
    let required = json!({
        "accountId": [IS_REQUIRED],
        "amount": [IS_REQUIRED],
        "category": [IS_REQUIRED],
        "day": [IS_REQUIRED]
    });
    assert_fields(&empty, &required);
    let broken = json!({
        "accountId": "7",
        "amount": "0",
        "category": { "code": "rent" },
        "note": " ",
        "day": 32
    });
    let broken = fixture.send("PUT", &path, Some(broken)).await;
    let fields = json!({
        "accountId": [IS_NOT_VALID],
        "amount": [IS_NOT_VALID],
        "category.code": [IS_NOT_ACCEPTED],
        "note": [IS_NOT_VALID],
        "day": [IS_NOT_VALID]
    });
    assert_fields(&broken, &fields);
    for day in [json!(0), json!(-1), json!(300), json!("5"), json!(1.5)] {
        let refused = with(change(&account), "day", day.clone());
        let refused = fixture.send("PUT", &path, Some(refused)).await;
        assert_error(&refused, 422, "VALIDATION_FAILED");
        let fields = refused.json()["error"]["fields"].take();
        assert!(fields.get("day").is_some(), "{day}: {fields}");
    }
    let kind = with(change(&account), "kind", json!("expense"));
    let kind = fixture.send("PUT", &path, Some(kind)).await;
    assert_error(&kind, 400, "MALFORMED_REQUEST");
    // A code of the other kind is one the repetition may not have.
    let other = with(change(&account), "category", json!({ "code": "salary" }));
    let other = fixture.send("PUT", &path, Some(other)).await;
    assert_error(&other, 404, "CATEGORY_NOT_FOUND");
}

#[tokio::test]
async fn every_route_answers_unavailable_while_the_store_is_down() {
    let fixture = Fixture::new();
    fixture.fakes.repetitions.outage.set(true);
    let one = format!("{PATH}/{UNKNOWN_ID}");

    for (method, path, body) in [
        ("GET", PATH, None),
        ("PUT", one.as_str(), Some(change(UNKNOWN_ID))),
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
    let not_found = "REPETITION_NOT_FOUND";
    for (path, method, mut own, statuses) in [
        (
            PATH,
            HttpMethod::Get,
            vec![],
            json!(["200", "401", "403", "429", "503"]),
        ),
        (
            &one,
            HttpMethod::Put,
            vec![
                not_found,
                "ACCOUNT_NOT_FOUND",
                "CATEGORY_NOT_FOUND",
                "VALIDATION_FAILED",
            ],
            json!(["200", "401", "403", "404", "422", "429", "503"]),
        ),
        (
            &one,
            HttpMethod::Delete,
            vec![not_found],
            json!(["200", "401", "403", "404", "429", "503"]),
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
