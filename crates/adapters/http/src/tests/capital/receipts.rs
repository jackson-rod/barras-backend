//! `POST /receipts` (BAR-43 spec §3.10, §3.14): what it answers, the rules of its body, its codes.
//! `e2e_drafts` of `barras-api` drives it against the real stores.

use std::time::Duration;

use serde_json::{Value, json};
use utoipa::openapi::path::HttpMethod;

use super::{
    Fixture, IS_NOT_VALID, IS_REQUIRED, UNKNOWN_ID, assert_fields, cash, codes_and_statuses, with,
};
use crate::tests::support::assert_error;

const PATH: &str = "/api/v1/receipts";

fn line(text: &str, x: u32, y: u32) -> Value {
    let corner = |x, y| json!({ "x": x, "y": y });
    let corners = [
        corner(x, y),
        corner(x + 200, y),
        corner(x + 200, y + 20),
        corner(x, y + 20),
    ];
    json!({ "text": text, "corners": corners })
}

/// A receipt of November, its total apart from its label.
fn receipt(account: Option<&str>) -> Value {
    json!({
        "accountId": account,
        "lines": [
            line("Fogón de Marte", 0, 0),
            line("01/11/2026 14:30", 0, 30),
            line("TOTAL USD", 0, 60),
            line("12.50", 400, 62),
        ]
    })
}

#[tokio::test]
async fn a_receipt_answers_201_with_its_draft_and_200_when_it_is_sent_again() {
    let fixture = Fixture::new();
    let account = fixture.created(cash()).await;

    let first = fixture
        .send("POST", PATH, Some(receipt(Some(&account))))
        .await;
    assert_eq!(first.status, 201, "{}", first.json());
    let draft = first.json()["data"].take();
    let expected = json!({
        "id": draft["id"],
        "source": "receipt",
        "state": "ready",
        "accountId": account,
        "kind": "expense",
        "amount": "12.50",
        "currency": "USD",
        "category": null,
        "occurredAt": "2026-11-01T19:30:00.000Z",
        "merchant": "Fogón de Marte",
        "possibleDuplicate": null,
        "createdAt": "2026-11-28T17:00:00.000Z"
    });
    assert_eq!(draft, expected);

    let again = fixture
        .send("POST", PATH, Some(receipt(Some(&account))))
        .await;
    assert_eq!(again.status, 200, "{}", again.json());
    assert_eq!(again.json()["data"], expected);
}

#[tokio::test]
async fn one_that_says_too_little_is_an_unreadable_draft() {
    let fixture = Fixture::new();
    let body = json!({ "lines": [line("Fogón de Marte", 0, 0)] });
    let response = fixture.send("POST", PATH, Some(body)).await;
    assert_eq!(response.status, 201, "{}", response.json());
    let draft = response.json()["data"].take();
    assert_eq!(draft["state"], json!("unreadable"));
    assert_eq!(draft["merchant"], Value::Null);
}

#[tokio::test]
async fn every_rule_of_the_body_that_is_broken_is_named_and_nothing_sent_is_repeated() {
    let fixture = Fixture::new();
    let corners = |first: Value| {
        let other = json!({ "x": 0, "y": 0 });
        json!([first, other, other, other])
    };
    let at = |x: Value| corners(json!({ "x": x, "y": 0 }));
    let body = json!({
        "accountId": "SECRETO",
        "lines": [
            line("", 0, 0),
            line(&"ñ".repeat(201), 0, 0),
            { "text": "SECRETO" },
            { "corners": at(json!(0)) },
            { "text": "SECRETO", "corners": at(json!(100_001)) },
            { "text": "SECRETO", "corners": at(json!(-100_001)) },
            { "text": "SECRETO", "corners": corners(json!({})) },
            { "text": "SECRETO", "corners": [{ "x": 0, "y": 0 }] },
            { "text": "SECRETO", "corners": vec![json!({ "x": 0, "y": 0 }); 5] },
            line(&"ñ".repeat(200), 0, 0),
        ]
    });
    let refused = fixture.send("POST", PATH, Some(body)).await;
    let fields = json!({
        "accountId": [IS_NOT_VALID],
        "lines[0].text": [IS_NOT_VALID],
        "lines[1].text": [IS_NOT_VALID],
        "lines[2].corners": [IS_REQUIRED],
        "lines[3].text": [IS_REQUIRED],
        "lines[4].corners": [IS_NOT_VALID],
        "lines[5].corners": [IS_NOT_VALID],
        "lines[6].corners[0].x": [IS_REQUIRED],
        "lines[6].corners[0].y": [IS_REQUIRED],
        "lines[7].corners": [IS_NOT_VALID],
        "lines[8].corners": [IS_NOT_VALID],
    });
    assert_fields(&refused, &fields);

    // What serde refuses, one at a time.
    let half = at(json!(0.5));
    let upright = json!({ "x": 0, "y": 0, "width": 1, "height": 1 });
    for (line, field) in [
        (
            json!({ "text": "SECRETO", "corners": half }),
            "lines[0].corners[0].x",
        ),
        (
            json!({ "text": "SECRETO", "corners": upright }),
            "lines[0].corners",
        ),
        (json!({ "text": ["SECRETO"] }), "lines[0].text"),
        (json!("SECRETO"), "lines[0]"),
    ] {
        let refused = fixture
            .send("POST", PATH, Some(json!({ "lines": [line] })))
            .await;
        assert_error(&refused, 422, "VALIDATION_FAILED");
        let refused = refused.json();
        assert!(refused["error"]["fields"][field].is_array(), "{refused}");
        assert!(!refused.to_string().contains("SECRETO"), "{refused}");
    }
}

