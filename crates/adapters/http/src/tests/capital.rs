//! The routes of accounts (BAR-22 spec §3.14, §3.15, §3.18; BAR-23 plan R1, S6-S8), over the
//! capital module's use cases on its fakes: each answers its shape in camelCase, a body that
//! breaks a rule names every field it breaks at once, each of the module's codes answers its
//! status, each operation lists its codes, and a path's id is logged and counted under its
//! template alone. The routes of investments and of their movements are in `investments` and
//! `movements`, those of categories in `categories`, those of income and expenses in
//! `transactions`, those of transfers in `transfers`, those of what repeats in `repetitions`, those of drafts in `drafts`, that of a month in `months`, and Home's is in `dashboard`, on the same fixture.

mod categories;
mod dashboard;
mod drafts;
mod investments;
mod months;
mod movement_fields;
mod movements;
mod receipts;
mod repetitions;
mod transactions;
mod transfers;

use std::sync::Arc;

use barras_capital::domain::account::AccountId;
use barras_capital::domain::balance::Balance;
use barras_capital::domain::limits::ACCOUNT_LIMIT;
use barras_capital::testing::Fakes;
use barras_kernel::{
    Clock, Entitlements, FixedTokens, Plan, Principal, Role, SessionId, UserId, uuid_at,
};
use serde_json::{Value, json};
use time::format_description::well_known::Rfc3339;
use time::macros::datetime;
use time::{Duration, OffsetDateTime};
use utoipa::openapi::OpenApi;
use utoipa::openapi::path::HttpMethod;

use super::support::{assert_error, fixture_metrics, send_logged_json};
use crate::testing::{TestClient, TestRequest, TestResponse};
use crate::{
    CapitalUseCases, DraftUseCases, HttpApp, Metrics, RepetitionUseCases, TransactionUseCases,
    TransferUseCases, capital_routes, metadata_problems,
};

/// The token of the fixture's person.
const TOKEN: &str = "token-of-the-fixture";

/// The token of another person, whose accounts the fixture's person never reaches.
const OTHER_TOKEN: &str = "token-of-another-person";

/// The token of the fixture's person on Pro.
const PRO_TOKEN: &str = "token-of-the-fixture-on-pro";

/// The sessions the tokens name.
const SESSION: &str = "0193a5b8-7c2e-7d4f-8a1b-000000000001";
const OTHER_SESSION: &str = "0193a5b8-7c2e-7d4f-8a1b-000000000002";

/// An id that names no account.
const UNKNOWN_ID: &str = "0193a5b8-7c2e-7d4f-8a1b-3c5d7e9f0a1b";

/// The time of the fixture's clock.
const NOW: OffsetDateTime = datetime!(2026-11-28 17:00 UTC);

const IS_REQUIRED: &str = "is required";
const IS_NOT_VALID: &str = "is not valid";
const IS_NOT_ACCEPTED: &str = "is not one of the accepted values";

/// The app of the capital routes over the fakes, the metrics it records into, and the fakes,
/// which a test steers, as `user`, its person.
struct Fixture {
    user: UserId,
    fakes: Fakes,
    metrics: Metrics,
    app: HttpApp,
    client: TestClient,
}

impl Fixture {
    fn new() -> Self {
        let fakes = Fakes::default();
        fakes.clock.set(NOW);
        let user = UserId::generate();
        let principal = |user_id, session: &str| Principal {
            user_id,
            session_id: SessionId::parse(session).unwrap(),
            role: Role::Trader,
            entitlements: Entitlements::lite(),
            expires_at: fakes.clock.now() + Duration::minutes(15),
            signed_in_at: None,
        };
        let tokens = FixedTokens::new()
            .with(TOKEN, principal(user, SESSION))
            .with(
                PRO_TOKEN,
                Principal {
                    entitlements: Entitlements::new(Plan::Pro, None),
                    ..principal(user, SESSION)
                },
            )
            .with(OTHER_TOKEN, principal(UserId::generate(), OTHER_SESSION));
        let clock: Arc<dyn Clock> = fakes.clock.clone();
        let metrics = fixture_metrics();
        let app = HttpApp::builder(metrics.clone())
            .routes(capital_routes(use_cases(&fakes)))
            .authentication(Arc::new(tokens), clock)
            .build()
            .unwrap();
        let client = TestClient::new(&app);
        Self {
            user,
            fakes,
            metrics,
            app,
            client,
        }
    }

