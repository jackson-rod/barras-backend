//! What a person asks to repeat every month (BAR-43 spec §3.17), in-process through `TestClient`, on
//! the app of `support`, with a Postgres and a Valkey container of each test's own: what the switch
//! of `POST /transactions` starts, once however many times it is sent; the list, a change and a
//! stop; what an archived account stops; what is another person's; the limit; and no word or amount
//! in any log. The calendar and the races are the module's tests' and `int_repetitions`', and the
//! job's run is `barras-ingest`'s.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration test crate: every item is test code

mod support;

use std::io;
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex};

use barras_adapter_http::testing::TestRequest;
use barras_adapter_postgres::{CapitalRepetitionRepository, DatabaseUrl, Pools};
use barras_capital::application::RecordRepetitions;
use barras_kernel::FixedClock;
use barras_testkit::PostgresContainer;
use serde_json::{Value, json};
use time::OffsetDateTime;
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

    /// Opens an account of cash in pesos that holds `balance`: its id.
    async fn cash(&self, token: &str, balance: &str) -> String {
        let body = json!({
            "name": "Billetera", "kind": "cash", "currency": "COP", "balance": balance
        });
        id_of(&self.record(token, "/accounts", body).await)
    }

    async fn repetitions(&self, token: &str) -> Vec<Value> {
        let mut data = self.get(token, "/repetitions").await;
        serde_json::from_value(data["repetitions"].take()).unwrap()
    }

    /// Records the rent on `account` and starts its repetition, which it answers as listed.
    async fn repeating(&self, token: &str, account: &str) -> Value {
        self.record(token, "/transactions", monthly(rent(account)))
            .await;
        self.repetitions(token).await.pop().unwrap()
    }

    /// Runs what `barras-ingest` does each hour, at the time `at`: how many it recorded.
    async fn job(&self, at: OffsetDateTime) -> u64 {
        let url = DatabaseUrl::parse(self.postgres.url()).unwrap();
        let pools = Pools::new("e2e_repetitions", &url, &url, NonZeroU32::MIN);
        let job = RecordRepetitions {
            repetitions: Arc::new(CapitalRepetitionRepository::new(&pools)),
            clock: Arc::new(FixedClock::new(at)),
        };
        job.execute().await.unwrap().transactions
    }
}

fn id_of(data: &Value) -> String {
    data["id"].as_str().unwrap().to_owned()
}

/// An expense of 10 January, whose day has gone by in the app's month.
fn rent(account: &str) -> Value {
    json!({
        "accountId": account,
        "kind": "expense",
        "amount": "1500000.5",
        "category": { "code": "housing" },
        "occurredAt": "2026-01-10T12:30:00-05:00",
        "note": "  Arriendo "
    })
}

/// `body` with `field` set to `value`.
fn with(mut body: Value, field: &str, value: Value) -> Value {
    body[field] = value;
    body
}

fn monthly(body: Value) -> Value {
    with(body, "repeatsMonthly", json!(true))
}

/// What a change sends to keep everything of the rent but its account.
fn change(account: &str) -> Value {
    json!({
        "accountId": account,
        "amount": "1500000.50",
        "category": { "code": "housing" },
        "note": "Arriendo",
        "day": 10
    })
}

#[tokio::test]
async fn the_switch_starts_one_once_however_many_times_the_body_is_sent() {
    let app = App::in_january().await;
    let ana = app.sign_in(ANA).await;
    let account = app.cash(&ana, "2000000").await;
    let body = app.identified(monthly(rent(&account)));

    let first = app.post(&ana, "/transactions", body.clone()).await;
    assert_eq!(first["transaction"]["repeated"], json!(false));
    let repeat = app
        .send("POST", "/transactions", &ana, Some(body.clone()))
        .await;
    assert_eq!(repeat.status, 200, "{}", repeat.json());
    assert_eq!(repeat.json()["data"], first);
    let plain = with(body, "repeatsMonthly", json!(false));
    let plain = app.send("POST", "/transactions", &ana, Some(plain)).await;
    assert_error(&plain, 409, "RECORD_ID_TAKEN");

    let repetitions = app.repetitions(&ana).await;
    let expected = json!({
        "id": id_of(&repetitions[0]),
        "accountId": account,
        "kind": "expense",
        "amount": "1500000.50",
        "currency": "COP",
        "category": { "code": "housing", "id": null },
        "note": "Arriendo",
        "day": 10,
        "nextOn": "2026-02-10",
        "state": "active"
    });
    assert_eq!(repetitions, [expected]);
    let accounts = app.get(&ana, "/accounts").await;
    assert_eq!(accounts["accounts"][0]["balance"], json!("499999.50"));
}

