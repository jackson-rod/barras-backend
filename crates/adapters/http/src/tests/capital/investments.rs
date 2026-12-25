//! The four routes of investments (BAR-24 plan S2, S9), and an investment's link to an
//! instrument (BAR-33 plan R8). What their movements make of the figures is in `movements`.

use barras_capital::domain::asset_class::AssetClass;
use barras_capital::domain::limits::INVESTMENT_LIMIT;
use barras_capital::testing::FAKE_MARKET_SOURCE;
use barras_kernel::{Currency, InstrumentId};

use super::movements::{deposit, record};
use super::*;

pub(super) fn crypto() -> Value {
    json!({ "name": "Bitcoin", "class": "crypto", "institution": "binance", "currency": "USD" })
}

pub(super) fn savings() -> Value {
    json!({ "name": "CDT", "class": "bank", "institution": "bancolombia", "currency": "COP" })
}

fn rename() -> Value {
    json!({ "name": "Mía", "institution": "nequi" })
}

pub(super) async fn create(fixture: &Fixture, body: Value) -> TestResponse {
    fixture.send_new("/api/v1/investments", body).await
}

/// Creates the investment `body` describes, and answers its id.
pub(super) async fn created(fixture: &Fixture, body: Value) -> String {
    let response = create(fixture, body).await;
    assert_eq!(response.status, 201, "{}", response.json());
    response.json()["data"]["id"].as_str().unwrap().to_owned()
}

/// Creates an investment of another person, and answers its id.
pub(super) async fn created_by_another(fixture: &Fixture) -> String {
    let request = Fixture::request(
        "POST",
        "/api/v1/investments",
        OTHER_TOKEN,
        Some(identified(savings())),
    );
    let response = fixture.client.send(request).await;
    assert_eq!(response.status, 201, "{}", response.json());
    response.json()["data"]["id"].as_str().unwrap().to_owned()
}

async fn list(fixture: &Fixture) -> TestResponse {
    fixture.send("GET", "/api/v1/investments", None).await
}

async fn update(fixture: &Fixture, id: &str, body: Value) -> TestResponse {
    fixture
        .send("PUT", &format!("/api/v1/investments/{id}"), Some(body))
        .await
}

pub(super) async fn archive(fixture: &Fixture, id: &str) -> TestResponse {
    fixture
        .send("POST", &format!("/api/v1/investments/{id}/archive"), None)
        .await
}

#[tokio::test]
async fn a_create_answers_201_with_an_investment_that_holds_nothing() {
    let fixture = Fixture::new();

    let response = create(&fixture, crypto()).await;

    assert_eq!(response.status, 201);
    let body = response.json();
    let id = body["data"]["id"].as_str().unwrap();
    assert_eq!(barras_kernel::parse_uuid(id).unwrap().get_version_num(), 7);
    assert_eq!(
        body["data"],
        json!({
            "id": id,
            "name": "Bitcoin",
            "class": "crypto",
            "institution": "binance",
            "currency": "USD",
            "instrumentId": null,
            "quantity": "0",
            "lastPrice": null,
            "value": "0.00",
            "valuedBy": "entered",
            "quoteAt": null
        })
    );
}

#[tokio::test]
async fn the_list_answers_the_active_investments_of_the_person_alone() {
    let fixture = Fixture::new();
    let kept = create(&fixture, crypto()).await.json()["data"].take();
    let archived = created(&fixture, savings()).await;
    assert_eq!(archive(&fixture, &archived).await.status, 200);
    created_by_another(&fixture).await;

    let response = list(&fixture).await;

    assert_eq!(response.status, 200);
    assert_eq!(
        response.json()["data"],
        json!({ "investments": [kept], "sources": [] })
    );
}