    fn request(method: &str, path: &str, token: &str, body: Option<Value>) -> TestRequest {
        let request =
            TestRequest::new(method, path).header("authorization", &format!("Bearer {token}"));
        match body {
            Some(body) => request.json(&body),
            None => request,
        }
    }

    async fn send(&self, method: &str, path: &str, body: Option<Value>) -> TestResponse {
        self.client
            .send(Self::request(method, path, TOKEN, body))
            .await
    }

    /// Sends `body` as an app does the first time: under a new id, unless it holds one.
    async fn send_new(&self, path: &str, body: Value) -> TestResponse {
        self.send("POST", path, Some(identified(body))).await
    }

    async fn list(&self) -> TestResponse {
        self.send("GET", "/api/v1/accounts", None).await
    }

    async fn create(&self, body: Value) -> TestResponse {
        self.send_new("/api/v1/accounts", body).await
    }

    async fn update(&self, id: &str, body: Value) -> TestResponse {
        self.send("PUT", &format!("/api/v1/accounts/{id}"), Some(body))
            .await
    }

    async fn archive(&self, id: &str) -> TestResponse {
        self.send("POST", &format!("/api/v1/accounts/{id}/archive"), None)
            .await
    }

    /// Leaves the account at `now` as its transactions would have, from `opening`.
    fn hold(&self, id: &str, opening: &str, now: &str) {
        let id = AccountId::parse(id).unwrap();
        let opening = Some(balance(opening));
        self.fakes.accounts.hold(id, opening, balance(now));
    }

    /// Creates the account `body` describes, and answers its id.
    async fn created(&self, body: Value) -> String {
        let response = self.create(body).await;
        assert_eq!(response.status, 201, "{}", response.json());
        response.json()["data"]["id"].as_str().unwrap().to_owned()
    }
}

fn balance(amount: &str) -> Balance {
    Balance::new(amount.parse().unwrap()).unwrap()
}

fn use_cases(fakes: &Fakes) -> CapitalUseCases {
    CapitalUseCases {
        list_accounts: fakes.list_accounts(),
        create_account: fakes.create_account(),
        update_account: fakes.update_account(),
        archive_account: fakes.archive_account(),
        list_investments: fakes.list_investments(),
        create_investment: fakes.create_investment(),
        update_investment: fakes.update_investment(),
        archive_investment: fakes.archive_investment(),
        record_movement: fakes.record_movement(),
        delete_movement: fakes.delete_movement(),
        list_movements: fakes.list_movements(),
        list_categories: fakes.list_categories(),
        create_category: fakes.create_category(),
        rename_category: fakes.rename_category(),
        archive_category: fakes.archive_category(),
        transactions: TransactionUseCases {
            list: fakes.list_transactions(),
            record: fakes.record_transaction(),
            edit: fakes.edit_transaction(),
            delete: fakes.delete_transaction(),
        },
        repetitions: RepetitionUseCases {
            list: fakes.list_repetitions(),
            change: fakes.change_repetition(),
            stop: fakes.stop_repetition(),
        },
        transfers: TransferUseCases {
            list: fakes.list_transfers(),
            record: fakes.record_transfer(),
            delete: fakes.delete_transfer(),
        },
        drafts: DraftUseCases {
            read_receipt: fakes.read_receipt(),
            list: fakes.list_drafts(),
            get: fakes.get_draft(),
            confirm: fakes.confirm_draft(),
            discard: fakes.discard_draft(),
        },
        get_month: fakes.get_month(),
        get_dashboard: fakes.get_dashboard(),
    }
}

fn bank() -> Value {
    json!({
        "name": "Ahorros",
        "kind": "bank",
        "institution": "bancolombia",
        "currency": "COP",
        "balance": "1500000"
    })
}

fn cash() -> Value {
    json!({ "name": "Billetera", "kind": "cash", "institution": null, "currency": "USD", "balance": "0" })
}

/// A new id as the app makes it, by the fixture's clock.
fn new_id() -> String {
    uuid_at(NOW).to_string()
}

/// `body` with a new id, unless it holds one.
fn identified(mut body: Value) -> Value {
    let fields = body.as_object_mut().unwrap();
    fields.entry("id").or_insert_with(|| json!(new_id()));
    body
}

/// `body` with `field` set to `value`.
fn with(mut body: Value, field: &str, value: Value) -> Value {
    body[field] = value;
    body
}

fn assert_fields(response: &TestResponse, fields: &Value) {
    assert_error(response, 422, "VALIDATION_FAILED");
    assert_eq!(response.json()["error"]["fields"], *fields);
}

