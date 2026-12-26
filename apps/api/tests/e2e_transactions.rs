//! The routes of a person's income and expenses (BAR-43 spec §3.2, §3.3, §3.14), in-process through
//! `TestClient`, on the app of `support`, with a Postgres and a Valkey container of each test's own:
//! each write and the balances it answers; the filters, the month in the person's own zone among
//! them; every rule of a body and of a query; what is another person's found by path, filter and
//! body alike as if it did not exist; and no word a person wrote in any log.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration test crate: every item is test code

mod support;

use std::io;
use std::sync::{Arc, Mutex};

use barras_testkit::PostgresContainer;
use serde_json::{Value, json};
use time::Duration;
use time::format_description::well_known::Rfc3339;
use time::macros::datetime;
use tracing_subscriber::fmt::MakeWriter;

use support::{ANA, App, BEA, assert_error};

const NO_ONE_S: &str = "0193a5b8-7c2e-7d4f-8a1b-000000000001";

impl App {
    /// The app at noon of 15 January 2026 in Bogotá.
    async fn in_january() -> Self {
        let postgres = PostgresContainer::start().await;
        Self::start_on(postgres, datetime!(2026-01-15 17:00 UTC)).await
    }

    /// Opens an account of cash that holds `balance`: its id.
    async fn cash(&self, token: &str, currency: &str, balance: &str) -> String {
        let body = json!({
            "name": "Billetera", "kind": "cash", "currency": currency, "balance": balance
        });
        id_of(&self.record(token, "/accounts", body).await)
    }

    async fn category(&self, token: &str, kind: &str) -> String {
        let body = json!({ "kind": kind, "name": "Mascotas" });
        id_of(&self.post(token, "/categories", body).await)
    }

    /// Records `body`: the id of the transaction.
    async fn recorded(&self, token: &str, body: Value) -> String {
        let recorded = self.record(token, "/transactions", body).await;
        id_of(&recorded["transaction"])
    }