#[tokio::test]
async fn a_plain_expense_starts_none_and_an_older_app_s_repeat_is_still_its_own() {
    let app = App::in_january().await;
    let ana = app.sign_in(ANA).await;
    let account = app.cash(&ana, "0").await;
    let body = app.identified(rent(&account));

    let first = app.post(&ana, "/transactions", body.clone()).await;
    for off in [json!(false), Value::Null] {
        let repeat = with(body.clone(), "repeatsMonthly", off);
        let repeat = app.send("POST", "/transactions", &ana, Some(repeat)).await;
        assert_eq!(repeat.status, 200, "{}", repeat.json());
    }

    assert_eq!(app.repetitions(&ana).await, Vec::<Value>::new());
    let path = format!("/transactions/{}", id_of(&first["transaction"]));
    let edit = app
        .send("PUT", &path, &ana, Some(monthly(rent(&account))))
        .await;
    assert_error(&edit, 400, "MALFORMED_REQUEST");
    assert_eq!(app.repetitions(&ana).await, Vec::<Value>::new());
    assert_eq!(app.job(datetime!(2026-03-11 17:00 UTC)).await, 0);
}

#[tokio::test]
async fn each_month_is_recorded_as_repeated_and_a_change_or_a_stop_touches_none_of_them() {
    let app = App::in_january().await;
    let ana = app.sign_in(ANA).await;
    let account = app.cash(&ana, "0").await;
    let mut repetition = app.repeating(&ana, &account).await;
    let path = format!("/repetitions/{}", id_of(&repetition));

    assert_eq!(app.job(datetime!(2026-02-10 17:00 UTC)).await, 1);
    let listed = app.get(&ana, "/transactions").await;
    let said: Vec<_> = listed["items"].as_array().unwrap().iter().collect();
    let said: Vec<_> = said
        .iter()
        .map(|one| (one["occurredAt"].clone(), one["repeated"].clone()))
        .collect();
    let expected = [
        (json!("2026-02-10T05:00:00.000Z"), json!(true)),
        (json!("2026-01-10T17:30:00.000Z"), json!(false)),
    ];
    assert_eq!(said, expected);

    // `other` is a code of both kinds: it takes the repetition's.
    let body = json!({
        "accountId": account, "amount": "1600000", "category": { "code": "other" }, "day": 31
    });
    let changed = app.send("PUT", &path, &ana, Some(body)).await;
    assert_eq!(changed.status, 200, "{}", changed.json());
    for (field, value) in [
        ("amount", json!("1600000.00")),
        ("category", json!({ "code": "other", "id": null })),
        ("note", Value::Null),
        ("day", json!(31)),
        // The app's clock is still in January, and February is recorded already.
        ("nextOn", json!("2026-03-31")),
    ] {
        repetition[field] = value;
    }
    assert_eq!(changed.json()["data"], repetition);
    assert_eq!(app.repetitions(&ana).await, [repetition]);

    let stopped = app.send("DELETE", &path, &ana, None).await;
    assert_eq!(stopped.status, 200, "{}", stopped.json());
    assert_eq!(stopped.json()["data"], Value::Null);
    let again = app.send("DELETE", &path, &ana, None).await;
    assert_error(&again, 404, "REPETITION_NOT_FOUND");
    assert_eq!(app.repetitions(&ana).await, Vec::<Value>::new());
    assert_eq!(app.job(datetime!(2026-04-30 17:00 UTC)).await, 0);
    assert_eq!(app.get(&ana, "/transactions").await, listed);
}