#[tokio::test]
async fn a_create_answers_201_with_the_account_and_its_balance_as_a_string() {
    let fixture = Fixture::new();

    let response = fixture.create(bank()).await;

    assert_eq!(response.status, 201);
    let body = response.json();
    assert_eq!(body["code"], 201);
    let id = body["data"]["id"].as_str().unwrap();
    assert_eq!(barras_kernel::parse_uuid(id).unwrap().get_version_num(), 7);
    assert_eq!(
        body["data"],
        json!({
            "id": id,
            "name": "Ahorros",
            "kind": "bank",
            "institution": "bancolombia",
            "currency": "COP",
            "balance": "1500000.00"
        })
    );
}

// The transactions have a test of their own beside their other answers.
#[tokio::test]
async fn the_same_body_again_answers_200_with_the_same_record_and_another_is_taken() {
    let fixture = Fixture::new();
    let (from, to) = (fixture.created(cash()).await, fixture.created(cash()).await);
    let coins = investments::created(&fixture, investments::savings()).await;
    let occurred_at = NOW.format(&Rfc3339).unwrap();
    let movements = format!("/api/v1/investments/{coins}/movements");
    for (path, body, (field, other)) in [
        ("/api/v1/accounts", bank(), ("balance", "3")),
        (
            "/api/v1/investments",
            investments::savings(),
            ("name", "Otro"),
        ),
        (
            "/api/v1/transfers",
            json!({
                "fromAccountId": from, "toAccountId": to, "sent": "2", "occurredAt": occurred_at
            }),
            ("sent", "3"),
        ),
        (
            movements.as_str(),
            json!({ "kind": "deposit", "amount": "2", "occurredAt": occurred_at }),
            ("amount", "3"),
        ),
    ] {
        let body = identified(body);
        let first = fixture.send("POST", path, Some(body.clone())).await;
        assert_eq!(first.status, 201, "{path}: {}", first.json());
        let repeat = fixture.send("POST", path, Some(body.clone())).await;
        assert_eq!(repeat.status, 200, "{path}: {}", repeat.json());
        assert_eq!(repeat.json()["data"], first.json()["data"], "{path}");
        let taken = with(body.clone(), field, json!(other));
        let taken = fixture.send("POST", path, Some(taken)).await;
        assert_error(&taken, 409, "RECORD_ID_TAKEN");

        let old = uuid_at(NOW - Duration::days(91)).to_string();
        let refused = with(body, "id", json!(old));
        let refused = fixture.send("POST", path, Some(refused)).await;
        assert_fields(&refused, &json!({ "id": [IS_NOT_VALID] }));
    }
}

#[tokio::test]
async fn a_cash_account_answers_its_institution_as_null() {
    let fixture = Fixture::new();

    let response = fixture
        .create(json!({ "name": "Billetera", "kind": "cash", "currency": "USD", "balance": "0" }))
        .await;

    assert_eq!(response.status, 201);
    let data = &response.json()["data"];
    assert_eq!(data["institution"], Value::Null);
    assert!(data.as_object().unwrap().contains_key("institution"));
    assert_eq!(data["balance"], "0.00");
}

#[tokio::test]
async fn the_list_answers_the_active_accounts_of_the_person_alone() {
    let fixture = Fixture::new();
    let kept = fixture.created(bank()).await;
    let archived = fixture.created(cash()).await;
    assert_eq!(fixture.archive(&archived).await.status, 200);
    let others = Fixture::request(
        "POST",
        "/api/v1/accounts",
        OTHER_TOKEN,
        Some(identified(bank())),
    );
    assert_eq!(fixture.client.send(others).await.status, 201);

    let response = fixture.list().await;

    assert_eq!(response.status, 200);
    assert_eq!(
        response.json()["data"],
        json!({ "accounts": [{
            "id": kept,
            "name": "Ahorros",
            "kind": "bank",
            "institution": "bancolombia",
            "currency": "COP",
            "balance": "1500000.00"
        }] })
    );
}

#[tokio::test]
async fn an_update_answers_the_account_with_its_kind_and_currency_kept() {
    let fixture = Fixture::new();
    let id = fixture.created(bank()).await;

    let response = fixture
        .update(
            &id,
            json!({ "name": "  Nómina ", "institution": "davivienda", "balance": "0.5" }),
        )
        .await;

    assert_eq!(response.status, 200);
    assert_eq!(
        response.json()["data"],
        json!({
            "id": id,
            "name": "Nómina",
            "kind": "bank",
            "institution": "davivienda",
            "currency": "COP",
            "balance": "0.50"
        })
    );
}