    /// The ids of the transactions `query` lists.
    async fn listed(&self, token: &str, query: &str) -> Vec<String> {
        let page = self.get(token, &format!("/transactions{query}")).await;
        page["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(id_of)
            .collect()
    }

    async fn balances(&self, token: &str) -> Vec<Value> {
        let mut accounts = self.get(token, "/accounts").await["accounts"].take();
        let accounts = accounts.as_array_mut().unwrap();
        accounts
            .iter_mut()
            .map(|one| one["balance"].take())
            .collect()
    }
}

fn id_of(data: &Value) -> String {
    data["id"].as_str().unwrap().to_owned()
}

fn lunch(account: &str) -> Value {
    json!({
        "accountId": account,
        "kind": "expense",
        "amount": "25000.5",
        "category": { "code": "dining" },
        "occurredAt": "2026-01-10T12:30:00-05:00"
    })
}

fn salary(account: &str) -> Value {
    json!({
        "accountId": account,
        "kind": "income",
        "amount": "100",
        "category": { "code": "salary" },
        "occurredAt": "2026-01-01T08:00:00-05:00"
    })
}

/// `body` with `field` set to `value`.
fn with(mut body: Value, field: &str, value: Value) -> Value {
    body[field] = value;
    body
}

#[tokio::test]
async fn a_person_records_edits_moves_and_deletes_and_each_answer_holds_the_balances() {
    let app = App::in_january().await;
    let ana = app.sign_in(ANA).await;
    let pesos = app.cash(&ana, "COP", "20000").await;
    let dollars = app.cash(&ana, "USD", "10").await;

    let sent = with(lunch(&pesos), "note", json!("  Almuerzo con Bea "));
    let recorded = app.record(&ana, "/transactions", sent).await;
    let id = id_of(&recorded["transaction"]);
    let mut transaction = json!({
        "id": id,
        "accountId": pesos,
        "kind": "expense",
        "amount": "25000.50",
        "currency": "COP",
        "category": { "code": "dining", "id": null },
        "occurredAt": "2026-01-10T17:30:00.000Z",
        "note": "Almuerzo con Bea",
        "repeated": false
    });
    assert_eq!(recorded["transaction"], transaction);
    assert_eq!(recorded["accounts"].as_array().unwrap().len(), 1);
    assert_eq!(recorded["accounts"][0]["id"], json!(pesos));
    assert_eq!(recorded["accounts"][0]["balance"], json!("-5000.50"));
    let page = app.get(&ana, "/transactions").await;
    assert_eq!(page, json!({ "items": [transaction], "next": null }));

    let path = format!("/transactions/{id}");
    let edited = app.send("PUT", &path, &ana, Some(salary(&dollars))).await;
    assert_eq!(edited.status, 200, "{}", edited.json());
    let edited = edited.json()["data"].take();
    transaction = json!({
        "id": id,
        "accountId": dollars,
        "kind": "income",
        "amount": "100.00",
        "currency": "USD",
        "category": { "code": "salary", "id": null },
        "occurredAt": "2026-01-01T13:00:00.000Z",
        "note": null,
        "repeated": false
    });
    assert_eq!(edited["transaction"], transaction);
    let changed: Vec<_> = edited["accounts"].as_array().unwrap().iter().collect();
    let changed: Vec<_> = changed
        .iter()
        .map(|one| (one["id"].clone(), one["balance"].clone()))
        .collect();
    let expected = [
        (json!(dollars), json!("110.00")),
        (json!(pesos), json!("20000.00")),
    ];
    assert_eq!(changed, expected);
    assert_eq!(app.balances(&ana).await, ["20000.00", "110.00"]);

    let deleted = app.send("DELETE", &path, &ana, None).await;
    assert_eq!(deleted.status, 200, "{}", deleted.json());
    assert_eq!(deleted.json()["data"]["balance"], json!("10.00"));
    let again = app.send("DELETE", &path, &ana, None).await;
    assert_error(&again, 404, "TRANSACTION_NOT_FOUND");
    assert_eq!(app.listed(&ana, "").await, Vec::<String>::new());
}

// A card owes the day it is added. The person corrects the debt, buys with it, and may not archive
// it while they owe; Home then says they owe more than they have.
#[tokio::test]
async fn a_card_owes_from_the_day_it_is_added_and_lowers_the_capital_by_its_debt() {
    let app = App::in_january().await;
    let ana = app.sign_in(ANA).await;
    app.cash(&ana, "COP", "100000").await;
    let card = json!({
        "name": "Visa", "kind": "credit_card", "institution": "nu", "currency": "COP",
        "balance": "-400000"
    });
    let created = app.record(&ana, "/accounts", card).await;
    assert_eq!(created["balance"], "-400000.00");
    let card = id_of(&created);

    let path = format!("/accounts/{card}");
    let correction = json!({ "name": "Visa", "institution": "nu", "balance": "-300000" });
    let corrected = app.send("PUT", &path, &ana, Some(correction)).await;
    assert_eq!(corrected.status, 200, "{}", corrected.json());

    app.recorded(&ana, lunch(&card)).await;
    assert_eq!(app.balances(&ana).await, ["100000.00", "-325000.50"]);
    let archive = format!("{path}/archive");
    let owed = app.send("POST", &archive, &ana, None).await;
    assert_error(&owed, 409, "ACCOUNT_NOT_EMPTY");

    let home = app.get(&ana, "/dashboard").await;
    let pesos = &home["figures"][0];
    assert_eq!(pesos["currency"], "COP");
    assert_eq!(pesos["total"], "-225000.50");
    let bank = &pesos["classes"][2];
    assert_eq!([&bank["class"], &bank["value"]], ["bank", "-225000.50"]);
    let month = app.get(&ana, "/months?month=2026-01").await;
    assert_eq!(month["figures"][0]["expenses"], "25000.50");
}

#[tokio::test]
async fn the_list_goes_a_page_at_a_time_and_keeps_to_its_filters() {
    let app = App::in_january().await;
    let ana = app.sign_in(ANA).await;
    let one = app.cash(&ana, "COP", "0").await;
    let two = app.cash(&ana, "COP", "0").await;
    let pets = app.category(&ana, "expense").await;
    // 23:30 of 31 December in Bogotá, and 1 January in UTC.
    let late = with(
        lunch(&one),
        "occurredAt",
        json!("2025-12-31T23:30:00-05:00"),
    );
    let late = app.recorded(&ana, late).await;
    let pay = app.recorded(&ana, salary(&two)).await;
    let vet = with(lunch(&two), "category", json!({ "id": pets }));
    let vet = app.recorded(&ana, vet).await;

    for (query, expected) in [
        ("".to_owned(), vec![&vet, &pay, &late]),
        ("?month=2026-01".to_owned(), vec![&vet, &pay]),
        ("?month=2025-12".to_owned(), vec![&late]),
        ("?kind=income".to_owned(), vec![&pay]),
        ("?category=dining".to_owned(), vec![&late]),
        (format!("?category={pets}"), vec![&vet]),
        (format!("?account={two}&kind=expense"), vec![&vet]),
        (format!("?account={one}&month=2026-01"), vec![]),
    ] {
        let listed = app.listed(&ana, &query).await;
        assert_eq!(listed.iter().collect::<Vec<_>>(), expected, "{query}");
    }
    let first = app.get(&ana, "/transactions?limit=2").await;
    assert_eq!(first["items"].as_array().unwrap().len(), 2);
    let next = first["next"].as_str().unwrap();
    let rest = app
        .get(&ana, &format!("/transactions?limit=2&after={next}"))
        .await;
    assert_eq!(
        (id_of(&rest["items"][0]), &rest["next"]),
        (late.clone(), &Value::Null)
    );

    // The month follows the zone the person sets, at once.
    app.postgres.psql(
        "INSERT INTO barras.user_settings (user_id, time_zone, created_at, updated_at) \
         SELECT id, 'UTC', now(), now() FROM barras.users \
         ON CONFLICT (user_id) DO UPDATE SET time_zone = 'UTC'",
    );
    assert_eq!(app.listed(&ana, "?month=2026-01").await, [vet, pay, late]);
    assert_eq!(
        app.listed(&ana, "?month=2025-12").await,
        Vec::<String>::new()
    );
}

// The status, the code and the message of each answer are the ones an id no one has gets.
#[tokio::test]
async fn what_is_another_person_s_answers_as_what_does_not_exist_by_path_filter_and_body() {
    let app = App::in_january().await;
    let ana = app.sign_in(ANA).await;
    let bea = app.sign_in(BEA).await;
    let theirs = app.cash(&ana, "COP", "100000").await;
    let pets = app.category(&ana, "expense").await;
    let lunch_of_ana = app.recorded(&ana, lunch(&theirs)).await;
    let mine = app.cash(&bea, "COP", "0").await;
    let my_own = app.recorded(&bea, lunch(&mine)).await;

    for (id, code, requests) in [
        (
            &lunch_of_ana,
            "TRANSACTION_NOT_FOUND",
            vec![
                ("PUT", "/transactions/{id}".to_owned(), Some(lunch(&mine))),
                ("DELETE", "/transactions/{id}".to_owned(), None),
            ],
        ),
        (
            &theirs,
            "ACCOUNT_NOT_FOUND",
            vec![
                ("GET", "/transactions?account={id}".to_owned(), None),
                (
                    "POST",
                    "/transactions".to_owned(),
                    Some(app.identified(lunch("{id}"))),
                ),
                (
                    "PUT",
                    format!("/transactions/{my_own}"),
                    Some(lunch("{id}")),
                ),
            ],
        ),
        (
            &pets,
            "CATEGORY_NOT_FOUND",
            vec![
                ("GET", "/transactions?category={id}".to_owned(), None),
                (
                    "POST",
                    "/transactions".to_owned(),
                    Some(app.identified(with(lunch(&mine), "category", json!({ "id": "{id}" })))),
                ),
                (
                    "PUT",
                    format!("/transactions/{my_own}"),
                    Some(with(lunch(&mine), "category", json!({ "id": "{id}" }))),
                ),
            ],
        ),
    ] {
        for (method, path, body) in requests {
            let mut answers = Vec::new();
            for id in [id.as_str(), NO_ONE_S] {
                let path = path.replace("{id}", id);
                let body = body.as_ref().map(|body| {
                    serde_json::from_str(&body.to_string().replace("{id}", id)).unwrap()
                });
                let answer = app.send(method, &path, &bea, body).await;
                assert_error(&answer, 404, code);
                answers.push(answer.json());
            }
            assert_eq!(answers[0], answers[1], "{method} {path}");
        }
    }

    assert_eq!(app.balances(&ana).await, ["74999.50"]);
    assert_eq!(app.balances(&bea).await, ["-25000.50"]);
    assert_eq!(app.listed(&ana, "").await, [lunch_of_ana]);
}

#[tokio::test]
async fn every_field_that_breaks_its_rule_is_named_and_nothing_is_recorded() {
    let app = App::start().await;
    let ana = app.sign_in(ANA).await;
    let account = app.cash(&ana, "COP", "0").await;

    let empty = app
        .send("POST", "/transactions", &ana, Some(json!({})))
        .await;
    assert_error(&empty, 422, "VALIDATION_FAILED");
    let named = fields(&empty.json());
    let required = [
        "accountId",
        "amount",
        "category",
        "id",
        "kind",
        "occurredAt",
    ];
    assert_eq!(named, required);

    let both = json!({ "code": "dining", "id": NO_ONE_S });
    for (field, value, key) in [
        ("accountId", json!("me"), "accountId"),
        ("kind", json!("transfer"), "kind"),
        ("amount", json!("0"), "amount"),
        ("amount", json!("-1"), "amount"),
        ("amount", json!("0.001"), "amount"),
        ("amount", json!("1000000000000000000"), "amount"),
        ("category", json!({}), "category"),
        ("category", both, "category"),
        ("category", json!({ "code": "salary" }), "category.code"),
        ("category", json!({ "id": "pets" }), "category.id"),
        ("occurredAt", json!("2026-01-10"), "occurredAt"),
        ("note", json!(" "), "note"),
        ("note", json!("a\nb"), "note"),
        ("note", json!("ñ".repeat(201)), "note"),
    ] {
        let body = with(lunch(&account), field, value.clone());
        let refused = app
            .send("POST", "/transactions", &ana, Some(app.identified(body)))
            .await;
        assert_error(&refused, 422, "VALIDATION_FAILED");
        assert_eq!(fields(&refused.json()), [key], "{field} {value}");
    }
    let unknown = json!({ "accountId": account, "kind": "x", "category": { "code": "Mascotas" } });
    let refused = app.send("POST", "/transactions", &ana, Some(unknown)).await;
    let named = fields(&refused.json());
    assert_eq!(
        named,
        ["amount", "category.code", "id", "kind", "occurredAt"]
    );

    let ahead = app.now + Duration::minutes(6);
    let ahead = ahead.format(&Rfc3339).unwrap();
    for occurred_at in [ahead.as_str(), "1899-12-31T23:59:59-05:00"] {
        let body = with(lunch(&account), "occurredAt", json!(occurred_at));
        let refused = app
            .send("POST", "/transactions", &ana, Some(app.identified(body)))
            .await;
        assert_error(&refused, 422, "TRANSACTION_DATE_NOT_VALID");
    }

    for (query, key) in [
        ("month=2026-13", "month"),
        ("kind=transfer", "kind"),
        ("category=Mascotas", "category"),
        ("category=salary&kind=expense", "category"),
        ("account=me", "account"),
        ("limit=51", "limit"),
        ("limit=0", "limit"),
        ("after=1", "after"),
    ] {
        let path = format!("/transactions?{query}");
        let refused = app.send("GET", &path, &ana, None).await;
        assert_error(&refused, 422, "VALIDATION_FAILED");
        assert_eq!(fields(&refused.json()), [key], "{query}");
    }

    let most = with(lunch(&account), "amount", json!("999999999999999999.99"));
    app.recorded(&ana, most.clone()).await;
    let refused = app
        .send("POST", "/transactions", &ana, Some(app.identified(most)))
        .await;
    assert_error(&refused, 409, "BALANCE_OUT_OF_RANGE");
    assert_eq!(app.balances(&ana).await, ["-999999999999999999.99"]);
}

/// The keys `error.fields` names, in order.
fn fields(answer: &Value) -> Vec<String> {
    let fields = answer["error"]["fields"].as_object().unwrap();
    let mut keys: Vec<String> = fields.keys().cloned().collect();
    keys.sort();
    keys
}

/// What a subscriber of a test writes.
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

impl<'writer> MakeWriter<'writer> for Capture {
    type Writer = Self;

