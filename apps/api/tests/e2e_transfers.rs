//! The money a person moves between their accounts, and between one and an investment (ADR-0055;
//! BAR-114 plan), against the real app
//! and a Postgres of each test's own: a card paid with the month as it was, a transfer deleted and
//! listed, one between two currencies, a buy that leaves the capital as it was, what is another person's answered as what does not exist,
//! and no amount nor note in any log.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

mod support;

use std::io;
use std::sync::{Arc, Mutex};

use barras_testkit::PostgresContainer;
use serde_json::{Value, json};
use time::macros::datetime;
use tracing_subscriber::fmt::MakeWriter;

use support::{ANA, App, BEA, assert_error};

const NO_ONE_S: &str = "0193a5b8-7c2e-7d4f-8a1b-000000000001";

/// The app at noon of 15 January 2026 in Bogotá.
async fn in_january() -> App {
    let postgres = PostgresContainer::start().await;
    App::start_on(postgres, datetime!(2026-01-15 17:00 UTC)).await
}

fn id_of(data: &Value) -> String {
    data["id"].as_str().unwrap().to_owned()
}

/// Opens an account that holds `balance`: its id.
async fn account(app: &App, token: &str, kind: &str, currency: &str, balance: &str) -> String {
    let institution = if kind == "cash" {
        Value::Null
    } else {
        json!("nu")
    };
    let body = json!({
        "name": "Cuenta", "kind": kind, "institution": institution, "currency": currency,
        "balance": balance
    });
    id_of(&app.record(token, "/accounts", body).await)
}

fn transfer(from: &str, to: &str, sent: &str) -> Value {
    json!({
        "fromAccountId": from,
        "toAccountId": to,
        "sent": sent,
        "occurredAt": "2026-01-10T12:30:00-05:00"
    })
}

async fn balances(app: &App, token: &str) -> Vec<Value> {
    let accounts = app.get(token, "/accounts").await;
    let accounts = accounts["accounts"].as_array().unwrap();
    accounts.iter().map(|one| one["balance"].clone()).collect()
}

#[tokio::test]
async fn paying_a_card_moves_both_balances_and_leaves_the_month_and_the_capital_as_they_were() {
    let app = in_january().await;
    let ana = app.sign_in(ANA).await;
    let bank = account(&app, &ana, "bank", "COP", "500000").await;
    let card = account(&app, &ana, "credit_card", "COP", "0").await;
    let groceries = json!({
        "accountId": card, "kind": "expense", "amount": "120000",
        "category": { "code": "groceries" }, "occurredAt": "2026-01-05T12:00:00-05:00"
    });
    app.record(&ana, "/transactions", groceries).await;
    let month = app.get(&ana, "/months?month=2026-01").await;
    assert_eq!(month["figures"][0]["expenses"], "120000.00");
    let total = |home: Value| home["figures"][0]["total"].clone();
    assert_eq!(total(app.get(&ana, "/dashboard").await), "380000.00");

    let paid = app
        .record(&ana, "/transfers", transfer(&bank, &card, "120000"))
        .await;

    assert_eq!(paid["from"]["balance"], "380000.00");
    assert_eq!(paid["to"]["balance"], "0.00");
    assert_eq!(balances(&app, &ana).await, ["380000.00", "0.00"]);
    assert_eq!(app.get(&ana, "/months?month=2026-01").await, month);
    assert_eq!(total(app.get(&ana, "/dashboard").await), "380000.00");
    let listed = app.get(&ana, &format!("/transfers?account={card}")).await;
    assert_eq!(listed["items"], json!([paid["transfer"]]));

    let path = format!("/transfers/{}", id_of(&paid["transfer"]));
    let deleted = app.send("DELETE", &path, &ana, None).await;
    assert_eq!(deleted.status, 200, "{}", deleted.json());
    assert_eq!(deleted.json()["data"]["to"]["balance"], "-120000.00");
    assert_eq!(balances(&app, &ana).await, ["500000.00", "-120000.00"]);
    let again = app.send("DELETE", &path, &ana, None).await;
    assert_error(&again, 404, "TRANSFER_NOT_FOUND");
}

