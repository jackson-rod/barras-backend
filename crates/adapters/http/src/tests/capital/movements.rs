//! The three routes of an investment's movements (BAR-24 plan R1-R3, S2, S8, S9): what each
//! answers, its pages, and the module's codes. What each field of a movement takes is in
//! `movement_fields`.

use barras_capital::application::RecordMovementInput;
use barras_capital::domain::investment::InvestmentId;
use barras_capital::domain::limits::MOVEMENT_LIMIT;
use barras_capital::domain::movement::{MovementFigures, MovementId, NewMovement};
use barras_capital::domain::movement_kind::MovementKind;
use barras_capital::domain::quantity::UnitPrice;

use super::investments::{archive, created, created_by_another, crypto, savings};
use super::*;

/// 15:00 UTC, two hours before the fixture's clock.
pub(super) const EARLIER: &str = "2026-11-28T10:00:00-05:00";

pub(super) fn buy(quantity: &str, unit_price: &str) -> Value {
    json!({ "kind": "buy", "occurredAt": EARLIER, "quantity": quantity, "unitPrice": unit_price })
}

pub(super) fn deposit(amount: &str) -> Value {
    json!({ "kind": "deposit", "occurredAt": EARLIER, "amount": amount })
}

fn price_update(unit_price: &str) -> Value {
    json!({ "kind": "price_update", "occurredAt": EARLIER, "unitPrice": unit_price })
}

pub(super) async fn record(fixture: &Fixture, investment: &str, body: Value) -> TestResponse {
    fixture
        .send_new(&format!("/api/v1/investments/{investment}/movements"), body)
        .await
}

/// Records the movement `body` describes, and answers the data of its 201.
async fn recorded(fixture: &Fixture, investment: &str, body: Value) -> Value {
    let response = record(fixture, investment, body).await;
    assert_eq!(response.status, 201, "{}", response.json());
    response.json()["data"].take()
}

async fn page(fixture: &Fixture, investment: &str, query: &str) -> TestResponse {
    fixture
        .send(
            "GET",
            &format!("/api/v1/investments/{investment}/movements{query}"),
            None,
        )
        .await
}

async fn delete(fixture: &Fixture, investment: &str, movement: &str) -> TestResponse {
    fixture
        .send(
            "DELETE",
            &format!("/api/v1/investments/{investment}/movements/{movement}"),
            None,
        )
        .await
}

/// Every page of `limit` movements, followed through `next` to the last.
async fn pages(fixture: &Fixture, investment: &str, limit: usize) -> Vec<Vec<Value>> {
    let mut pages = Vec::new();
    let mut query = format!("?limit={limit}");
    loop {
        let mut data = page(fixture, investment, &query).await.json()["data"].take();
        pages.push(data["items"].as_array_mut().unwrap().split_off(0));
        match data["next"].as_str() {
            Some(next) => query = format!("?limit={limit}&after={next}"),
            None => return pages,
        }
    }
}

#[tokio::test]
async fn a_record_answers_201_with_the_movement_and_the_investment_as_it_now_stands() {
    let fixture = Fixture::new();
    let id = created(&fixture, crypto()).await;

    let response = record(&fixture, &id, buy("0.50", "60000.10")).await;

    assert_eq!(response.status, 201);
    let data = &response.json()["data"];
    let movement = data["movement"]["id"].as_str().unwrap();
    assert_eq!(
        barras_kernel::parse_uuid(movement)
            .unwrap()
            .get_version_num(),
        7
    );
    assert_eq!(
        *data,
        json!({
            "movement": {
                "id": movement,
                "kind": "buy",
                "occurredAt": "2026-11-28T15:00:00.000Z",
                "quantity": "0.5",
                "unitPrice": "60000.1",
                "amount": null,
                "account": null
            },
            "investment": {
                "id": id,
                "name": "Bitcoin",
                "class": "crypto",
                "institution": "binance",
                "currency": "USD",
                "instrumentId": null,
                "quantity": "0.5",
                "lastPrice": "60000.1",
                "value": "30000.05", "valuedBy": "entered", "quoteAt": null
            },
            "account": null
        })
    );
}

#[tokio::test]
async fn a_movement_answers_the_figures_its_kind_carries_and_null_for_the_others() {
    let fixture = Fixture::new();
    let bitcoin = created(&fixture, crypto()).await;
    let bank = created(&fixture, savings()).await;

    let price = recorded(&fixture, &bitcoin, price_update("7")).await;
    let cash = recorded(&fixture, &bank, deposit("1500.5")).await;

    for (movement, figures) in [
        (
            &price["movement"],
            json!({ "quantity": null, "unitPrice": "7", "amount": null }),
        ),
        (
            &cash["movement"],
            json!({ "quantity": null, "unitPrice": null, "amount": "1500.50" }),
        ),
    ] {
        for field in ["quantity", "unitPrice", "amount"] {
            assert_eq!(movement.get(field), figures.get(field), "{field}");
        }
    }
}