#[tokio::test]
async fn an_update_whose_balance_is_null_or_left_out_leaves_it_below_zero_as_it_was() {
    let fixture = Fixture::new();
    let id = fixture.created(bank()).await;
    fixture.hold(&id, "10", "-25.5");
    let left_out = json!({ "name": "Nómina", "institution": "nu" });
    let null = with(left_out.clone(), "balance", Value::Null);

    for body in [null, left_out] {
        let response = fixture.update(&id, body).await;

        assert_eq!(response.status, 200);
        assert_eq!(response.json()["data"]["name"], "Nómina");
        assert_eq!(response.json()["data"]["balance"], "-25.50");
    }
}

#[tokio::test]
async fn a_correction_past_the_bound_of_the_opening_balance_answers_a_conflict() {
    let fixture = Fixture::new();
    let id = fixture.created(bank()).await;
    fixture.hold(&id, "999999999999999999.99", "-1");

    let response = fixture
        .update(
            &id,
            json!({ "name": "Nómina", "institution": "nu", "balance": "0" }),
        )
        .await;

    assert_error(&response, 409, "BALANCE_OUT_OF_RANGE");
    let listed = fixture.list().await.json()["data"]["accounts"][0].take();
    assert_eq!(
        [&listed["name"], &listed["balance"]],
        [&json!("Ahorros"), &json!("-1.00")]
    );
}

#[tokio::test]
async fn an_archive_answers_200_with_no_data() {
    let fixture = Fixture::new();
    let id = fixture.created(cash()).await;

    let response = fixture.archive(&id).await;

    assert_eq!(response.status, 200);
    assert_eq!(response.json()["data"], Value::Null);
}

#[tokio::test]
async fn a_bank_without_an_institution_has_it_required_and_cash_with_one_not_valid() {
    let fixture = Fixture::new();
    let missing = json!({ "name": "Ahorros", "kind": "bank", "currency": "COP", "balance": "1" });
    for body in [missing, with(bank(), "institution", Value::Null)] {
        let response = fixture.create(body).await;

        assert_fields(&response, &json!({ "institution": [IS_REQUIRED] }));
    }

    let response = fixture
        .create(with(cash(), "institution", json!("bancolombia")))
        .await;

    assert_fields(&response, &json!({ "institution": [IS_NOT_VALID] }));
}

#[tokio::test]
async fn each_field_of_a_create_that_breaks_its_rule_is_named_at_once() {
    let fixture = Fixture::new();

    let response = fixture
        .create(json!({
            "id": "7",
            "name": "a".repeat(65),
            "kind": "savings",
            "institution": "banco_de_marte",
            "currency": "XYZ",
            "balance": "-1.001"
        }))
        .await;

    assert_fields(
        &response,
        &json!({
            "balance": [IS_NOT_VALID],
            "currency": [IS_NOT_ACCEPTED],
            "id": [IS_NOT_VALID],
            "institution": [IS_NOT_ACCEPTED],
            "kind": [IS_NOT_ACCEPTED],
            "name": [IS_NOT_VALID]
        }),
    );
    let text = String::from_utf8_lossy(response.bytes()).into_owned();
    for sent in ["savings", "banco_de_marte", "XYZ", "-1.001"] {
        assert!(!text.contains(sent), "{sent}: {text}");
    }
}

#[tokio::test]
async fn a_name_and_a_balance_are_judged_by_their_rules() {
    let fixture = Fixture::new();
    for (field, value) in [
        ("name", json!("")),
        ("name", json!("   ")),
        ("balance", json!("1.001")),
        ("balance", json!("-0.01")),
        ("balance", json!("1e3")),
        ("balance", json!("")),
    ] {
        let response = fixture.create(with(bank(), field, value)).await;

        assert_fields(&response, &json!({ field: [IS_NOT_VALID] }));
    }
    for balance in ["0", "0.00", "-0", "999999999999999999.99"] {
        let response = fixture
            .create(with(bank(), "balance", json!(balance)))
            .await;

        assert_eq!(response.status, 201, "{balance}");
    }
}

