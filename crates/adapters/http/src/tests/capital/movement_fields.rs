//! What each field of a movement takes (BAR-22 spec §3.7, §3.14; BAR-24 plan S3, S9): the
//! figures its kind carries and no other, each a decimal string by the pattern its document
//! gives, and an instant with its offset.

use regex::Regex;

use super::investments::{created, crypto, savings};
use super::movements::{EARLIER, buy, deposit, record};
use super::*;

/// The figures of a movement, one of each.
fn all_figures(kind: &str) -> Value {
    json!({
        "kind": kind,
        "occurredAt": EARLIER,
        "quantity": "1",
        "unitPrice": "1",
        "amount": "1"
    })
}

/// The field errors of `body`, or `null` when no field is refused.
async fn refused_fields(fixture: &Fixture, investment: &str, body: Value) -> Value {
    let response = record(fixture, investment, body).await;
    response.json()["error"]["fields"].take()
}

#[tokio::test]
async fn a_kind_requires_the_figures_it_carries_and_refuses_the_others() {
    let fixture = Fixture::new();
    let id = created(&fixture, crypto()).await;
    for (kind, carried) in [
        ("buy", &["quantity", "unitPrice"][..]),
        ("sell", &["quantity", "unitPrice"]),
        ("price_update", &["unitPrice"]),
        ("dividend", &["amount"]),
        ("deposit", &["amount"]),
        ("withdrawal", &["amount"]),
        ("interest", &["amount"]),
    ] {
        let figures = ["quantity", "unitPrice", "amount"];
        let fields = |of_the_kind: bool, message: &str| -> Value {
            figures
                .iter()
                .filter(|figure| carried.contains(figure) == of_the_kind)
                .map(|figure| ((*figure).to_owned(), json!([message])))
                .collect::<serde_json::Map<_, _>>()
                .into()
        };
        let absent = json!({ "kind": kind, "occurredAt": EARLIER });
        let null = figures.iter().fold(absent.clone(), |body, figure| {
            with(body, figure, Value::Null)
        });

        for body in [absent, null] {
            assert_eq!(
                refused_fields(&fixture, &id, body).await,
                fields(true, IS_REQUIRED),
                "{kind}"
            );
        }
        // One message each, though what was sent is no figure either.
        let malformed = figures
            .iter()
            .filter(|figure| !carried.contains(figure))
            .fold(all_figures(kind), |body, figure| {
                with(body, figure, json!("x"))
            });
        for body in [all_figures(kind), malformed] {
            assert_eq!(
                refused_fields(&fixture, &id, body).await,
                fields(false, IS_NOT_VALID),
                "{kind}"
            );
        }
    }
}

#[tokio::test]
async fn an_account_goes_with_the_kinds_that_move_one_and_each_of_its_fields_is_judged() {
    let fixture = Fixture::new();
    let id = created(&fixture, crypto()).await;
    let named = json!({ "id": UNKNOWN_ID });
    for kind in ["price_update", "dividend", "interest"] {
        let figure = if kind == "price_update" {
            "unitPrice"
        } else {
            "amount"
        };
        let body = json!({ "kind": kind, "occurredAt": EARLIER, figure: "1" });
        let body = with(body, "account", named.clone());
        assert_eq!(
            refused_fields(&fixture, &id, body).await,
            json!({ "account": [IS_NOT_VALID] }),
            "{kind}"
        );
    }
    for (account, refused) in [
        (json!({}), json!({ "account.id": [IS_REQUIRED] })),
        (
            json!({ "id": "x", "amount": "0" }),
            json!({ "account.id": [IS_NOT_VALID], "account.amount": [IS_NOT_VALID] }),
        ),
    ] {
        // With a kind that moves one, and with none known.
        for (kind, mut fields) in [("sell", refused.clone()), ("gift", refused)] {
            let mut body = with(buy("1", "1"), "kind", json!(kind));
            body["account"] = account.clone();
            if kind == "gift" {
                fields["kind"] = json!([IS_NOT_ACCEPTED]);
            }
            assert_eq!(refused_fields(&fixture, &id, body).await, fields, "{kind}");
        }
    }
}