#[tokio::test]
async fn an_archived_account_stops_its_own_until_it_has_another() {
    let app = App::in_january().await;
    let ana = app.sign_in(ANA).await;
    let account = app.cash(&ana, "1500000.50").await;
    let repetition = app.repeating(&ana, &account).await;
    let archive = format!("/accounts/{account}/archive");
    assert_eq!(app.send("POST", &archive, &ana, None).await.status, 200);

    let stopped = with(repetition.clone(), "nextOn", Value::Null);
    let stopped = with(stopped, "state", json!("account_archived"));
    assert_eq!(app.repetitions(&ana).await, [stopped]);
    assert_eq!(app.job(datetime!(2026-02-11 17:00 UTC)).await, 0);

    let path = format!("/repetitions/{}", id_of(&repetition));
    let same = app.send("PUT", &path, &ana, Some(change(&account))).await;
    assert_error(&same, 404, "ACCOUNT_NOT_FOUND");
    let other = app.cash(&ana, "0").await;
    let moved = app.send("PUT", &path, &ana, Some(change(&other))).await;
    assert_eq!(moved.status, 200, "{}", moved.json());
    let expected = with(repetition, "accountId", json!(other));
    assert_eq!(moved.json()["data"], expected);
}

// The status, the code and the message of each answer are the ones an id no one has gets.
#[tokio::test]
async fn what_is_another_person_s_answers_as_what_does_not_exist() {
    let app = App::in_january().await;
    let ana = app.sign_in(ANA).await;
    let bea = app.sign_in(BEA).await;
    let theirs = app.cash(&ana, "0").await;
    let pets = json!({ "kind": "expense", "name": "Mascotas" });
    let pets = id_of(&app.post(&ana, "/categories", pets).await);
    let repetition = app.repeating(&ana, &theirs).await;
    let mine = app.cash(&bea, "0").await;
    let own = id_of(&app.repeating(&bea, &mine).await);
    let before = app.repetitions(&bea).await;

    let own = format!("/repetitions/{own}");
    let pet = with(change(&mine), "category", json!({ "id": "{id}" }));
    let id = id_of(&repetition);
    let one = "/repetitions/{id}";
    for (id, code, method, path, body) in [
        (&id, "REPETITION_NOT_FOUND", "PUT", one, Some(change(&mine))),
        (&id, "REPETITION_NOT_FOUND", "DELETE", one, None),
        (
            &theirs,
            "ACCOUNT_NOT_FOUND",
            "PUT",
            &own,
            Some(change("{id}")),
        ),
        (&pets, "CATEGORY_NOT_FOUND", "PUT", &own, Some(pet)),
    ] {
        let mut answers = Vec::new();
        for id in [id.as_str(), NO_ONE_S] {
            let body = body
                .as_ref()
                .map(|body| serde_json::from_str(&body.to_string().replace("{id}", id)).unwrap());
            let path = path.replace("{id}", id);
            let answer = app.send(method, &path, &bea, body).await;
            assert_error(&answer, 404, code);
            answers.push(answer.json());
        }
        assert_eq!(answers[0], answers[1], "{method} {path} {code}");
    }
    assert_eq!(app.repetitions(&ana).await, [repetition]);
    assert_eq!(app.repetitions(&bea).await, before);
}