#[tokio::test]
async fn a_missing_field_is_required_and_an_unknown_one_is_malformed() {
    let fixture = Fixture::new();
    for field in ["name", "kind", "currency", "balance"] {
        let mut body = bank();
        body.as_object_mut().unwrap().remove(field);

        let response = fixture.create(body).await;

        assert_fields(&response, &json!({ field: [IS_REQUIRED] }));
    }

    let without = fixture.send("POST", "/api/v1/accounts", Some(bank())).await;
    assert_fields(&without, &json!({ "id": [IS_REQUIRED] }));

    let response = fixture.create(with(bank(), "color", json!("blue"))).await;
    assert_error(&response, 400, "MALFORMED_REQUEST");
    let id = fixture.created(bank()).await;
    let response = fixture
        .update(
            &id,
            json!({ "name": "A", "institution": "bbva", "balance": "1", "kind": "cash" }),
        )
        .await;
    assert_error(&response, 400, "MALFORMED_REQUEST");
}

#[tokio::test]
async fn each_field_of_an_update_that_breaks_its_rule_is_named_at_once() {
    let fixture = Fixture::new();
    let id = fixture.created(bank()).await;

    let response = fixture
        .update(
            &id,
            json!({ "name": "", "institution": "banco_de_marte", "balance": "1.001" }),
        )
        .await;

    assert_fields(
        &response,
        &json!({
            "balance": [IS_NOT_VALID],
            "institution": [IS_NOT_ACCEPTED],
            "name": [IS_NOT_VALID]
        }),
    );
}

#[tokio::test]
async fn an_institution_that_does_not_fit_the_stored_kind_answers_its_own_code() {
    let fixture = Fixture::new();
    let bank_id = fixture.created(bank()).await;
    let cash_id = fixture.created(cash()).await;

    for (id, institution) in [(&cash_id, json!("bancolombia")), (&bank_id, Value::Null)] {
        let response = fixture
            .update(
                id,
                json!({ "name": "Cuenta", "institution": institution, "balance": "1" }),
            )
            .await;

        assert_error(&response, 422, "INSTITUTION_NOT_ALLOWED");
        assert_eq!(response.json()["error"].get("fields"), None);
    }
}

#[tokio::test]
async fn a_card_is_created_and_corrected_with_a_debt_and_another_kind_is_not() {
    let fixture = Fixture::new();
    let card = with(bank(), "kind", json!("credit_card"));
    let card_id = fixture
        .created(with(card, "balance", json!("-1200.5")))
        .await;
    let bank_id = fixture.created(bank()).await;
    let owing = json!({ "name": "Cuenta", "institution": "nu", "balance": "-0.01" });

    let corrected = fixture.update(&card_id, owing.clone()).await;
    assert_eq!(corrected.status, 200);
    let data = &corrected.json()["data"];
    assert_eq!(
        [&data["kind"], &data["balance"]],
        [&json!("credit_card"), &json!("-0.01")]
    );

    let refused = fixture.update(&bank_id, owing).await;
    assert_error(&refused, 422, "BALANCE_NOT_ALLOWED");
    assert_eq!(refused.json()["error"].get("fields"), None);
}

#[tokio::test]
async fn an_id_that_names_no_account_of_the_person_answers_not_found() {
    let fixture = Fixture::new();
    let others = Fixture::request(
        "POST",
        "/api/v1/accounts",
        OTHER_TOKEN,
        Some(identified(cash())),
    );
    let response = fixture.client.send(others).await;
    let others_id = response.json()["data"]["id"].as_str().unwrap().to_owned();

    for id in [UNKNOWN_ID, others_id.as_str()] {
        let update = fixture
            .update(
                id,
                json!({ "name": "Mía", "institution": null, "balance": "0" }),
            )
            .await;
        let archive = fixture.archive(id).await;

        assert_error(&update, 404, "ACCOUNT_NOT_FOUND");
        assert_error(&archive, 404, "ACCOUNT_NOT_FOUND");
    }
}

#[tokio::test]
async fn an_account_past_the_limit_answers_a_conflict() {
    let fixture = Fixture::new();
    for _ in 0..ACCOUNT_LIMIT {
        fixture.created(cash()).await;
    }

    let response = fixture.create(cash()).await;

    assert_error(&response, 409, "ACCOUNT_LIMIT_REACHED");
}

#[tokio::test]
async fn an_account_with_money_in_it_is_not_archived() {
    let fixture = Fixture::new();
    let id = fixture.created(bank()).await;

    let response = fixture.archive(&id).await;

    assert_error(&response, 409, "ACCOUNT_NOT_EMPTY");
    assert_eq!(
        fixture.list().await.json()["data"]["accounts"][0]["id"],
        json!(id)
    );
}