    fn make_writer(&'writer self) -> Self::Writer {
        self.clone()
    }
}

// Whether the write passes, is refused at the boundary, by the domain or by the database's outage.
#[tokio::test]
async fn no_note_nor_amount_is_in_any_log_whatever_becomes_of_the_request() {
    const NOTE: &str = "Regalo secreto";
    const AMOUNT: &str = "7654321.09";
    let app = App::start().await;
    let ana = app.sign_in(ANA).await;
    let account = app.cash(&ana, "COP", "0").await;
    let capture = Capture::default();
    // The default of this thread alone, where the test's runtime runs every task.
    let logging = tracing::subscriber::set_default(
        tracing_subscriber::fmt()
            .json()
            .with_max_level(tracing::Level::DEBUG)
            .with_writer(capture.clone())
            .finish(),
    );

    let noted = with(lunch(&account), "note", json!(NOTE));
    let noted = with(noted, "amount", json!(AMOUNT));
    let id = app.recorded(&ana, noted.clone()).await;
    let path = format!("/transactions/{id}");
    let edited = app.send("PUT", &path, &ana, Some(noted.clone())).await;
    assert_eq!(edited.status, 200);
    app.get(&ana, "/transactions").await;
    // A repeat, the same id with other words, and the id of a transaction deleted.
    let repeated = with(noted.clone(), "id", json!(id));
    let other = with(repeated.clone(), "note", json!(format!("{NOTE} 2")));
    for (body, status) in [(&repeated, 200), (&other, 409)] {
        let answer = app
            .send("POST", "/transactions", &ana, Some(body.clone()))
            .await;
        assert_eq!(answer.status, status, "{}", answer.json());
    }
    assert_eq!(app.send("DELETE", &path, &ana, None).await.status, 200);
    let deleted = app
        .send("POST", "/transactions", &ana, Some(repeated))
        .await;
    assert_error(&deleted, 409, "RECORD_DELETED");
    let long = format!("{NOTE}{}", "ñ".repeat(200));
    for (field, value) in [
        ("note", json!(long)),
        ("accountId", json!(NO_ONE_S)),
        ("occurredAt", json!("2028-01-01T00:00:00Z")),
    ] {
        let refused = with(noted.clone(), field, value);
        let refused = app
            .send("POST", "/transactions", &ana, Some(app.identified(refused)))
            .await;
        assert!(refused.status >= 400, "{}", refused.status);
    }
    // A refused write rolls back in a task of this thread, which psql blocks: until it has, its lock
    // on the table would keep the rename waiting for good.
    let open = "SELECT count(*) FROM pg_stat_activity WHERE state LIKE 'idle in transaction%'";
    while app.postgres.psql(open) != "0" {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    app.postgres
        .psql("ALTER TABLE barras.transactions RENAME TO hidden");
    let failed = app
        .send("POST", "/transactions", &ana, Some(app.identified(noted)))
        .await;
    assert_error(&failed, 503, "CAPITAL_UNAVAILABLE");
    drop(logging);

    let logs = String::from_utf8(capture.0.lock().unwrap().clone()).unwrap();
    assert!(logs.contains("request failed"), "the logs were captured");
    assert!(logs.contains("/api/v1/transactions"), "the requests too");
    for secret in [NOTE, "secreto", AMOUNT, "7654321"] {
        assert!(!logs.contains(secret), "{secret} is in the logs");
    }
}