#[tokio::test]
async fn a_record_answers_the_movement_the_list_then_gives() {
    let fixture = Fixture::new();
    let id = created(&fixture, crypto()).await;
    let first = recorded(&fixture, &id, buy("2", "3")).await["movement"].take();
    let ahead = with(
        price_update("4"),
        "occurredAt",
        json!("2026-11-28T17:01:00Z"),
    );
    let second = recorded(&fixture, &id, ahead).await["movement"].take();
    assert_eq!(second["occurredAt"], "2026-11-28T17:00:00.000Z");

    let response = page(&fixture, &id, "").await;

    assert_eq!(response.status, 200);
    assert_eq!(
        response.json()["data"],
        json!({ "items": [second, first], "next": null })
    );
}

#[tokio::test]
async fn a_page_followed_to_its_end_gives_every_movement_once() {
    let fixture = Fixture::new();
    let id = created(&fixture, savings()).await;
    let mut newest_first = Vec::new();
    for at in [
        "2026-11-26T12:00:00Z",
        "2026-11-27T12:00:00Z",
        "2026-11-27T12:00:00Z",
        "2026-11-27T12:00:00Z",
        "2026-11-27T12:00:00Z",
        "2026-11-28T12:00:00Z",
    ] {
        let body = with(deposit("1"), "occurredAt", json!(at));
        newest_first.insert(0, recorded(&fixture, &id, body).await["movement"].take());
    }

    for (limit, sizes) in [
        (1, vec![1; 6]),
        (2, vec![2, 2, 2]),
        (4, vec![4, 2]),
        (50, vec![6]),
    ] {
        let pages = pages(&fixture, &id, limit).await;

        assert_eq!(pages.iter().map(Vec::len).collect::<Vec<_>>(), sizes);
        assert_eq!(pages.concat(), newest_first, "{limit}");
    }
}

#[tokio::test]
async fn a_page_holds_20_movements_unless_the_query_says_otherwise() {
    let fixture = Fixture::new();
    let id = created(&fixture, savings()).await;
    for _ in 0..21 {
        recorded(&fixture, &id, deposit("1")).await;
    }

    let data = page(&fixture, &id, "").await.json()["data"].take();

    assert_eq!(data["items"].as_array().unwrap().len(), 20);
    assert!(data["next"].is_string());
}

#[tokio::test]
async fn each_parameter_of_a_page_that_breaks_its_rule_is_named_at_once() {
    let fixture = Fixture::new();
    let id = created(&fixture, savings()).await;
    for (query, fields) in [
        ("?limit=0", json!({ "limit": [IS_NOT_VALID] })),
        ("?limit=51", json!({ "limit": [IS_NOT_VALID] })),
        ("?limit=-1", json!({ "limit": [IS_NOT_VALID] })),
        ("?limit=ten", json!({ "limit": [IS_NOT_VALID] })),
        ("?after=", json!({ "after": [IS_NOT_VALID] })),
        ("?after=somewhere", json!({ "after": [IS_NOT_VALID] })),
        (
            "?after=1734480000000000",
            json!({ "after": [IS_NOT_VALID] }),
        ),
        (
            "?limit=0&after=somewhere",
            json!({ "after": [IS_NOT_VALID], "limit": [IS_NOT_VALID] }),
        ),
    ] {
        let response = page(&fixture, &id, query).await;

        assert_fields(&response, &fields);
        assert!(!String::from_utf8_lossy(response.bytes()).contains("somewhere"));
    }
    for query in ["?color=blue", "?limit=1&limit=2"] {
        let response = page(&fixture, &id, query).await;

        assert_error(&response, 400, "MALFORMED_REQUEST");
    }
}

#[tokio::test]
async fn a_delete_answers_the_investment_without_the_movement() {
    let fixture = Fixture::new();
    let id = created(&fixture, crypto()).await;
    let bought = recorded(&fixture, &id, buy("2", "3")).await["investment"].take();
    let priced = recorded(&fixture, &id, price_update("4")).await;
    assert_eq!(priced["investment"]["value"], "8.00");
    let movement = priced["movement"]["id"].as_str().unwrap();

    let response = delete(&fixture, &id, movement).await;

    assert_eq!(response.status, 200);
    assert_eq!(
        response.json()["data"],
        json!({ "investment": bought, "account": null })
    );
    let again = delete(&fixture, &id, movement).await;
    assert_error(&again, 404, "MOVEMENT_NOT_FOUND");
}

