//! The routes of the drafts (BAR-43 spec §3.9, §3.14): the shape each answers, the codes each lists,
//! and the one of an outage. `e2e_drafts` of `barras-api` drives them against the real stores.

use barras_capital::application::KeepReadingInput;
use barras_capital::domain::amount::Amount;
use barras_capital::domain::category_choice::{CategoryChoice, DefaultCategory};
use barras_capital::domain::draft::{DraftSource, ReadKind, ReadParts};
use barras_capital::domain::merchant::Merchant;
use barras_capital::domain::transaction_kind::TransactionKind;
use barras_kernel::Currency;
use serde_json::{Value, json};
use time::macros::datetime;
use utoipa::openapi::path::HttpMethod;

use super::{
    Fixture, IS_NOT_VALID, UNKNOWN_ID, assert_fields, cash, codes_and_statuses, identified, with,
};
use crate::tests::support::assert_error;

const PATH: &str = "/api/v1/drafts";

/// Gives the person a draft of the receipt `text`, and answers its id.
async fn read(fixture: &Fixture, text: &str, parts: Option<ReadParts>) -> String {
    let input = KeepReadingInput {
        user: fixture.user,
        source: DraftSource::Receipt,
        text: vec![text.to_owned()],
        account: None,
        parts,
    };
    let made = fixture.fakes.keep_reading().execute(input).await.unwrap();
    made.into_record().id.to_string()
}

fn lunch() -> ReadParts {
    let kind = TransactionKind::Expense;
    let category = DefaultCategory::read(kind, "groceries").unwrap();
    ReadParts {
        kind: Some(ReadKind::Category(CategoryChoice::Default(category))),
        amount: Some(Amount::new("2.5".parse().unwrap()).unwrap()),
        currency: Some(Currency::USD),
        occurred_at: Some(datetime!(2026-11-01 12:00 UTC)),
        merchant: Some(Merchant::parse("Tienda").unwrap()),
    }
}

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
async fn a_draft_is_answered_whole_with_its_possible_duplicate_and_the_list_the_same() {
    let fixture = Fixture::new();
    let account = fixture.created(cash()).await;
    let recorded = fixture
        .send_new("/api/v1/transactions", expense(&account))
        .await;
    let recorded = recorded.json()["data"]["transaction"].take();
    let id = read(&fixture, "one", Some(lunch())).await;

    let draft = fixture.send("GET", &format!("{PATH}/{id}"), None).await;
    assert_eq!(draft.status, 200, "{}", draft.json());
    let draft = draft.json()["data"].take();
    let expected = json!({
        "id": id,
        "source": "receipt",
        "state": "ready",
        "accountId": null,
        "kind": "expense",
        "amount": "2.50",
        "currency": "USD",
        "category": { "code": "groceries", "id": null },
        "occurredAt": "2026-11-01T12:00:00.000Z",
        "merchant": "Tienda",
        "possibleDuplicate": recorded,
        "createdAt": "2026-11-28T17:00:00.000Z"
    });
    assert_eq!(draft, expected);
    let listed = fixture.send("GET", PATH, None).await;
    let page = json!({ "items": [draft], "next": null });
    assert_eq!(listed.json()["data"], page);
}

#[tokio::test]
async fn an_unreadable_draft_says_nothing_more_and_is_confirmed_as_any() {
    let fixture = Fixture::new();
    let account = fixture.created(cash()).await;
    let id = read(&fixture, "one", None).await;
    let path = format!("{PATH}/{id}");

    let draft = fixture.send("GET", &path, None).await.json()["data"].take();
    assert_eq!(draft["state"], json!("unreadable"));
    for field in [
        "accountId",
        "kind",
        "amount",
        "currency",
        "category",
        "occurredAt",
        "merchant",
        "possibleDuplicate",
    ] {
        assert_eq!(draft[field], Value::Null, "{field}");
    }

    let body = identified(expense(&account));
    let confirm = format!("{path}/confirm");
    // Only `POST /transactions` starts a repetition: nobody may believe they turned one on here.
    let repeats = with(body.clone(), "repeatsMonthly", json!(true));
    let refused = fixture.send("POST", &confirm, Some(repeats)).await;
    assert_error(&refused, 400, "MALFORMED_REQUEST");
    let first = fixture.send("POST", &confirm, Some(body.clone())).await;
    assert_eq!(first.status, 201, "{}", first.json());
    assert_eq!(first.json()["data"]["transaction"]["id"], body["id"]);
    let repeat = fixture.send("POST", &confirm, Some(body)).await;
    assert_eq!(repeat.status, 200, "{}", repeat.json());
    assert_eq!(repeat.json()["data"], first.json()["data"]);
    let gone = fixture.send("GET", &path, None).await;
    assert_error(&gone, 404, "DRAFT_NOT_FOUND");
}

#[tokio::test]
async fn a_discard_answers_no_data_and_a_second_not_found() {
    let fixture = Fixture::new();
    let id = read(&fixture, "one", Some(lunch())).await;
    let path = format!("{PATH}/{id}");

    let discarded = fixture.send("DELETE", &path, None).await;
    assert_eq!(discarded.status, 200, "{}", discarded.json());
    assert_eq!(discarded.json()["data"], Value::Null);
    let again = fixture.send("DELETE", &path, None).await;
    assert_error(&again, 404, "DRAFT_NOT_FOUND");
}

#[tokio::test]
async fn both_parameters_of_the_list_are_judged_at_once() {
    let fixture = Fixture::new();
    let refused = fixture
        .send("GET", &format!("{PATH}?limit=51&after=x"), None)
        .await;
    let fields = json!({ "limit": [IS_NOT_VALID], "after": [IS_NOT_VALID] });
    assert_fields(&refused, &fields);
}

#[tokio::test]
async fn every_route_answers_unavailable_while_the_store_is_down() {
    let fixture = Fixture::new();
    fixture.fakes.drafts.outage.set(true);
    let one = format!("{PATH}/{UNKNOWN_ID}");
    let confirm = format!("{one}/confirm");

    for (method, path, body) in [
        ("GET", PATH, None),
        ("GET", one.as_str(), None),
        (
            "POST",
            confirm.as_str(),
            Some(identified(expense(UNKNOWN_ID))),
        ),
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
    let confirm = format!("{one}/confirm");
    let not_found = "DRAFT_NOT_FOUND";
    for (path, method, mut own, statuses) in [
        (
            PATH,
            HttpMethod::Get,
            vec!["VALIDATION_FAILED"],
            json!(["200", "401", "403", "422", "429", "503"]),
        ),
        (
            &one,
            HttpMethod::Get,
            vec![not_found],
            json!(["200", "401", "403", "404", "429", "503"]),
        ),
        (
            &confirm,
            HttpMethod::Post,
            vec![
                not_found,
                "ACCOUNT_NOT_FOUND",
                "BALANCE_OUT_OF_RANGE",
                "CATEGORY_NOT_FOUND",
                "RECORD_DELETED",
                "RECORD_ID_TAKEN",
                "TRANSACTION_DATE_NOT_VALID",
                "TRANSACTION_LIMIT_REACHED",
                "VALIDATION_FAILED",
            ],
            json!([
                "200", "201", "401", "403", "404", "409", "422", "429", "503"
            ]),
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