#[tokio::test]
async fn every_route_answers_unavailable_while_the_store_is_down() {
    let fixture = Fixture::new();
    fixture.fakes.accounts.outage.set(true);
    let update = json!({ "name": "Mía", "institution": null, "balance": "0" });

    for response in [
        fixture.list().await,
        fixture.create(bank()).await,
        fixture.update(UNKNOWN_ID, update).await,
        fixture.archive(UNKNOWN_ID).await,
    ] {
        assert_error(&response, 503, "CAPITAL_UNAVAILABLE");
    }
}

#[tokio::test]
async fn a_path_whose_id_is_no_id_answers_route_not_found() {
    let fixture = Fixture::new();
    let upper = UNKNOWN_ID.to_uppercase();

    for id in ["not-an-id", upper.as_str()] {
        let response = fixture.archive(id).await;

        assert_error(&response, 404, "ROUTE_NOT_FOUND");
    }
}

#[tokio::test]
async fn a_request_with_an_id_is_logged_and_counted_under_its_template() {
    let fixture = Fixture::new();
    let id = fixture.created(cash()).await;
    let body = json!({ "name": "Mía", "institution": null, "balance": "0" });
    let request = Fixture::request("PUT", &format!("/api/v1/accounts/{id}"), TOKEN, Some(body));

    let (response, lines) = send_logged_json(&fixture.client, request).await;

    assert_eq!(response.status, 200);
    let finished: Vec<&Value> = lines
        .iter()
        .filter(|line| line["fields"]["message"] == "request finished")
        .collect();
    assert_eq!(finished.len(), 1, "{lines:?}");
    assert_eq!(finished[0]["spans"][0]["path"], "/api/v1/accounts/{id}");
    for line in &lines {
        assert!(!line.to_string().contains(&id), "{line}");
    }
    let rendered = fixture.metrics.render().unwrap();
    assert!(
        rendered.contains(
            r#"http_requests_total{method="PUT",path="/api/v1/accounts/{id}",status="200"} 1"#
        ),
        "{rendered}"
    );
    assert!(!rendered.contains(&id), "{rendered}");
}

/// The codes an operation lists, in order, its tag, and the statuses it documents.
fn codes_and_statuses(document: &OpenApi, path: &str, method: HttpMethod) -> Value {
    let operation = document.paths.get_path_operation(path, method).unwrap();
    let extensions = operation.extensions.as_ref().unwrap();
    let statuses: Vec<&String> = operation.responses.responses.keys().collect();
    json!({
        "codes": extensions.get("x-error-codes"),
        "tag": operation.tags,
        "statuses": statuses,
    })
}

