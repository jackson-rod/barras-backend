//! The routes of the money moved between accounts (BAR-114 plan): the shape each answers, the
//! fields a body may break, the codes each lists, and the one of an outage. `e2e_transfers` of
//! `barras-api` drives every rule of theirs against the real stores.

use serde_json::{Value, json};
use utoipa::openapi::path::HttpMethod;

use super::{
    Fixture, IS_NOT_VALID, IS_REQUIRED, UNKNOWN_ID, assert_fields, bank, cash, codes_and_statuses,
    identified, with,
};
use crate::tests::support::assert_error;

const PATH: &str = "/api/v1/transfers";

fn transfer(from: &str, to: &str) -> Value {
    json!({
        "fromAccountId": from,
        "toAccountId": to,
        "sent": "2.5",
        "received": "10000",
        "occurredAt": "2026-11-01T12:00:00Z",
        "note": " Cambio "
    })
}

#[tokio::test]
async fn a_write_answers_the_transfer_and_both_accounts_and_the_list_the_same() {
    let fixture = Fixture::new();
    let dollars = fixture.created(cash()).await;
    let pesos = fixture.created(bank()).await;

    let body = transfer(&dollars, &pesos);
    let recorded = fixture.send_new(PATH, body).await;
    assert_eq!(recorded.status, 201, "{}", recorded.json());
    let recorded = recorded.json()["data"].take();
    let id = &recorded["transfer"]["id"];
    let expected = json!({
        "id": id,
        "fromAccountId": dollars,
        "toAccountId": pesos,
        "sent": "2.50",
        "sentCurrency": "USD",
        "received": "10000.00",
        "receivedCurrency": "COP",
        "occurredAt": "2026-11-01T12:00:00.000Z",
        "note": "Cambio"
    });
    assert_eq!(recorded["transfer"], expected);
    let balances = |data: &Value| {
        [
            data["from"]["balance"].clone(),
            data["to"]["balance"].clone(),
        ]
    };
    assert_eq!(balances(&recorded), ["-2.50", "1510000.00"]);
    assert_eq!(recorded["from"]["id"], json!(dollars));

    let listed = fixture.send("GET", PATH, None).await;
    let page = json!({ "items": [expected], "next": null });
    assert_eq!(listed.json()["data"], page);

    let path = format!("{PATH}/{}", id.as_str().unwrap());
    let deleted = fixture.send("DELETE", &path, None).await;
    assert_eq!(deleted.status, 200, "{}", deleted.json());
    let deleted = deleted.json()["data"].take();
    assert_eq!(balances(&deleted), ["0.00", "1500000.00"]);
    assert_eq!(deleted["to"]["id"], json!(pesos));
}

#[tokio::test]
async fn every_field_that_breaks_its_rule_is_named_at_once() {
    let fixture = Fixture::new();
    let empty = fixture.send("POST", PATH, Some(json!({}))).await;
    let required = json!([IS_REQUIRED]);
    let fields = json!({
        "id": required, "fromAccountId": required, "toAccountId": required, "sent": required, "occurredAt": required
    });
    assert_fields(&empty, &fields);

    let broken = json!({
        "id": "x", "fromAccountId": "x", "toAccountId": "x", "sent": "0", "received": "-1",
        "occurredAt": "ayer", "note": ""
    });
    let broken = fixture.send("POST", PATH, Some(broken)).await;
    let invalid = json!([IS_NOT_VALID]);
    let fields = json!({
        "id": invalid, "fromAccountId": invalid, "toAccountId": invalid, "sent": invalid, "received": invalid,
        "occurredAt": invalid, "note": invalid
    });
    assert_fields(&broken, &fields);

    // One account on both sides, refused before any store is asked.
    let same = with(transfer(UNKNOWN_ID, UNKNOWN_ID), "sent", json!("0"));
    let same = fixture.send_new(PATH, same).await;
    assert_fields(&same, &json!({ "sent": invalid, "toAccountId": invalid }));

    let query = format!("{PATH}?account=x&limit=51&after=x");
    let listed = fixture.send("GET", &query, None).await;
    assert_fields(
        &listed,
        &json!({ "account": invalid, "limit": invalid, "after": invalid }),
    );
}

#[tokio::test]
async fn every_route_answers_unavailable_while_the_store_is_down() {
    let fixture = Fixture::new();
    fixture.fakes.transfers.outage.set(true);
    let one = format!("{PATH}/{UNKNOWN_ID}");
    let other = "0193a5b8-7c2e-7d4f-8a1b-3c5d7e9f0a1c";

    for (method, path, body) in [
        ("GET", PATH, None),
        ("POST", PATH, Some(identified(transfer(UNKNOWN_ID, other)))),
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
    let (not_found, field) = ("ACCOUNT_NOT_FOUND", "VALIDATION_FAILED");
    let range = "BALANCE_OUT_OF_RANGE";
    for (path, method, mut own, statuses) in [
        (
            PATH,
            HttpMethod::Get,
            vec![not_found, field],
            json!(["200", "401", "403", "404", "422", "429", "503"]),
        ),
        (
            PATH,
            HttpMethod::Post,
            vec![
                not_found,
                range,
                field,
                "CONVERTED_AMOUNT_NOT_VALID",
                "TRANSACTION_DATE_NOT_VALID",
                "TRANSFER_LIMIT_REACHED",
                "RECORD_DELETED",
                "RECORD_ID_TAKEN",
            ],
            json!([
                "200", "201", "401", "403", "404", "409", "422", "429", "503"
            ]),
        ),
        (
            &one,
            HttpMethod::Delete,
            vec![not_found, range, "TRANSFER_NOT_FOUND"],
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