#[tokio::test]
async fn an_update_answers_the_investment_with_its_class_currency_and_figures_kept() {
    let fixture = Fixture::new();
    let id = created(&fixture, savings()).await;
    record(&fixture, &id, deposit("1500.5")).await;

    let response = update(
        &fixture,
        &id,
        json!({ "name": "  Bolsillo ", "institution": "nequi" }),
    )
    .await;

    assert_eq!(response.status, 200);
    assert_eq!(
        response.json()["data"],
        json!({
            "id": id,
            "name": "Bolsillo",
            "class": "bank",
            "institution": "nequi",
            "currency": "COP",
            "instrumentId": null,
            "quantity": "1500.5",
            "lastPrice": "1",
            "value": "1500.50",
            "valuedBy": "entered",
            "quoteAt": null
        })
    );
}

#[tokio::test]
async fn an_archive_answers_200_with_no_data() {
    let fixture = Fixture::new();
    let id = created(&fixture, crypto()).await;

    let response = archive(&fixture, &id).await;

    assert_eq!(response.status, 200);
    assert_eq!(response.json()["data"], Value::Null);
}

#[tokio::test]
async fn each_field_of_a_create_that_breaks_its_rule_is_named_at_once() {
    let fixture = Fixture::new();

    let response = create(
        &fixture,
        json!({
            "name": "a".repeat(65),
            "class": "real_estate",
            "institution": "banco_de_marte",
            "currency": "XYZ"
        }),
    )
    .await;

    assert_fields(
        &response,
        &json!({
            "class": [IS_NOT_ACCEPTED],
            "currency": [IS_NOT_ACCEPTED],
            "institution": [IS_NOT_ACCEPTED],
            "name": [IS_NOT_VALID]
        }),
    );
    let text = String::from_utf8_lossy(response.bytes()).into_owned();
    for sent in ["aaaa", "real_estate", "banco_de_marte", "XYZ"] {
        assert!(!text.contains(sent), "{sent}: {text}");
    }
}

#[tokio::test]
async fn each_field_of_an_update_that_breaks_its_rule_is_named_at_once() {
    let fixture = Fixture::new();
    let id = created(&fixture, crypto()).await;

    let response = update(
        &fixture,
        &id,
        json!({ "name": " ", "institution": "banco_de_marte" }),
    )
    .await;

    assert_fields(
        &response,
        &json!({ "institution": [IS_NOT_ACCEPTED], "name": [IS_NOT_VALID] }),
    );
}

#[tokio::test]
async fn a_missing_field_is_required_and_an_unknown_one_is_malformed() {
    let fixture = Fixture::new();
    for field in ["name", "class", "institution", "currency"] {
        let mut body = crypto();
        body.as_object_mut().unwrap().remove(field);

        let response = create(&fixture, body).await;

        assert_fields(&response, &json!({ field: [IS_REQUIRED] }));
    }
    let without = fixture
        .send("POST", "/api/v1/investments", Some(crypto()))
        .await;
    assert_fields(&without, &json!({ "id": [IS_REQUIRED] }));
    let response = create(&fixture, with(crypto(), "color", json!("blue"))).await;
    assert_error(&response, 400, "MALFORMED_REQUEST");

    let id = created(&fixture, crypto()).await;
    for field in ["name", "institution"] {
        let mut body = rename();
        body.as_object_mut().unwrap().remove(field);

        let response = update(&fixture, &id, body).await;

        assert_fields(&response, &json!({ field: [IS_REQUIRED] }));
    }
    for (field, value) in [("class", "bank"), ("currency", "COP")] {
        let response = update(&fixture, &id, with(rename(), field, json!(value))).await;

        assert_error(&response, 400, "MALFORMED_REQUEST");
    }
}

#[tokio::test]
async fn an_id_that_names_no_investment_of_the_person_answers_not_found() {
    let fixture = Fixture::new();
    let others_id = created_by_another(&fixture).await;
    let archived_id = created(&fixture, crypto()).await;
    assert_eq!(archive(&fixture, &archived_id).await.status, 200);

    for id in [UNKNOWN_ID, others_id.as_str(), archived_id.as_str()] {
        for response in [
            update(&fixture, id, rename()).await,
            archive(&fixture, id).await,
        ] {
            assert_error(&response, 404, "INVESTMENT_NOT_FOUND");
        }
    }
}