#[test]
fn every_route_lists_its_codes_and_documents_their_statuses() {
    let fixture = Fixture::new();
    let document = fixture.app.openapi();
    let expected = [
        (
            "/api/v1/accounts",
            HttpMethod::Get,
            json!([
                "CAPITAL_UNAVAILABLE",
                "PERMISSION_DENIED",
                "RATE_LIMITED",
                "TOKEN_EXPIRED",
                "UNAUTHENTICATED"
            ]),
            json!(["200", "401", "403", "429", "503"]),
        ),
        (
            "/api/v1/accounts",
            HttpMethod::Post,
            json!([
                "ACCOUNT_LIMIT_REACHED",
                "CAPITAL_UNAVAILABLE",
                "PERMISSION_DENIED",
                "RATE_LIMITED",
                "RECORD_DELETED",
                "RECORD_ID_TAKEN",
                "TOKEN_EXPIRED",
                "UNAUTHENTICATED",
                "VALIDATION_FAILED"
            ]),
            json!(["200", "201", "401", "403", "409", "422", "429", "503"]),
        ),
        (
            "/api/v1/accounts/{id}",
            HttpMethod::Put,
            json!([
                "ACCOUNT_NOT_FOUND",
                "BALANCE_NOT_ALLOWED",
                "BALANCE_OUT_OF_RANGE",
                "CAPITAL_UNAVAILABLE",
                "INSTITUTION_NOT_ALLOWED",
                "PERMISSION_DENIED",
                "RATE_LIMITED",
                "TOKEN_EXPIRED",
                "UNAUTHENTICATED",
                "VALIDATION_FAILED"
            ]),
            json!(["200", "401", "403", "404", "409", "422", "429", "503"]),
        ),
        (
            "/api/v1/accounts/{id}/archive",
            HttpMethod::Post,
            json!([
                "ACCOUNT_NOT_EMPTY",
                "ACCOUNT_NOT_FOUND",
                "CAPITAL_UNAVAILABLE",
                "PERMISSION_DENIED",
                "RATE_LIMITED",
                "TOKEN_EXPIRED",
                "UNAUTHENTICATED"
            ]),
            json!(["200", "401", "403", "404", "409", "429", "503"]),
        ),
        (
            "/api/v1/investments",
            HttpMethod::Get,
            json!([
                "CAPITAL_UNAVAILABLE",
                "PERMISSION_DENIED",
                "RATE_LIMITED",
                "TOKEN_EXPIRED",
                "UNAUTHENTICATED"
            ]),
            json!(["200", "401", "403", "429", "503"]),
        ),
        (
            "/api/v1/investments",
            HttpMethod::Post,
            json!([
                "CAPITAL_UNAVAILABLE",
                "INSTRUMENT_NOT_LINKABLE",
                "INVESTMENT_LIMIT_REACHED",
                "PERMISSION_DENIED",
                "RATE_LIMITED",
                "RECORD_DELETED",
                "RECORD_ID_TAKEN",
                "TOKEN_EXPIRED",
                "UNAUTHENTICATED",
                "VALIDATION_FAILED"
            ]),
            json!(["200", "201", "401", "403", "409", "422", "429", "503"]),
        ),
        (
            "/api/v1/investments/{id}",
            HttpMethod::Put,
            json!([
                "CAPITAL_UNAVAILABLE",
                "INSTRUMENT_NOT_LINKABLE",
                "INVESTMENT_NOT_FOUND",
                "PERMISSION_DENIED",
                "RATE_LIMITED",
                "TOKEN_EXPIRED",
                "UNAUTHENTICATED",
                "VALIDATION_FAILED"
            ]),
            json!(["200", "401", "403", "404", "422", "429", "503"]),
        ),
        (
            "/api/v1/investments/{id}/archive",
            HttpMethod::Post,
            json!([
                "CAPITAL_UNAVAILABLE",
                "INVESTMENT_NOT_EMPTY",
                "INVESTMENT_NOT_FOUND",
                "PERMISSION_DENIED",
                "RATE_LIMITED",
                "TOKEN_EXPIRED",
                "UNAUTHENTICATED"
            ]),
            json!(["200", "401", "403", "404", "409", "429", "503"]),
        ),
        (
            "/api/v1/investments/{id}/movements",
            HttpMethod::Get,
            json!([
                "CAPITAL_UNAVAILABLE",
                "INVESTMENT_NOT_FOUND",
                "PERMISSION_DENIED",
                "RATE_LIMITED",
                "TOKEN_EXPIRED",
                "UNAUTHENTICATED",
                "VALIDATION_FAILED"
            ]),
            json!(["200", "401", "403", "404", "422", "429", "503"]),
        ),
        (
            "/api/v1/investments/{id}/movements",
            HttpMethod::Post,
            json!([
                "ACCOUNT_NOT_FOUND",
                "BALANCE_OUT_OF_RANGE",
                "CAPITAL_UNAVAILABLE",
                "CONVERTED_AMOUNT_NOT_VALID",
                "HOLDING_OUT_OF_RANGE",
                "HOLDING_WOULD_BE_NEGATIVE",
                "INVESTMENT_NOT_FOUND",
                "MOVEMENT_DATE_NOT_VALID",
                "MOVEMENT_KIND_NOT_ALLOWED",
                "MOVEMENT_LIMIT_REACHED",
                "PERMISSION_DENIED",
                "RATE_LIMITED",
                "RECORD_DELETED",
                "RECORD_ID_TAKEN",
                "TOKEN_EXPIRED",
                "UNAUTHENTICATED",
                "VALIDATION_FAILED"
            ]),
            json!([
                "200", "201", "401", "403", "404", "409", "422", "429", "503"
            ]),
        ),
        (
            "/api/v1/investments/{id}/movements/{movementId}",
            HttpMethod::Delete,
            json!([
                "BALANCE_OUT_OF_RANGE",
                "CAPITAL_UNAVAILABLE",
                "HOLDING_OUT_OF_RANGE",
                "HOLDING_WOULD_BE_NEGATIVE",
                "INVESTMENT_NOT_FOUND",
                "MOVEMENT_NOT_FOUND",
                "PERMISSION_DENIED",
                "RATE_LIMITED",
                "TOKEN_EXPIRED",
                "UNAUTHENTICATED"
            ]),
            json!(["200", "401", "403", "404", "409", "429", "503"]),
        ),
        (
            "/api/v1/categories",
            HttpMethod::Get,
            json!([
                "CAPITAL_UNAVAILABLE",
                "PERMISSION_DENIED",
                "RATE_LIMITED",
                "TOKEN_EXPIRED",
                "UNAUTHENTICATED"
            ]),
            json!(["200", "401", "403", "429", "503"]),
        ),
        (
            "/api/v1/categories",
            HttpMethod::Post,
            json!([
                "CAPITAL_UNAVAILABLE",
                "CATEGORY_LIMIT_REACHED",
                "CATEGORY_NAME_TAKEN",
                "PERMISSION_DENIED",
                "RATE_LIMITED",
                "TOKEN_EXPIRED",
                "UNAUTHENTICATED",
                "VALIDATION_FAILED"
            ]),
            json!(["201", "401", "403", "409", "422", "429", "503"]),
        ),
        (
            "/api/v1/categories/{id}",
            HttpMethod::Put,
            json!([
                "CAPITAL_UNAVAILABLE",
                "CATEGORY_NAME_TAKEN",
                "CATEGORY_NOT_FOUND",
                "PERMISSION_DENIED",
                "RATE_LIMITED",
                "TOKEN_EXPIRED",
                "UNAUTHENTICATED",
                "VALIDATION_FAILED"
            ]),
            json!(["200", "401", "403", "404", "409", "422", "429", "503"]),
        ),
        (
            "/api/v1/categories/{id}/archive",
            HttpMethod::Post,
            json!([
                "CAPITAL_UNAVAILABLE",
                "CATEGORY_NOT_FOUND",
                "PERMISSION_DENIED",
                "RATE_LIMITED",
                "TOKEN_EXPIRED",
                "UNAUTHENTICATED"
            ]),
            json!(["200", "401", "403", "404", "429", "503"]),
        ),
        (
            "/api/v1/dashboard",
            HttpMethod::Get,
            json!([
                "CAPITAL_UNAVAILABLE",
                "PERMISSION_DENIED",
                "RATE_LIMITED",
                "TOKEN_EXPIRED",
                "UNAUTHENTICATED"
            ]),
            json!(["200", "401", "403", "429", "503"]),
        ),
    ];

    for (path, method, codes, statuses) in expected {
        assert_eq!(
            codes_and_statuses(document, path, method),
            json!({ "codes": codes, "tag": ["capital"], "statuses": statuses }),
            "{path}"
        );
    }
    assert_eq!(metadata_problems(document), Vec::<String>::new());
}