#[tokio::test]
async fn without_a_known_kind_each_figure_sent_is_judged_by_its_form_alone() {
    let fixture = Fixture::new();
    let id = created(&fixture, crypto()).await;
    for (kind, refused) in [
        (Value::Null, IS_REQUIRED),
        (json!("gift"), IS_NOT_ACCEPTED),
        (json!("Buy"), IS_NOT_ACCEPTED),
        (json!(""), IS_NOT_ACCEPTED),
    ] {
        let nothing = json!({ "kind": kind, "occurredAt": EARLIER });
        let figures = with(all_figures("buy"), "kind", kind.clone());
        for body in [nothing, figures] {
            assert_eq!(
                refused_fields(&fixture, &id, body).await,
                json!({ "kind": [refused] }),
                "{kind}"
            );
        }

        let malformed = json!({
            "kind": kind,
            "occurredAt": "today",
            "quantity": "one",
            "unitPrice": "-1",
            "amount": "1.001"
        });
        let response = record(&fixture, &id, malformed).await;
        assert_fields(
            &response,
            &json!({
                "amount": [IS_NOT_VALID],
                "kind": [refused],
                "occurredAt": [IS_NOT_VALID],
                "quantity": [IS_NOT_VALID],
                "unitPrice": [IS_NOT_VALID]
            }),
        );
        let text = String::from_utf8_lossy(response.bytes()).into_owned();
        for sent in ["gift", "Buy", "today", "\"one\"", "-1", "1.001"] {
            assert!(!text.contains(sent), "{sent}: {text}");
        }
    }
}

#[tokio::test]
async fn an_empty_body_has_its_id_its_kind_and_its_date_required() {
    let fixture = Fixture::new();
    let id = created(&fixture, crypto()).await;
    let path = format!("/api/v1/investments/{id}/movements");

    let empty = fixture.send("POST", &path, Some(json!({}))).await;

    let required = json!([IS_REQUIRED]);
    assert_fields(
        &empty,
        &json!({ "id": required, "kind": required, "occurredAt": required }),
    );
}

#[tokio::test]
async fn a_figure_sent_as_a_number_is_not_read() {
    let fixture = Fixture::new();
    let id = created(&fixture, crypto()).await;
    for (field, body) in [
        ("quantity", buy("1", "1")),
        ("unitPrice", buy("1", "1")),
        ("amount", deposit("1")),
    ] {
        for number in [json!(1), json!(0.1)] {
            assert_eq!(
                refused_fields(&fixture, &id, with(body.clone(), field, number)).await,
                json!({ field: ["expected a string"] })
            );
        }
    }
}

#[tokio::test]
async fn a_field_a_movement_does_not_name_is_malformed() {
    let fixture = Fixture::new();
    let id = created(&fixture, crypto()).await;

    let response = record(&fixture, &id, with(buy("1", "1"), "currency", json!("USD"))).await;

    assert_error(&response, 400, "MALFORMED_REQUEST");
}

#[tokio::test]
async fn a_date_is_an_rfc_3339_instant_with_its_offset_answered_in_utc() {
    let fixture = Fixture::new();
    let id = created(&fixture, crypto()).await;
    for at in [
        "",
        "today",
        "1734480000",
        "2026-11-28",
        "2026-11-28T10:00:00",
        "2026-11-28T10:00:00-05",
        "2026-11-28T10:00:00 -05:00",
        " 2026-11-28T10:00:00Z",
        "2026-11-28T10:00:00Z ",
        "2026-02-30T10:00:00Z",
        "2026-11-28T24:00:00Z",
        "+2026-11-28T10:00:00Z",
    ] {
        assert_eq!(
            refused_fields(&fixture, &id, with(buy("1", "1"), "occurredAt", json!(at))).await,
            json!({ "occurredAt": [IS_NOT_VALID] }),
            "{at}"
        );
    }
    for (at, answered) in [
        ("2026-11-28T10:00:00-05:00", "2026-11-28T15:00:00.000Z"),
        (
            "2026-11-28T00:30:00.123456+05:45",
            "2026-11-27T18:45:00.123Z",
        ),
        ("2026-11-28t15:00:00z", "2026-11-28T15:00:00.000Z"),
    ] {
        let response = record(&fixture, &id, with(buy("1", "1"), "occurredAt", json!(at))).await;

        assert_eq!(
            response.json()["data"]["movement"]["occurredAt"],
            answered,
            "{at}"
        );
    }
}

