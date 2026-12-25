//! The routes of capital of `barras-api` (BAR-23 plan, task 7; BAR-24 plan, task 7), in-process
//! through `TestClient`, on the app of `support`: each test with a Postgres and a Valkey container
//! of its own, every migration applied, and keys of its own. A person signs up with a code sent to
//! their email, which the test reads from identity's fake queue of emails, as in `e2e_settings`.
//! An investment follows a listed instrument of markets' catalog, which the migrations list, through
//! the bridge the binary wires (BAR-33 plan, Task 6). The test on the offline app needs no
//! container. Home has its own file, `e2e_dashboard`.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration test crate: every item is test code

mod support;

use std::sync::Arc;

use barras_adapter_http::testing::TestClient;
use barras_adapter_postgres::{DatabaseUrl, migrate};
use barras_api::{Dependencies, build_app};
use barras_kernel::{Entitlements, FixedTokens, InstrumentId, Principal, Role, SessionId, UserId};
use barras_testkit::PostgresContainer;
use serde_json::{Value, json};
use time::{Duration, OffsetDateTime};

use support::{ANA, App, BEA, assert_error, identified, signed_in};

/// The most active accounts a person holds (BAR-22 spec §3.4).
const ACCOUNT_LIMIT: usize = 50;

/// The most active investments a person holds (BAR-22 spec §3.7).
const INVESTMENT_LIMIT: usize = 50;

impl App {
    /// Creates the account `body` describes: its id.
    async fn created(&self, token: &str, body: Value) -> String {
        id_of(&self.record(token, "/accounts", body).await)
    }

    /// The person's accounts, as the list answers them.
    async fn accounts(&self, token: &str) -> Value {
        self.get(token, "/accounts").await["accounts"].take()
    }

    /// Opens the investment `body` describes: its id.
    async fn opened(&self, token: &str, body: Value) -> String {
        id_of(&self.record(token, "/investments", body).await)
    }

    /// The person's investments, as the list answers them.
    async fn investments(&self, token: &str) -> Value {
        self.get(token, "/investments").await["investments"].take()
    }

    /// Records the movement `body` describes: the movement and its investment, as answered.
    async fn recorded(&self, token: &str, investment: &str, body: Value) -> (Value, Value) {
        let path = format!("/investments/{investment}/movements");
        let mut data = self.record(token, &path, body).await;
        (data["movement"].take(), data["investment"].take())
    }
}

fn id_of(data: &Value) -> String {
    data["id"].as_str().unwrap().to_owned()
}

fn savings() -> Value {
    json!({
        "name": "Ahorros",
        "kind": "bank",
        "institution": "bancolombia",
        "currency": "COP",
        "balance": "1500000"
    })
}

fn wallet() -> Value {
    json!({ "name": "Billetera", "kind": "cash", "currency": "USD", "balance": "0" })
}

/// An update every account of a bank accepts, which empties it.
fn emptied() -> Value {
    json!({ "name": "Nómina", "institution": "davivienda", "balance": "0" })
}

fn bitcoin() -> Value {
    json!({ "name": "Bitcoin", "class": "crypto", "institution": "binance", "currency": "USD" })
}

fn fund() -> Value {
    json!({ "name": "Fondo", "class": "bank", "institution": "nu", "currency": "COP" })
}

/// An update every investment accepts.
fn renamed() -> Value {
    json!({ "name": "Cripto", "institution": "buda" })
}

/// A trade of a date gone by, `kind` either `buy` or `sell`.
fn trade(kind: &str, quantity: &str, unit_price: &str) -> Value {
    json!({
        "kind": kind,
        "occurredAt": "2026-03-01T09:30:00-05:00",
        "quantity": quantity,
        "unitPrice": unit_price
    })
}

fn deposit(occurred_at: &str) -> Value {
    json!({ "kind": "deposit", "occurredAt": occurred_at, "amount": "10" })
}