#[tokio::test]
async fn an_investment_past_the_limit_answers_a_conflict() {
    let fixture = Fixture::new();
    for _ in 0..INVESTMENT_LIMIT {
        created(&fixture, crypto()).await;
    }

    let response = create(&fixture, crypto()).await;

    assert_error(&response, 409, "INVESTMENT_LIMIT_REACHED");
}

#[tokio::test]
async fn an_investment_that_holds_something_is_not_archived() {
    let fixture = Fixture::new();
    let id = created(&fixture, savings()).await;
    record(&fixture, &id, deposit("0.01")).await;

    let response = archive(&fixture, &id).await;

    assert_error(&response, 409, "INVESTMENT_NOT_EMPTY");
    assert_eq!(
        list(&fixture).await.json()["data"]["investments"][0]["id"],
        json!(id)
    );
}

#[tokio::test]
async fn every_route_answers_unavailable_while_the_store_is_down() {
    let fixture = Fixture::new();
    fixture.fakes.investments.outage.set(true);

    for response in [
        list(&fixture).await,
        create(&fixture, crypto()).await,
        update(&fixture, UNKNOWN_ID, rename()).await,
        archive(&fixture, UNKNOWN_ID).await,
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
            update(&fixture, id, rename()).await,
            archive(&fixture, id).await,
        ] {
            assert_error(&response, 404, "ROUTE_NOT_FOUND");
        }
    }
}

/// Bitcoin in dollars, following the instrument of `id`.
fn following(id: InstrumentId) -> Value {
    with(crypto(), "instrumentId", json!(id.to_string()))
}

#[tokio::test]
async fn an_investment_follows_a_listed_instrument_until_an_update_leaves_it_out() {
    let fixture = Fixture::new();
    let btc = fixture
        .fakes
        .catalog
        .list(AssetClass::Crypto, Currency::USD);

    let response = create(&fixture, following(btc)).await;

    assert_eq!(response.status, 201, "{}", response.json());
    let id = response.json()["data"]["id"].as_str().unwrap().to_owned();
    assert_eq!(
        response.json()["data"]["instrumentId"],
        json!(btc.to_string())
    );
    let linked = with(rename(), "instrumentId", json!(btc.to_string()));
    for (body, instrument) in [
        (linked, json!(btc.to_string())),
        (with(rename(), "instrumentId", Value::Null), Value::Null),
    ] {
        let response = update(&fixture, &id, body).await;
        assert_eq!(response.status, 200, "{}", response.json());
        assert_eq!(response.json()["data"]["instrumentId"], instrument);
    }
}

// Only the reads ask for the prices: a write answers what is stored, though the market says more.
#[tokio::test]
async fn the_list_answers_the_market_s_value_and_every_write_the_one_entered() {
    let fixture = Fixture::new();
    let btc = fixture.fakes.list_coin();
    fixture
        .fakes
        .prices
        .quote(btc, "88250.55", datetime!(2026-11-28 16:59:59.5 UTC));
    let opened = create(&fixture, following(btc)).await.json()["data"].take();
    let id = opened["id"].as_str().unwrap().to_owned();
    let buy = json!({
        "kind": "buy", "occurredAt": "2026-11-28T10:00:00-05:00", "quantity": "0.1",
        "unitPrice": "50000"
    });
    let mut bought = record(&fixture, &id, buy).await.json()["data"].take();
    let body = with(rename(), "instrumentId", json!(btc.to_string()));
    let mut renamed = update(&fixture, &id, body).await.json()["data"].take();

    let written = [
        (&opened, "0.00"),
        (&bought["investment"], "5000.00"),
        (&renamed, "5000.00"),
    ];
    for (investment, value) in written {
        assert_eq!(investment["value"], value);
        assert_eq!(investment["valuedBy"], "entered");
        assert_eq!(investment["quoteAt"], Value::Null);
    }

    renamed["value"] = json!("8825.06");
    renamed["valuedBy"] = json!("market");
    renamed["quoteAt"] = json!("2026-11-28T16:59:59.500Z");
    let listed = list(&fixture).await.json()["data"].take();
    assert_eq!(
        listed,
        json!({
            "investments": [renamed],
            "sources": [{
                "source": FAKE_MARKET_SOURCE.source,
                "text": FAKE_MARKET_SOURCE.text,
                "link": FAKE_MARKET_SOURCE.link
            }]
        })
    );

    let movement = bought["movement"]["id"].take();
    let path = format!(
        "/api/v1/investments/{id}/movements/{}",
        movement.as_str().unwrap()
    );
    let left = fixture.send("DELETE", &path, None).await.json()["data"]["investment"].take();
    assert_eq!(left["valuedBy"], "entered");
    assert_eq!(left["quoteAt"], Value::Null);
}