#[test]
fn each_id_of_a_path_is_documented_as_a_uuid() {
    let fixture = Fixture::new();
    let document = serde_json::to_value(fixture.app.openapi()).unwrap();

    for (path, method, ids) in [
        ("/api/v1/accounts/{id}", "put", &["id"][..]),
        ("/api/v1/accounts/{id}/archive", "post", &["id"]),
        ("/api/v1/categories/{id}", "put", &["id"]),
        ("/api/v1/categories/{id}/archive", "post", &["id"]),
        ("/api/v1/investments/{id}", "put", &["id"]),
        ("/api/v1/investments/{id}/archive", "post", &["id"]),
        ("/api/v1/investments/{id}/movements", "get", &["id"]),
        ("/api/v1/investments/{id}/movements", "post", &["id"]),
        (
            "/api/v1/investments/{id}/movements/{movementId}",
            "delete",
            &["id", "movementId"],
        ),
    ] {
        let parameters = document["paths"][path][method]["parameters"].as_array();
        let in_path: Vec<&Value> = parameters
            .unwrap()
            .iter()
            .filter(|parameter| parameter["in"] == "path")
            .collect();

        let names: Vec<&Value> = in_path.iter().map(|parameter| &parameter["name"]).collect();
        assert_eq!(json!(names), json!(ids), "{path}");
        for parameter in in_path {
            assert_eq!(
                parameter["schema"],
                json!({ "type": "string", "format": "uuid" }),
                "{path}"
            );
        }
    }
}

#[test]
fn a_route_that_changes_nothing_needs_the_permission_to_read_and_any_other_to_write() {
    let fixture = Fixture::new();
    let document = serde_json::to_value(fixture.app.openapi()).unwrap();

    let mut operations = 0;
    for (path, methods) in document["paths"].as_object().unwrap() {
        for (method, operation) in methods.as_object().unwrap() {
            if operation["tags"] != json!(["capital"]) {
                continue;
            }
            let permission = if method == "get" {
                "capital:read"
            } else {
                "capital:write"
            };
            assert_eq!(operation["x-permission"], permission, "{method} {path}");
            operations += 1;
        }
    }
    assert_eq!(operations, 32);
}