/// Money from an account no one has to `account`.
fn moved(account: &str) -> Value {
    json!({
        "fromAccountId": "0193a5b8-7c2e-7d4f-8a1b-000000000001",
        "toAccountId": account,
        "sent": "1",
        "occurredAt": "2026-01-10T12:30:00Z"
    })
}

/// An expense any account takes.
fn lunch(account: &str) -> Value {
    json!({
        "accountId": account,
        "kind": "expense",
        "amount": "25000",
        "category": { "code": "dining" },
        "occurredAt": "2026-03-01T12:30:00-05:00"
    })
}

/// `at`, in UTC, in RFC 3339 with `digits` digits of the second, the rest cut.
fn rfc_3339(at: OffsetDateTime, digits: usize) -> String {
    let fraction = format!("{:09}", at.nanosecond());
    format!(
        "{}T{:02}:{:02}:{:02}.{}Z",
        at.date(),
        at.hour(),
        at.minute(),
        at.second(),
        &fraction[..digits]
    )
}

/// One request the routes take to each that names an investment.
fn requests_to(investment: &str, movement: &str) -> [(&'static str, String, Option<Value>); 5] {
    let path = format!("/investments/{investment}");
    [
        ("PUT", path.clone(), Some(renamed())),
        ("POST", format!("{path}/archive"), None),
        ("GET", format!("{path}/movements"), None),
        (
            "POST",
            format!("{path}/movements"),
            Some(identified(
                trade("buy", "1", "1"),
                OffsetDateTime::now_utc(),
            )),
        ),
        ("DELETE", format!("{path}/movements/{movement}"), None),
    ]
}

// The card's flow (BAR-23 plan, task 7): a person opens an account, finds it in the list, changes
// it, and archives it once it holds nothing, after which the list no longer holds it.
#[tokio::test]
async fn a_person_creates_lists_updates_and_archives_an_account() {
    let app = App::start().await;
    let token = app.sign_in(ANA).await;

    let id = app.created(&token, savings()).await;
    let opened = json!({
        "id": id,
        "name": "Ahorros",
        "kind": "bank",
        "institution": "bancolombia",
        "currency": "COP",
        "balance": "1500000.00"
    });
    assert_eq!(app.accounts(&token).await, json!([opened]));

    let full = app
        .send("POST", &format!("/accounts/{id}/archive"), &token, None)
        .await;
    assert_error(&full, 409, "ACCOUNT_NOT_EMPTY");

    let updated = app
        .send("PUT", &format!("/accounts/{id}"), &token, Some(emptied()))
        .await;
    assert_eq!(updated.status, 200, "{}", updated.json());
    let changed = json!({
        "id": id,
        "name": "Nómina",
        "kind": "bank",
        "institution": "davivienda",
        "currency": "COP",
        "balance": "0.00"
    });
    assert_eq!(updated.json()["data"], changed);
    assert_eq!(app.accounts(&token).await, json!([changed]));

    let archived = app
        .send("POST", &format!("/accounts/{id}/archive"), &token, None)
        .await;
    assert_eq!(archived.status, 200, "{}", archived.json());
    assert_eq!(archived.json()["data"], Value::Null);
    assert_eq!(app.accounts(&token).await, json!([]));
}

// What the person's transactions leave, which no route records yet, is written to the database: the
// account opened with 10 and owes 25.50. A change of the name alone keeps that; a correction moves
// the opening balance by the 25.50 it adds; and one that would take the opening balance past its
// bound changes nothing.
#[tokio::test]
async fn an_update_keeps_a_balance_below_zero_unless_the_person_corrects_it() {
    let app = App::start().await;
    let token = app.sign_in(ANA).await;
    let id = app.created(&token, savings()).await;
    let path = format!("/accounts/{id}");
    let hold = |opening: &str, balance: &str| {
        app.postgres.psql(&format!(
            "UPDATE barras.accounts SET opening_balance = {opening}, balance = {balance} \
             WHERE id = '{id}'"
        ))
    };
    let stored = || {
        app.postgres.psql(&format!(
            "SELECT opening_balance, balance FROM barras.accounts WHERE id = '{id}'"
        ))
    };
    let named =
        |balance: Value| json!({ "name": "Nómina", "institution": "nu", "balance": balance });
    hold("10", "-25.5");

    let renamed = app
        .send("PUT", &path, &token, Some(named(Value::Null)))
        .await;
    assert_eq!(renamed.status, 200, "{}", renamed.json());
    assert_eq!(renamed.json()["data"]["name"], "Nómina");
    assert_eq!(renamed.json()["data"]["balance"], "-25.50");
    assert_eq!(stored(), "10.00|-25.50");
    let home = app.get(&token, "/dashboard").await;
    assert_eq!(home["figures"][0]["total"], "-25.50");

    let corrected = app
        .send("PUT", &path, &token, Some(named(json!("0"))))
        .await;
    assert_eq!(corrected.json()["data"]["balance"], "0.00");
    assert_eq!(stored(), "35.50|0.00");

    hold("999999999999999999.99", "-1");
    let refused = app
        .send("PUT", &path, &token, Some(named(json!("0"))))
        .await;
    assert_error(&refused, 409, "BALANCE_OUT_OF_RANGE");
    assert_eq!(stored(), "999999999999999999.99|-1.00");
}

// An account of another person is as missing as one that does not exist: neither its change nor
// its archive reaches it, and it stays as it was.
#[tokio::test]
async fn another_person_s_account_answers_account_not_found() {
    let app = App::start().await;
    let ana = app.sign_in(ANA).await;
    let bea = app.sign_in(BEA).await;
    let id = app.created(&ana, wallet()).await;
    let before = app.accounts(&ana).await;

    let updated = app
        .send(
            "PUT",
            &format!("/accounts/{id}"),
            &bea,
            Some(json!({ "name": "Mía", "balance": "10" })),
        )
        .await;
    let archived = app
        .send("POST", &format!("/accounts/{id}/archive"), &bea, None)
        .await;

    assert_error(&updated, 404, "ACCOUNT_NOT_FOUND");
    assert_error(&archived, 404, "ACCOUNT_NOT_FOUND");
    assert_eq!(app.accounts(&ana).await, before);
    assert_eq!(app.accounts(&bea).await, json!([]));
}

// The store counts the person's active accounts in the same step as the create, so the 51st is
// refused and nothing is created (BAR-22 spec §3.4).
#[tokio::test]
async fn the_51st_account_answers_account_limit_reached() {
    let app = App::start().await;
    let token = app.sign_in(ANA).await;
    for _ in 0..ACCOUNT_LIMIT {
        app.created(&token, wallet()).await;
    }

    let refused = app
        .send("POST", "/accounts", &token, Some(app.identified(wallet())))
        .await;

    assert_error(&refused, 409, "ACCOUNT_LIMIT_REACHED");
    assert_eq!(
        app.accounts(&token).await.as_array().map(Vec::len),
        Some(ACCOUNT_LIMIT)
    );
}

// The flow of a category of one's own (BAR-43 spec §3.4): made, renamed, its name refused twice, and
// archived, which leaves it in the list, marked, and frees its name. Another person reaches none of
// it.
#[tokio::test]
async fn a_person_makes_renames_and_archives_a_category_no_one_else_reaches() {
    let app = App::start().await;
    let ana = app.sign_in(ANA).await;
    let bea = app.sign_in(BEA).await;
    let pets = json!({ "kind": "expense", "name": "Mascotas" });
    let id = id_of(&app.post(&ana, "/categories", pets.clone()).await);
    let path = format!("/categories/{id}");
    let archive = format!("{path}/archive");
    let dogs = json!({ "name": "Perros" });

    let theirs = app.send("PUT", &path, &bea, Some(dogs.clone())).await;
    assert_error(&theirs, 404, "CATEGORY_NOT_FOUND");
    let theirs = app.send("POST", &archive, &bea, None).await;
    assert_error(&theirs, 404, "CATEGORY_NOT_FOUND");
    assert_eq!(app.get(&bea, "/categories").await["own"], json!([]));

    let renamed = app.send("PUT", &path, &ana, Some(dogs)).await;
    assert_eq!(renamed.status, 200, "{}", renamed.json());
    let mut category = json!({ "id": id, "kind": "expense", "name": "Perros", "archived": false });
    assert_eq!(renamed.json()["data"], category);

    let again = json!({ "kind": "expense", "name": "PERROS" });
    let taken = app
        .send("POST", "/categories", &ana, Some(again.clone()))
        .await;
    assert_error(&taken, 409, "CATEGORY_NAME_TAKEN");

    let archived = app.send("POST", &archive, &ana, None).await;
    assert_eq!(archived.status, 200, "{}", archived.json());
    category["archived"] = json!(true);
    let second = app.post(&ana, "/categories", again).await;
    let listed = app.get(&ana, "/categories").await;
    assert_eq!(listed["own"], json!([category, second]));
    assert_eq!(
        listed["defaults"]["income"],
        json!(["salary", "freelance", "sales", "gift", "other"])
    );
}

// The card's flow (BAR-24 plan, task 7): a person opens an investment, records what they buy and
// sell, deletes a movement, and archives it once it holds nothing.
#[tokio::test]
async fn a_person_opens_an_investment_moves_it_changes_it_and_archives_it() {
    let app = App::start().await;
    let token = app.sign_in(ANA).await;

    let id = app.opened(&token, bitcoin()).await;
    let mut investment = json!({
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
    });
    assert_eq!(app.investments(&token).await, json!([investment]));

    let (_, bought) = app
        .recorded(&token, &id, trade("buy", "0.50", "60000.10"))
        .await;
    investment["quantity"] = json!("0.5");
    investment["lastPrice"] = json!("60000.1");
    investment["value"] = json!("30000.05");
    assert_eq!(bought, investment);
    assert_eq!(app.investments(&token).await, json!([investment]));

    let archive = format!("/investments/{id}/archive");
    let full = app.send("POST", &archive, &token, None).await;
    assert_error(&full, 409, "INVESTMENT_NOT_EMPTY");

    let update = app
        .send(
            "PUT",
            &format!("/investments/{id}"),
            &token,
            Some(renamed()),
        )
        .await;
    investment["name"] = json!("Cripto");
    investment["institution"] = json!("buda");
    assert_eq!(update.status, 200, "{}", update.json());
    assert_eq!(update.json()["data"], investment);

    let (more, _) = app.recorded(&token, &id, trade("buy", "1", "2")).await;
    let deleted = app
        .send(
            "DELETE",
            &format!("/investments/{id}/movements/{}", id_of(&more)),
            &token,
            None,
        )
        .await;
    assert_eq!(deleted.status, 200, "{}", deleted.json());
    assert_eq!(
        deleted.json()["data"],
        json!({ "investment": investment, "account": null })
    );

    app.recorded(&token, &id, trade("sell", "0.5", "1")).await;
    let archived = app.send("POST", &archive, &token, None).await;
    assert_eq!(archived.status, 200, "{}", archived.json());
    assert_eq!(archived.json()["data"], Value::Null);
    assert_eq!(app.investments(&token).await, json!([]));
}

// The database keeps the microsecond and the answers the millisecond, so a record answered before
// its instant and its figures take the shape they are kept in would differ from the list.
#[tokio::test]
async fn a_recorded_movement_is_the_item_the_list_then_gives() {
    let app = App::start().await;
    let token = app.sign_in(ANA).await;
    let id = app.opened(&token, bitcoin()).await;
    let mut smallest = trade("buy", "0.000000000000000001", "0");
    smallest["occurredAt"] = json!("2026-03-01T09:30:00.123987654-05:00");
    let a_minute_ahead = json!({
        "kind": "price_update",
        "occurredAt": rfc_3339(app.now + Duration::MINUTE, 9),
        "unitPrice": "123456789012345678.1234567891"
    });

    let (first, _) = app.recorded(&token, &id, smallest).await;
    let (second, investment) = app.recorded(&token, &id, a_minute_ahead).await;

    assert_eq!(first["occurredAt"], "2026-03-01T14:30:00.123Z");
    assert_eq!(first["quantity"], "0.000000000000000001");
    assert_eq!(first["unitPrice"], "0");
    assert_eq!(second["occurredAt"], json!(rfc_3339(app.now, 3)));
    assert_eq!(second["unitPrice"], "123456789012345678.1234567891");
    assert_eq!(
        app.get(&token, &format!("/investments/{id}/movements"))
            .await,
        json!({ "items": [second, first], "next": null })
    );
    assert_eq!(app.investments(&token).await, json!([investment]));
}

// Four movements share an instant, so the pages end inside it: the id in `next` is what keeps one
// from being given twice or skipped (BAR-24 plan S8). They are dated before 1970, where the
// microseconds of a cursor are negative.
#[tokio::test]
async fn the_pages_of_movements_followed_to_the_last_give_each_once() {
    let app = App::start().await;
    let token = app.sign_in(ANA).await;
    let id = app.opened(&token, fund()).await;
    let mut newest_first = Vec::new();
    for occurred_at in [
        "1950-03-01T12:00:00Z",
        "1950-03-02T12:00:00.000001Z",
        "1950-03-02T12:00:00.000001Z",
        "1950-03-02T12:00:00.000001Z",
        "1950-03-02T12:00:00.000001Z",
        "1950-03-02T12:00:00.000002Z",
    ] {
        let (movement, _) = app.recorded(&token, &id, deposit(occurred_at)).await;
        newest_first.insert(0, movement);
    }

    for (limit, pages) in [(2, 3), (4, 2)] {
        let mut given = Vec::new();
        let mut query = format!("limit={limit}");
        for page in 1..=pages {
            let path = format!("/investments/{id}/movements?{query}");
            let data = app.get(&token, &path).await;
            given.extend_from_slice(data["items"].as_array().unwrap());
            assert_eq!(data["next"].is_null(), page == pages, "{limit}, {page}");
            if let Some(next) = data["next"].as_str() {
                query = format!("limit={limit}&after={next}");
            }
        }
        assert_eq!(given, newest_first, "{limit}");
    }
}

#[tokio::test]
async fn an_investment_of_another_person_or_archived_answers_investment_not_found() {
    let app = App::start().await;
    let ana = app.sign_in(ANA).await;
    let bea = app.sign_in(BEA).await;
    let id = app.opened(&ana, bitcoin()).await;
    let (movement, _) = app.recorded(&ana, &id, trade("buy", "1", "2")).await;
    let before = app.investments(&ana).await;

    for (method, path, body) in requests_to(&id, &id_of(&movement)) {
        let response = app.send(method, &path, &bea, body).await;
        assert_error(&response, 404, "INVESTMENT_NOT_FOUND");
    }
    assert_eq!(app.investments(&ana).await, before);
    assert_eq!(app.investments(&bea).await, json!([]));

    app.recorded(&ana, &id, trade("sell", "1", "2")).await;
    let archived = app
        .send("POST", &format!("/investments/{id}/archive"), &ana, None)
        .await;
    assert_eq!(archived.status, 200, "{}", archived.json());
    for (method, path, body) in requests_to(&id, &id_of(&movement)) {
        let response = app.send(method, &path, &ana, body).await;
        assert_error(&response, 404, "INVESTMENT_NOT_FOUND");
    }
}

#[tokio::test]
async fn a_segment_that_is_no_uuid_answers_route_not_found() {
    let app = App::start().await;
    let token = app.sign_in(ANA).await;
    let id = app.opened(&token, bitcoin()).await;
    let (movement, _) = app.recorded(&token, &id, trade("buy", "1", "2")).await;

    let [.., no_movement] = requests_to(&id, "1");
    for (method, path, body) in requests_to("1", &id_of(&movement))
        .into_iter()
        .chain([no_movement])
    {
        let response = app.send(method, &path, &token, body).await;
        assert_error(&response, 404, "ROUTE_NOT_FOUND");
    }
}

#[tokio::test]
async fn a_movement_refused_answers_its_code_and_changes_nothing() {
    let app = App::start().await;
    let token = app.sign_in(ANA).await;
    let other = app.opened(&token, bitcoin()).await;
    let (elsewhere, _) = app.recorded(&token, &other, trade("buy", "1", "2")).await;
    let id = app.opened(&token, bitcoin()).await;
    let (bought, _) = app.recorded(&token, &id, trade("buy", "2", "3")).await;
    app.recorded(&token, &id, trade("sell", "2", "3")).await;
    let investments = app.investments(&token).await;
    let path = format!("/investments/{id}/movements");
    let movements = app.get(&token, &path).await;
    let mut tomorrow = trade("buy", "1", "2");
    tomorrow["occurredAt"] = json!(rfc_3339(app.now + Duration::DAY, 3));

    for (body, status, code) in [
        (json!({}), 422, "VALIDATION_FAILED"),
        (
            deposit("2026-03-01T12:00:00Z"),
            422,
            "MOVEMENT_KIND_NOT_ALLOWED",
        ),
        (tomorrow, 422, "MOVEMENT_DATE_NOT_VALID"),
        (trade("sell", "1", "3"), 409, "HOLDING_WOULD_BE_NEGATIVE"),
        (
            trade("buy", "999999999999999999", "9"),
            409,
            "HOLDING_OUT_OF_RANGE",
        ),
    ] {
        let response = app
            .send("POST", &path, &token, Some(app.identified(body)))
            .await;
        assert_error(&response, status, code);
    }
    for (movement, status, code) in [
        (&elsewhere, 404, "MOVEMENT_NOT_FOUND"),
        (&bought, 409, "HOLDING_WOULD_BE_NEGATIVE"),
    ] {
        let path = format!("{path}/{}", id_of(movement));
        let response = app.send("DELETE", &path, &token, None).await;
        assert_error(&response, status, code);
    }

    assert_eq!(app.investments(&token).await, investments);
    assert_eq!(app.get(&token, &path).await, movements);
}

// The store counts the person's active investments in the same step as the create, as it does
// their accounts (BAR-22 spec §3.7).
#[tokio::test]
async fn the_51st_investment_answers_investment_limit_reached() {
    let app = App::start().await;
    let token = app.sign_in(ANA).await;
    for _ in 0..INVESTMENT_LIMIT {
        app.opened(&token, fund()).await;
    }

    let refused = app
        .send("POST", "/investments", &token, Some(app.identified(fund())))
        .await;

    assert_error(&refused, 409, "INVESTMENT_LIMIT_REACHED");
    assert_eq!(
        app.investments(&token).await.as_array().map(Vec::len),
        Some(INVESTMENT_LIMIT)
    );
}

/// The listed Bitcoin and Ethereum, priced in USD, and Ecopetrol, in COP, as the migrations list
/// them.
const BTC_USD: &str = "01a295e5-e000-7000-8000-0000000a0001";
const ETH_USD: &str = "01a295e5-e000-7000-8000-0000000a0003";
const ECOPETROL: &str = "01a295e5-e000-7000-8000-0000000a0106";

/// `body` with the instrument it names.
fn following(mut body: Value, instrument: Value) -> Value {
    body["instrumentId"] = instrument;
    body
}

// An investment follows a listed instrument of its class and its currency; an update that names it
// again keeps it, and one that names none leaves it unlinked (BAR-33 plan R8).
#[tokio::test]
async fn an_investment_follows_a_listed_instrument_until_an_update_names_none() {
    let app = App::start().await;
    let token = app.sign_in(ANA).await;

    let mut investment = app
        .record(&token, "/investments", following(bitcoin(), json!(BTC_USD)))
        .await;
    assert_eq!(investment["instrumentId"], BTC_USD);
    assert_eq!(app.investments(&token).await, json!([investment]));
    let path = format!("/investments/{}", id_of(&investment));

    let kept = app
        .send(
            "PUT",
            &path,
            &token,
            Some(following(renamed(), json!(BTC_USD))),
        )
        .await;
    assert_eq!(kept.status, 200, "{}", kept.json());
    assert_eq!(kept.json()["data"]["instrumentId"], BTC_USD);

    let unlinked = app
        .send(
            "PUT",
            &path,
            &token,
            Some(following(renamed(), Value::Null)),
        )
        .await;
    assert_eq!(unlinked.status, 200, "{}", unlinked.json());
    investment["name"] = json!("Cripto");
    investment["institution"] = json!("buda");
    investment["instrumentId"] = Value::Null;
    assert_eq!(unlinked.json()["data"], investment);
    assert_eq!(app.investments(&token).await, json!([investment]));
}

// Of two investments that follow Bitcoin and one that follows Ethereum, whose quote is 7 days old,
// the first two are worth Bitcoin's price; a write answers the value entered (ADR-0049).
#[tokio::test]
async fn the_list_is_worth_the_quote_in_force_and_a_write_answers_what_was_entered() {
    let postgres = PostgresContainer::start().await;
    migrate(&DatabaseUrl::parse(postgres.url()).unwrap())
        .await
        .unwrap();
    let now = OffsetDateTime::now_utc();
    for (instrument, price, at) in [
        (BTC_USD, "88250.55", now - Duration::HOUR),
        (ETH_USD, "3000", now - Duration::days(7)),
    ] {
        postgres.psql(&format!(
            "INSERT INTO barras.quotes_latest VALUES ('{instrument}', {price}, 0, 1, 1, 1, 1, '{}')",
            rfc_3339(at, 3)
        ));
    }
    let app = App::start_on(postgres, now).await;
    let token = app.sign_in(ANA).await;
    let nothing = json!({ "investments": [], "sources": [] });
    assert_eq!(app.get(&token, "/investments").await, nothing);

    let mut listed = Vec::new();
    for (instrument, quantity, market) in [
        (BTC_USD, "0.1", Some("8825.06")),
        (BTC_USD, "0.3", Some("26475.17")),
        (ETH_USD, "2", None),
    ] {
        let body = following(bitcoin(), json!(instrument));
        let id = app.opened(&token, body).await;
        let (_, mut held) = app
            .recorded(&token, &id, trade("buy", quantity, "50"))
            .await;
        assert_eq!(held["valuedBy"], "entered");
        assert_eq!(held["quoteAt"], Value::Null);
        if let Some(value) = market {
            held["value"] = json!(value);
            held["valuedBy"] = json!("market");
            held["quoteAt"] = json!(rfc_3339(now - Duration::HOUR, 3));
        }
        listed.push(held);
    }

    let data = app.get(&token, "/investments").await;
    assert_eq!(data["investments"], json!(listed));
    assert_eq!(
        data["sources"],
        json!([{
            "source": "Bitstamp",
            "text": "Market data by Bitstamp",
            "link": "https://www.bitstamp.net",
        }])
    );
}

// An instrument of another currency, of another class in the same currency, that no investment of a
// bank may follow, or that the catalog does not list, is refused, and nothing is opened or changed.
#[tokio::test]
async fn a_link_that_does_not_hold_answers_instrument_not_linkable_and_changes_nothing() {
    let app = App::start().await;
    let token = app.sign_in(ANA).await;
    let crypto_in_pesos =
        json!({ "name": "Cripto", "class": "crypto", "institution": "binance", "currency": "COP" });
    let unknown = json!(InstrumentId::generate().to_string());
    let investment = app.record(&token, "/investments", bitcoin()).await;
    let path = format!("/investments/{}", id_of(&investment));

    let refused = [
        (
            "POST",
            "/investments",
            app.identified(following(crypto_in_pesos.clone(), json!(ETH_USD))),
        ),
        (
            "POST",
            "/investments",
            app.identified(following(crypto_in_pesos, json!(ECOPETROL))),
        ),
        (
            "POST",
            "/investments",
            app.identified(following(fund(), json!(ECOPETROL))),
        ),
        (
            "POST",
            "/investments",
            app.identified(following(bitcoin(), unknown.clone())),
        ),
        ("PUT", path.as_str(), following(renamed(), unknown)),
    ];
    for (method, path, body) in refused {
        let response = app.send(method, path, &token, Some(body)).await;
        assert_error(&response, 422, "INSTRUMENT_NOT_LINKABLE");
    }

    assert_eq!(app.investments(&token).await, json!([investment]));
}

#[tokio::test]
async fn an_instrument_id_that_is_not_a_canonical_uuid_answers_validation_failed() {
    let app = App::start().await;
    let token = app.sign_in(ANA).await;

    let response = app
        .send(
            "POST",
            "/investments",
            &token,
            Some(app.identified(following(bitcoin(), json!("BTC-USD")))),
        )
        .await;

    assert_error(&response, 422, "VALIDATION_FAILED");
    assert_eq!(
        response.json()["error"]["fields"],
        json!({ "instrumentId": ["is not valid"] })
    );
    assert_eq!(app.investments(&token).await, json!([]));
}

const TOKEN: &str = "a token the offline app accepts";

/// The offline app, which accepts `TOKEN` for a person signed in now.
fn offline_app() -> TestClient {
    let now = OffsetDateTime::now_utc();
    let principal = Principal {
        user_id: UserId::generate(),
        session_id: SessionId::parse("0193a5b8-7c2e-7d4f-8a1b-000000000001").unwrap(),
        role: Role::Trader,
        entitlements: Entitlements::lite(),
        expires_at: now + Duration::minutes(15),
        signed_in_at: Some(now),
    };
    let dependencies = Dependencies {
        verifier: Arc::new(FixedTokens::new().with(TOKEN, principal)),
        ..Dependencies::offline().unwrap()
    };
    TestClient::new(build_app(dependencies).unwrap().http())
}

// Every request is one the store would take, so each reaches the offline store, which answers
// unavailable, as Postgres down would (BAR-23 plan S9, BAR-24 plan S11).
#[tokio::test]
async fn every_route_answers_capital_unavailable_on_the_offline_app() {
    let client = offline_app();
    let id = UserId::generate().to_string();
    let now = OffsetDateTime::now_utc();

    for (method, path, body) in [
        ("GET", "/accounts".to_owned(), None),
        (
            "POST",
            "/accounts".to_owned(),
            Some(identified(savings(), now)),
        ),
        ("PUT", format!("/accounts/{id}"), Some(emptied())),
        ("POST", format!("/accounts/{id}/archive"), None),
        ("GET", "/investments".to_owned(), None),
        (
            "POST",
            "/investments".to_owned(),
            Some(identified(bitcoin(), now)),
        ),
        ("GET", "/dashboard".to_owned(), None),
        ("GET", "/transactions?month=2026-12".to_owned(), None),
        (
            "POST",
            "/transactions".to_owned(),
            Some(identified(lunch(&id), now)),
        ),
        ("PUT", format!("/transactions/{id}"), Some(lunch(&id))),
        ("DELETE", format!("/transactions/{id}"), None),
        ("GET", "/transfers".to_owned(), None),
        (
            "POST",
            "/transfers".to_owned(),
            Some(identified(moved(&id), now)),
        ),
        ("DELETE", format!("/transfers/{id}"), None),
    ]
    .into_iter()
    .chain(requests_to(&id, &id))
    {
        let response = signed_in(&client, method, &path, TOKEN, body).await;
        assert_error(&response, 503, "CAPITAL_UNAVAILABLE");
    }
}