#[tokio::test]
async fn an_update_keeps_the_instrument_it_follows_though_the_catalog_no_longer_lists_it() {
    let fixture = Fixture::new();
    let btc = fixture
        .fakes
        .catalog
        .list(AssetClass::Crypto, Currency::USD);
    let id = created(&fixture, following(btc)).await;
    fixture.fakes.catalog.delist(btc);

    let body = with(rename(), "instrumentId", json!(btc.to_string()));
    let response = update(&fixture, &id, body).await;

    assert_eq!(response.status, 200, "{}", response.json());
    assert_eq!(
        response.json()["data"]["instrumentId"],
        json!(btc.to_string())
    );
}

#[tokio::test]
async fn a_link_that_does_not_hold_answers_its_own_code() {
    let fixture = Fixture::new();
    let in_pesos = fixture
        .fakes
        .catalog
        .list(AssetClass::Crypto, Currency::COP);
    let btc = fixture
        .fakes
        .catalog
        .list(AssetClass::Crypto, Currency::USD);
    let id = created(&fixture, crypto()).await;
    let unknown = InstrumentId::generate();

    for body in [
        following(in_pesos),
        following(unknown),
        with(savings(), "instrumentId", json!(btc.to_string())),
    ] {
        let response = create(&fixture, body).await;
        assert_error(&response, 422, "INSTRUMENT_NOT_LINKABLE");
    }
    for instrument in [in_pesos, unknown] {
        let body = with(rename(), "instrumentId", json!(instrument.to_string()));
        let response = update(&fixture, &id, body).await;
        assert_error(&response, 422, "INSTRUMENT_NOT_LINKABLE");
    }
}

#[tokio::test]
async fn an_instrument_id_that_is_not_a_canonical_uuid_is_not_valid() {
    let fixture = Fixture::new();
    let id = created(&fixture, crypto()).await;
    let upper = UNKNOWN_ID.to_uppercase();

    for sent in ["not-an-instrument", upper.as_str(), ""] {
        let responses = [
            create(&fixture, with(crypto(), "instrumentId", json!(sent))).await,
            update(&fixture, &id, with(rename(), "instrumentId", json!(sent))).await,
        ];
        for response in responses {
            assert_fields(&response, &json!({ "instrumentId": [IS_NOT_VALID] }));
            if !sent.is_empty() {
                let text = String::from_utf8_lossy(response.bytes()).into_owned();
                assert!(!text.contains(sent), "{sent}: {text}");
            }
        }
    }
}

#[tokio::test]
async fn the_catalog_is_asked_only_for_an_instrument_given() {
    let fixture = Fixture::new();
    fixture.fakes.catalog.outage.set(true);

    let response = create(&fixture, following(InstrumentId::generate())).await;
    assert_error(&response, 503, "CAPITAL_UNAVAILABLE");

    let response = create(&fixture, crypto()).await;
    assert_eq!(response.status, 201, "{}", response.json());
}