#[tokio::test]
async fn two_currencies_take_both_amounts_one_takes_one_and_the_date_is_judged() {
    let app = in_january().await;
    let ana = app.sign_in(ANA).await;
    let pesos = account(&app, &ana, "bank", "COP", "500000").await;
    let more = account(&app, &ana, "cash", "COP", "0").await;
    let dollars = account(&app, &ana, "cash", "USD", "0").await;
    let with = |mut body: Value, field: &str, value: &str| {
        body[field] = json!(value);
        body
    };

    let bare = transfer(&pesos, &dollars, "400000");
    let within = transfer(&pesos, &more, "1");
    for (body, code) in [
        (bare.clone(), "CONVERTED_AMOUNT_NOT_VALID"),
        (
            with(within.clone(), "received", "1"),
            "CONVERTED_AMOUNT_NOT_VALID",
        ),
        (
            with(within, "occurredAt", "2026-01-16T00:00:00Z"),
            "TRANSACTION_DATE_NOT_VALID",
        ),
        (transfer(&pesos, &pesos, "1"), "VALIDATION_FAILED"),
    ] {
        let refused = app
            .send("POST", "/transfers", &ana, Some(app.identified(body)))
            .await;
        assert_error(&refused, 422, code);
    }
    let done = app
        .record(&ana, "/transfers", with(bare, "received", "100"))
        .await;
    assert_eq!(done["transfer"]["receivedCurrency"], "USD");
    assert_eq!(balances(&app, &ana).await, ["100000.00", "0.00", "100.00"]);
}

/// Opens an investment: the path of its movements.
async fn investment(app: &App, token: &str, class: &str, currency: &str) -> String {
    let body = json!({
        "name": "Inversión", "class": class, "institution": "nu", "currency": currency
    });
    let id = id_of(&app.record(token, "/investments", body).await);
    format!("/investments/{id}/movements")
}

fn deposit(amount: &str, account: Value) -> Value {
    json!({
        "kind": "deposit", "occurredAt": "2026-01-10T12:30:00-05:00", "amount": amount,
        "account": account
    })
}

#[tokio::test]
async fn what_an_account_pays_for_leaves_the_capital_as_it_was_and_a_deletion_gives_it_back() {
    let app = in_january().await;
    let ana = app.sign_in(ANA).await;
    let cash = account(&app, &ana, "cash", "COP", "500000").await;
    let fund = investment(&app, &ana, "bank", "COP").await;
    let month = app.get(&ana, "/months?month=2026-01").await;
    let total = |home: Value| home["figures"][0]["total"].clone();

    let body = deposit("600000", json!({ "id": cash }));
    let paid = app.record(&ana, &fund, body).await;

    assert_eq!(paid["account"]["balance"], "-100000.00");
    assert_eq!(paid["movement"]["account"]["amount"], "600000.00");
    assert_eq!(total(app.get(&ana, "/dashboard").await), "500000.00");
    assert_eq!(app.get(&ana, "/months?month=2026-01").await, month);

    let coins = investment(&app, &ana, "crypto", "COP").await;
    let buy = json!({
        "kind": "buy", "occurredAt": "2026-01-10T12:30:00-05:00", "quantity": "0.5",
        "unitPrice": "50000.5", "account": { "id": cash }
    });
    let bought = app.record(&ana, &coins, buy).await;
    assert_eq!(bought["account"]["balance"], "-125000.25");
    assert_eq!(total(app.get(&ana, "/dashboard").await), "500000.00");
    let path = format!("{coins}/{}", id_of(&bought["movement"]));
    assert_eq!(app.send("DELETE", &path, &ana, None).await.status, 200);

    // One that names no account changes none: the money comes from outside.
    let bare = app.record(&ana, &fund, deposit("1000", Value::Null)).await;
    assert_eq!(bare["account"], Value::Null);
    assert_eq!(balances(&app, &ana).await, ["-100000.00"]);
    assert_eq!(total(app.get(&ana, "/dashboard").await), "501000.00");

    let path = format!("{fund}/{}", id_of(&paid["movement"]));
    let deleted = app.send("DELETE", &path, &ana, None).await;
    assert_eq!(deleted.status, 200, "{}", deleted.json());
    let deleted = deleted.json()["data"].take();
    assert_eq!(deleted["account"]["balance"], "500000.00");
    assert_eq!(deleted["investment"]["value"], "1000.00");
    assert_eq!(balances(&app, &ana).await, ["500000.00"]);
}

#[tokio::test]
async fn the_deletion_of_a_movement_whose_account_is_archived_leaves_it_at_zero() {
    let app = in_january().await;
    let ana = app.sign_in(ANA).await;
    let cash = account(&app, &ana, "cash", "COP", "100").await;
    let fund = investment(&app, &ana, "bank", "COP").await;
    let body = deposit("100", json!({ "id": cash }));
    let paid = app.record(&ana, &fund, body.clone()).await;
    let archive = format!("/accounts/{cash}/archive");
    assert_eq!(app.send("POST", &archive, &ana, None).await.status, 200);

    let refused = app
        .send("POST", &fund, &ana, Some(app.identified(body)))
        .await;
    assert_error(&refused, 404, "ACCOUNT_NOT_FOUND");
    let path = format!("{fund}/{}", id_of(&paid["movement"]));
    let deleted = app.send("DELETE", &path, &ana, None).await;

    assert_eq!(deleted.status, 200, "{}", deleted.json());
    assert_eq!(deleted.json()["data"]["account"]["balance"], "0.00");
    let opening = "SELECT opening_balance || ' ' || balance FROM barras.accounts";
    assert_eq!(app.postgres.psql(opening), "0.00 0.00");
    assert_eq!(balances(&app, &ana).await, Vec::<Value>::new());
}