#[tokio::test]
async fn a_figure_goes_out_plain_with_its_trailing_zeros_dropped() {
    let fixture = Fixture::new();
    let schemas = schemas(&fixture);
    for (quantity, unit_price, held, last_price, value) in [
        ("1.50", "0.00", "1.5", "0", "0.00"),
        ("100", "20", "100", "20", "2000.00"),
        (
            "0.000000000000000001",
            "1",
            "0.000000000000000001",
            "1",
            "0.00",
        ),
        (
            "1",
            "0.000000000000000001",
            "1",
            "0.000000000000000001",
            "0.00",
        ),
        (
            "999999999999999999.99",
            "1",
            "999999999999999999.99",
            "1",
            "999999999999999999.99",
        ),
        (
            "999999999999999999.9999999999",
            "0",
            "999999999999999999.9999999999",
            "0",
            "0.00",
        ),
        (
            "0.1",
            "123456789012345678.1234567891",
            "0.1",
            "123456789012345678.1234567891",
            "12345678901234567.81",
        ),
    ] {
        let id = created(&fixture, crypto()).await;

        let response = record(&fixture, &id, buy(quantity, unit_price)).await;

        let data = &response.json()["data"];
        assert_eq!(data["movement"]["quantity"], held);
        assert_eq!(data["movement"]["unitPrice"], last_price);
        for (field, expected) in [
            ("quantity", held),
            ("lastPrice", last_price),
            ("value", value),
        ] {
            assert_eq!(data["investment"][field], expected, "{field}");
            let pattern = pattern(&schemas["Investment"]["properties"][field]);
            assert!(pattern.is_match(expected), "{field}: {expected}");
        }
    }
}

#[tokio::test]
async fn an_amount_goes_out_at_two_places() {
    let fixture = Fixture::new();
    let schemas = schemas(&fixture);
    let pattern = pattern(&schemas["Movement"]["properties"]["amount"]);
    for (amount, answered) in [
        ("0.01", "0.01"),
        ("10", "10.00"),
        ("999999999999999999.99", "999999999999999999.99"),
    ] {
        let id = created(&fixture, savings()).await;

        let response = record(&fixture, &id, deposit(amount)).await;

        assert_eq!(response.json()["data"]["movement"]["amount"], answered);
        assert!(pattern.is_match(answered), "{answered}");
    }
}

/// The schemas of the app's document.
fn schemas(fixture: &Fixture) -> Value {
    serde_json::to_value(fixture.app.openapi()).unwrap()["components"]["schemas"].take()
}

fn pattern(schema: &Value) -> Regex {
    Regex::new(schema["pattern"].as_str().unwrap()).unwrap()
}

/// Texts at and past each edge of a figure's form.
const TEXTS: [&str; 33] = [
    "0",
    "0.00",
    "1",
    "01",
    "1.5",
    "1.50",
    "1.500",
    "0.01",
    "0.001",
    "0.000000000000000001",
    "0.0000000000000000001",
    "1.0000000000000000000",
    "999999999999999999",
    "999999999999999999.99",
    "1000000000000000000",
    "0000000000000000001",
    "123456789012345678.1234567891",
    "123456789012345678.12345678912",
    "",
    " ",
    "-",
    "+1",
    "-1",
    "-0",
    " 1",
    "1 ",
    "1\n",
    "1e3",
    "1E-3",
    "1.",
    ".5",
    "1,5",
    "1_000",
];

#[tokio::test]
async fn the_pattern_of_each_figure_and_its_reader_accept_the_same_texts() {
    let fixture = Fixture::new();
    let schemas = schemas(&fixture);
    let id = created(&fixture, crypto()).await;
    // What a pattern cannot say, which each field's description does.
    let zeros = ["0", "0.00"];
    let digits = "123456789012345678.12345678912";
    for field in ["quantity", "unitPrice", "amount"] {
        let pattern = pattern(&schemas["NewMovement"]["properties"][field]);
        for text in TEXTS {
            let described = (field != "unitPrice" && zeros.contains(&text))
                || (field != "amount" && text == digits);
            // Its kind unknown, the movement is refused whatever its figure says.
            let body = json!({ "kind": "gift", "occurredAt": EARLIER, field: text });

            let refused = refused_fields(&fixture, &id, body).await;

            let accepted = refused.get(field).is_none();
            assert_eq!(
                accepted,
                pattern.is_match(text) && !described,
                "{field}: {text:?}"
            );
        }
    }
}

#[test]
fn a_movement_s_document_says_which_fields_it_takes_and_which_may_be_null() {
    let fixture = Fixture::new();
    let schema = &schemas(&fixture)["NewMovement"];

    assert_eq!(schema["required"], json!(["id", "kind", "occurredAt"]));
    assert_eq!(schema["additionalProperties"], json!(false));
    for field in ["kind", "occurredAt"] {
        assert_eq!(schema["properties"][field]["type"], "string", "{field}");
    }
    for field in ["quantity", "unitPrice", "amount"] {
        assert_eq!(
            schema["properties"][field]["type"],
            json!(["string", "null"]),
            "{field}"
        );
    }
}