#[tokio::test]
async fn a_movement_with_an_account_answers_what_it_moved_there_and_the_account_after_it() {
    let fixture = Fixture::new();
    let id = created(&fixture, crypto()).await;
    let dollars = fixture.created(cash()).await;
    let body = with(buy("0.5", "3"), "account", json!({ "id": dollars }));

    let done = recorded(&fixture, &id, body).await;

    let named = json!({ "id": dollars, "amount": "1.50" });
    assert_eq!(done["movement"]["account"], named);
    assert_eq!(done["account"]["id"], json!(dollars));
    assert_eq!(done["account"]["balance"], "-1.50");
    let listed = page(&fixture, &id, "").await.json()["data"]["items"].take();
    assert_eq!(listed, json!([done["movement"]]));

    let movement = done["movement"]["id"].as_str().unwrap();
    let deleted = delete(&fixture, &id, movement).await.json()["data"].take();
    assert_eq!(deleted["investment"]["quantity"], "0");
    assert_eq!(deleted["account"]["balance"], "0.00");
}

#[tokio::test]
async fn an_account_answers_the_codes_of_its_own() {
    let fixture = Fixture::new();
    let id = created(&fixture, crypto()).await;
    let pesos = fixture.created(bank()).await;
    for (account, status, code) in [
        (json!({ "id": UNKNOWN_ID }), 404, "ACCOUNT_NOT_FOUND"),
        (json!({ "id": pesos }), 422, "CONVERTED_AMOUNT_NOT_VALID"),
    ] {
        let body = with(buy("1", "1"), "account", account);
        assert_error(&record(&fixture, &id, body).await, status, code);
    }
    let body = with(
        buy("1", "1"),
        "account",
        json!({ "id": pesos, "amount": "4000" }),
    );
    let done = recorded(&fixture, &id, body).await;
    assert_eq!(done["movement"]["account"]["amount"], "4000.00");
}

#[tokio::test]
async fn a_kind_the_class_does_not_take_answers_its_own_code() {
    let fixture = Fixture::new();
    let bitcoin = created(&fixture, crypto()).await;
    let bank = created(&fixture, savings()).await;

    for (investment, body) in [
        (&bitcoin, deposit("1")),
        (&bitcoin, with(deposit("1"), "kind", json!("dividend"))),
        (&bank, buy("1", "1")),
        (&bank, price_update("1")),
    ] {
        let response = record(&fixture, investment, body).await;

        assert_error(&response, 422, "MOVEMENT_KIND_NOT_ALLOWED");
        assert_eq!(response.json()["error"].get("fields"), None);
    }
}

#[tokio::test]
async fn a_date_past_the_clock_or_before_1900_answers_its_own_code() {
    let fixture = Fixture::new();
    let id = created(&fixture, crypto()).await;

    for at in [
        "2026-11-28T17:05:00.000001Z",
        "1900-01-01T04:59:59Z",
        // Past the last year and before the first that an instant in UTC can be written in.
        "9999-12-31T23:59:59-23:59",
        "0000-01-01T00:00:00+23:59",
    ] {
        let response = record(
            &fixture,
            &id,
            with(price_update("1"), "occurredAt", json!(at)),
        )
        .await;

        assert_error(&response, 422, "MOVEMENT_DATE_NOT_VALID");
        assert_eq!(response.json()["error"].get("fields"), None);
    }
}

#[tokio::test]
async fn a_holding_that_would_go_below_zero_answers_a_conflict() {
    let fixture = Fixture::new();
    let id = created(&fixture, crypto()).await;
    let bought = recorded(&fixture, &id, buy("1", "1")).await["movement"]["id"].take();
    let sell = with(buy("1", "1"), "kind", json!("sell"));

    let more = with(sell.clone(), "quantity", json!("1.000000000000000001"));
    let response = record(&fixture, &id, more).await;
    assert_error(&response, 409, "HOLDING_WOULD_BE_NEGATIVE");

    recorded(&fixture, &id, sell).await;
    let response = delete(&fixture, &id, bought.as_str().unwrap()).await;
    assert_error(&response, 409, "HOLDING_WOULD_BE_NEGATIVE");
}

#[tokio::test]
async fn a_holding_out_of_range_answers_a_conflict_on_a_record_and_on_a_delete() {
    let fixture = Fixture::new();
    let id = created(&fixture, crypto()).await;
    recorded(&fixture, &id, buy("10000000000", "0")).await;

    let response = record(&fixture, &id, buy("0.000000000000000001", "0")).await;
    assert_error(&response, 409, "HOLDING_OUT_OF_RANGE");

    let at = |price, at: &str| with(price_update(price), "occurredAt", json!(at));
    let last = recorded(&fixture, &id, at("0", "2026-11-28T16:00:00Z")).await["movement"].take();
    recorded(&fixture, &id, at("100000000", "2026-11-28T15:30:00Z")).await;

    // Without the last price, of 0, the holding is worth 10^18 at the one before it.
    let response = delete(&fixture, &id, last["id"].as_str().unwrap()).await;
    assert_error(&response, 409, "HOLDING_OUT_OF_RANGE");
}