// The status, the code and the message of each answer are the ones an id no one has gets.
#[tokio::test]
async fn what_is_another_person_s_answers_as_what_does_not_exist_by_path_filter_and_body() {
    let app = in_january().await;
    let ana = app.sign_in(ANA).await;
    let bea = app.sign_in(BEA).await;
    let theirs = account(&app, &ana, "cash", "COP", "100").await;
    let other = account(&app, &ana, "cash", "COP", "0").await;
    let done = app
        .record(&ana, "/transfers", transfer(&theirs, &other, "40"))
        .await;
    let moved = id_of(&done["transfer"]);
    let mine = account(&app, &bea, "cash", "COP", "0").await;
    let fund = investment(&app, &bea, "bank", "COP").await;

    for (id, code, method, path, body) in [
        (
            &moved,
            "TRANSFER_NOT_FOUND",
            "DELETE",
            "/transfers/{id}",
            None,
        ),
        (
            &theirs,
            "ACCOUNT_NOT_FOUND",
            "GET",
            "/transfers?account={id}",
            None,
        ),
        (
            &theirs,
            "ACCOUNT_NOT_FOUND",
            "POST",
            "/transfers",
            Some(app.identified(transfer("{id}", &mine, "1"))),
        ),
        (
            &theirs,
            "ACCOUNT_NOT_FOUND",
            "POST",
            "/transfers",
            Some(app.identified(transfer(&mine, "{id}", "1"))),
        ),
        (
            &theirs,
            "ACCOUNT_NOT_FOUND",
            "POST",
            fund.as_str(),
            Some(app.identified(deposit("1", json!({ "id": "{id}" })))),
        ),
    ] {
        let mut answers = Vec::new();
        for id in [id.as_str(), NO_ONE_S] {
            let body = body.as_ref().map(|body: &Value| {
                serde_json::from_str(&body.to_string().replace("{id}", id)).unwrap()
            });
            let path = path.replace("{id}", id);
            let answer = app.send(method, &path, &bea, body).await;
            assert_error(&answer, 404, code);
            answers.push(answer.json());
        }
        assert_eq!(answers[0], answers[1], "{method} {path}");
    }
    assert_eq!(balances(&app, &ana).await, ["60.00", "40.00"]);
    assert_eq!(balances(&app, &bea).await, ["0.00"]);
}

/// Where the logs of one test go.
#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl io::Write for Capture {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for Capture {
    type Writer = Self;

    fn make_writer(&'a self) -> Self {
        self.clone()
    }
}

#[tokio::test]
async fn no_note_nor_amount_is_in_any_log_whether_the_transfer_passes_or_not() {
    let app = in_january().await;
    let ana = app.sign_in(ANA).await;
    let one = account(&app, &ana, "cash", "COP", "0").await;
    let two = account(&app, &ana, "cash", "COP", "0").await;
    let capture = Capture::default();
    // The default of this thread alone, where the test's runtime runs every task.
    let logging = tracing::subscriber::set_default(
        tracing_subscriber::fmt()
            .json()
            .with_max_level(tracing::Level::DEBUG)
            .with_writer(capture.clone())
            .finish(),
    );

    let mut noted = transfer(&one, &two, "7654321.09");
    noted["note"] = json!("Regalo secreto");
    app.record(&ana, "/transfers", noted.clone()).await;
    app.get(&ana, "/transfers").await;
    for (field, value) in [
        ("note", json!("Regalo secreto\nde Ana")),
        ("received", json!("7654321.09")),
        ("toAccountId", json!(NO_ONE_S)),
    ] {
        let mut refused = noted.clone();
        refused[field] = value;
        let refused = app
            .send("POST", "/transfers", &ana, Some(app.identified(refused)))
            .await;
        assert!(refused.status >= 400, "{field}: {}", refused.status);
    }
    drop(logging);

    let logs = String::from_utf8(capture.0.lock().unwrap().clone()).unwrap();
    assert!(logs.contains("/api/v1/transfers"), "the logs were captured");
    for secret in ["secreto", "7654321"] {
        assert!(!logs.contains(secret), "{secret} is in the logs");
    }
}