#[tokio::test]
async fn corners_of_no_area_are_taken_and_their_line_is_not_read() {
    let fixture = Fixture::new();
    let nowhere = vec![json!({ "x": -100_000, "y": 100_000 }); 4];
    let flat = json!({ "text": "TOTAL 9.999", "corners": nowhere });
    let body = json!({ "lines": [flat, line("TOTAL 5.000", 0, 0)] });
    let draft = fixture.send("POST", PATH, Some(body)).await;
    assert_eq!(draft.status, 201, "{}", draft.json());
    assert_eq!(
        draft.json()["data"]["amount"],
        "5000.00",
        "{}",
        draft.json()
    );
}

#[tokio::test]
async fn a_receipt_has_1_to_300_lines() {
    let fixture = Fixture::new();
    let of = |count: usize| {
        let lines: Vec<Value> = (0..30)
            .cycle()
            .take(count)
            .map(|at| line("a", 0, at))
            .collect();
        json!({ "lines": lines })
    };
    for (body, message) in [
        (json!({}), IS_REQUIRED),
        (json!({ "lines": null }), IS_REQUIRED),
        (of(0), IS_NOT_VALID),
        (of(301), IS_NOT_VALID),
        // Refused at one key, not one for each of its lines.
        (json!({ "lines": vec![json!({}); 301] }), IS_NOT_VALID),
    ] {
        let refused = fixture.send("POST", PATH, Some(body)).await;
        assert_fields(&refused, &json!({ "lines": [message] }));
    }
    assert_eq!(fixture.send("POST", PATH, Some(of(300))).await.status, 201);
}

#[tokio::test]
async fn an_account_no_one_has_is_not_found() {
    let fixture = Fixture::new();
    let refused = fixture
        .send("POST", PATH, Some(receipt(Some(UNKNOWN_ID))))
        .await;
    assert_error(&refused, 404, "ACCOUNT_NOT_FOUND");
}

#[tokio::test]
async fn past_the_limit_the_answer_says_when_to_try_again() {
    let fixture = Fixture::new();
    let wait = Duration::from_millis(59_001);
    fixture.fakes.reading_limits.refuse(fixture.user, wait);
    let refused = fixture.send("POST", PATH, Some(receipt(None))).await;
    assert_error(&refused, 429, "RATE_LIMITED");
    assert_eq!(refused.header("retry-after"), Some("60"));
    // A body that breaks a rule is refused before it is counted.
    let broken = with(receipt(None), "lines", json!([]));
    let refused = fixture.send("POST", PATH, Some(broken)).await;
    assert_error(&refused, 422, "VALIDATION_FAILED");
}

#[tokio::test]
async fn it_answers_unavailable_while_the_limit_or_the_store_is_down() {
    let fixture = Fixture::new();
    for outage in [
        &fixture.fakes.reading_limits.outage,
        &fixture.fakes.drafts.outage,
    ] {
        outage.set(true);
        let refused = fixture.send("POST", PATH, Some(receipt(None))).await;
        assert_error(&refused, 503, "CAPITAL_UNAVAILABLE");
        outage.set(false);
    }
}

#[test]
fn it_lists_its_own_codes_and_documents_their_statuses() {
    let fixture = Fixture::new();
    let expected = json!({
        "codes": [
            "ACCOUNT_NOT_FOUND",
            "CAPITAL_UNAVAILABLE",
            "DRAFT_LIMIT_REACHED",
            "PERMISSION_DENIED",
            "RATE_LIMITED",
            "RECEIPT_ALREADY_RECORDED",
            "TOKEN_EXPIRED",
            "UNAUTHENTICATED",
            "VALIDATION_FAILED",
        ],
        "tag": ["capital"],
        "statuses": ["200", "201", "401", "403", "404", "409", "422", "429", "503"]
    });
    let document = fixture.app.openapi();
    assert_eq!(
        codes_and_statuses(document, PATH, HttpMethod::Post),
        expected
    );
}