#[tokio::test]
async fn an_investment_past_its_movements_limit_answers_a_conflict() {
    let fixture = Fixture::new();
    let id = created(&fixture, crypto()).await;
    let input = || RecordMovementInput {
        user: fixture.user,
        investment: InvestmentId::from_uuid(barras_kernel::parse_uuid(&id).unwrap()),
        id: MovementId::from_uuid(uuid_at(NOW)),
        movement: NewMovement::new(
            MovementKind::PriceUpdate,
            NOW,
            MovementFigures::Price {
                unit_price: UnitPrice::ONE,
            },
        )
        .unwrap(),
        account: None,
    };
    for _ in 0..MOVEMENT_LIMIT {
        let recorded = fixture.fakes.record_movement().execute(input()).await;
        assert!(recorded.is_ok());
    }

    let response = record(&fixture, &id, price_update("1")).await;

    assert_error(&response, 409, "MOVEMENT_LIMIT_REACHED");
}

#[tokio::test]
async fn an_id_that_names_no_investment_of_the_person_answers_not_found() {
    let fixture = Fixture::new();
    let others_id = created_by_another(&fixture).await;
    let archived_id = created(&fixture, savings()).await;
    assert_eq!(archive(&fixture, &archived_id).await.status, 200);

    for id in [UNKNOWN_ID, others_id.as_str(), archived_id.as_str()] {
        for response in [
            page(&fixture, id, "").await,
            record(&fixture, id, deposit("1")).await,
            delete(&fixture, id, UNKNOWN_ID).await,
        ] {
            assert_error(&response, 404, "INVESTMENT_NOT_FOUND");
        }
    }
}

#[tokio::test]
async fn a_movement_of_another_investment_answers_not_found() {
    let fixture = Fixture::new();
    let id = created(&fixture, savings()).await;
    let other = created(&fixture, savings()).await;
    let movement = recorded(&fixture, &other, deposit("1")).await["movement"]["id"].take();

    for movement in [UNKNOWN_ID, movement.as_str().unwrap()] {
        let response = delete(&fixture, &id, movement).await;

        assert_error(&response, 404, "MOVEMENT_NOT_FOUND");
    }
}

#[tokio::test]
async fn every_route_answers_unavailable_while_the_store_is_down() {
    let fixture = Fixture::new();
    fixture.fakes.investments.outage.set(true);

    for response in [
        page(&fixture, UNKNOWN_ID, "").await,
        record(&fixture, UNKNOWN_ID, deposit("1")).await,
        delete(&fixture, UNKNOWN_ID, UNKNOWN_ID).await,
    ] {
        assert_error(&response, 503, "CAPITAL_UNAVAILABLE");
    }
}

#[tokio::test]
async fn a_path_whose_id_is_no_id_answers_route_not_found() {
    let fixture = Fixture::new();
    let upper = UNKNOWN_ID.to_uppercase();

    for id in ["not-an-id", upper.as_str()] {
        for response in [
            page(&fixture, id, "").await,
            record(&fixture, id, deposit("1")).await,
            delete(&fixture, id, UNKNOWN_ID).await,
            delete(&fixture, UNKNOWN_ID, id).await,
        ] {
            assert_error(&response, 404, "ROUTE_NOT_FOUND");
        }
    }
}

#[tokio::test]
async fn a_request_with_two_ids_is_logged_and_counted_under_its_template() {
    let fixture = Fixture::new();
    let id = created(&fixture, savings()).await;
    let movement = recorded(&fixture, &id, deposit("1")).await["movement"]["id"].take();
    let path = format!(
        "/api/v1/investments/{id}/movements/{}",
        movement.as_str().unwrap()
    );

    let request = Fixture::request("DELETE", &path, TOKEN, None);
    let (response, lines) = send_logged_json(&fixture.client, request).await;

    assert_eq!(response.status, 200);
    let template = "/api/v1/investments/{id}/movements/{movementId}";
    assert!(
        lines
            .iter()
            .any(|line| line["fields"]["message"] == "request finished"
                && line["spans"][0]["path"] == template),
        "{lines:?}"
    );
    for line in &lines {
        assert!(!line.to_string().contains(&id), "{line}");
    }
    let rendered = fixture.metrics.render().unwrap();
    assert!(
        rendered.contains(&format!(
            r#"http_requests_total{{method="DELETE",path="{template}",status="200"}} 1"#
        )),
        "{rendered}"
    );
    assert!(!rendered.contains(&id), "{rendered}");
}