#[tokio::test]
async fn the_51st_is_refused_with_its_transaction_and_a_plain_one_is_not() {
    let app = App::in_january().await;
    let ana = app.sign_in(ANA).await;
    let account = app.cash(&ana, "0").await;
    app.postgres.psql(
        "INSERT INTO barras.repetitions \
             (id, user_id, account_id, kind, amount, category_code, day, next_on, created_at, \
              updated_at) \
         SELECT uuidv7(), user_id, id, 'expense', 1, 'other', 1, '2026-02-01', now(), now() \
         FROM barras.accounts, generate_series(1, 49)",
    );
    app.record(&ana, "/transactions", monthly(rent(&account)))
        .await;
    assert_eq!(app.repetitions(&ana).await.len(), 50);
    let before = app.get(&ana, "/transactions").await;

    let body = app.identified(monthly(rent(&account)));
    let refused = app
        .send("POST", "/transactions", &ana, Some(body.clone()))
        .await;
    assert_error(&refused, 409, "REPETITION_LIMIT_REACHED");
    assert_eq!(app.repetitions(&ana).await.len(), 50);
    assert_eq!(app.get(&ana, "/transactions").await, before);

    // Nothing kept the refused id, so the same one records without the switch.
    let plain = with(body, "repeatsMonthly", json!(false));
    app.post(&ana, "/transactions", plain).await;
}

// Every role holds both permissions, so none is answered `PERMISSION_DENIED`: the tests of the HTTP
// adapter hold that each route asks for its own.
#[tokio::test]
async fn no_route_answers_who_has_not_signed_in() {
    let app = App::in_january().await;
    let one = format!("/api/v1/repetitions/{NO_ONE_S}");
    for (method, path) in [
        ("GET", "/api/v1/repetitions"),
        ("PUT", one.as_str()),
        ("DELETE", one.as_str()),
    ] {
        let answer = app.client.send(TestRequest::new(method, path)).await;
        assert_error(&answer, 401, "UNAUTHENTICATED");
    }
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

#[tokio::test]
async fn no_note_nor_amount_is_in_any_log_whatever_becomes_of_the_request() {
    const NOTE: &str = "Regalo secreto";
    // Longer than any duration, whose digits a shorter one could meet.
    const AMOUNT: &str = "98765432109876.54";
    let app = App::in_january().await;
    let ana = app.sign_in(ANA).await;
    let account = app.cash(&ana, "0").await;
    let capture = Capture::default();
    // The default of this thread alone, where the test's runtime runs every task.
    let logging = tracing::subscriber::set_default(
        tracing_subscriber::fmt()
            .json()
            .with_max_level(tracing::Level::DEBUG)
            .with_writer(capture.clone())
            .finish(),
    );

    let secret = |body| with(with(body, "note", json!(NOTE)), "amount", json!(AMOUNT));
    app.record(&ana, "/transactions", monthly(secret(rent(&account))))
        .await;
    let repetition = app.repetitions(&ana).await.pop().unwrap();
    let path = format!("/repetitions/{}", id_of(&repetition));
    let changed = secret(change(&account));
    for (body, status) in [
        (changed.clone(), 200),
        (with(changed.clone(), "day", json!(32)), 422),
        (with(changed.clone(), "accountId", json!(NO_ONE_S)), 404),
    ] {
        let answer = app.send("PUT", &path, &ana, Some(body)).await;
        assert_eq!(answer.status, status, "{}", answer.json());
    }
    assert_eq!(app.job(datetime!(2026-02-10 17:00 UTC)).await, 1);
    // A refused write rolls back in a task of this thread, which psql blocks: until it has, its lock
    // on the table would keep the rename waiting for good.
    let open = "SELECT count(*) FROM pg_stat_activity WHERE state LIKE 'idle in transaction%'";
    while app.postgres.psql(open) != "0" {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    app.postgres
        .psql("ALTER TABLE barras.repetitions RENAME TO hidden");
    let failed = app.send("PUT", &path, &ana, Some(changed)).await;
    assert_error(&failed, 503, "CAPITAL_UNAVAILABLE");
    drop(logging);

    let logs = String::from_utf8(capture.0.lock().unwrap().clone()).unwrap();
    assert!(logs.contains("request failed"), "the logs were captured");
    assert!(
        logs.contains("/api/v1/repetitions/{id}"),
        "the requests too"
    );
    for secret in [NOTE, "secreto", AMOUNT, "98765432109876"] {
        assert!(!logs.contains(secret), "{secret} is in the logs");
    }
}
