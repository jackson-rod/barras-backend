//! The routes of what Barras read and a person has not confirmed (BAR-43 spec §3.9, §3.14; BAR-49
//! plan), in-process through `TestClient`, on the app of `support`, with a Postgres and a Valkey
//! container of each test's own: a draft counts nowhere until it is confirmed, once; what is refused
//! leaves it open; another person's is found by no route; and nothing of what was read is in any log.
//! And the one that makes them, `POST /receipts`: one draft a receipt, at most 60 an hour.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration test crate: every item is test code

mod support;

use std::io;
use std::sync::{Arc, Mutex};

use barras_adapter_http::testing::TestResponse;
use barras_kernel::BOGOTA;
use barras_testkit::PostgresContainer;
use serde_json::{Value, json};
use time::Duration;
use time::format_description::well_known::Rfc3339;
use time::macros::datetime;
use tracing_subscriber::fmt::MakeWriter;

use support::{ANA, App, BEA, assert_error};

const MERCHANT: &str = "Droguería Saturno";

/// A line that no answer and no log may repeat.
const LINE: &str = "CLIENTE PERSONA INVENTADA";

impl App {
    /// The receipt `text` of an expense of 12,500.50 pesos made an hour ago, its label apart from its
    /// amount.
    fn receipt(&self, text: &str) -> Value {
        let at = (self.now - Duration::HOUR).to_offset(BOGOTA);
        let (year, month, day) = at.to_calendar_date();
        let date = format!(
            "FECHA {day:02}/{:02}/{year} {:02}:{:02}",
            u8::from(month),
            at.hour(),
            at.minute()
        );
        json!({ "lines": [
            line(MERCHANT, 0, 0),
            line("NIT 900.000.001-1", 0, 30),
            line(&date, 0, 60),
            line("TOTAL", 0, 90),
            line("$ 12.500,50", 600, 92),
            line(text, 0, 120),
        ] })
    }

    async fn read(&self, token: &str, text: &str) -> TestResponse {
        let body = self.receipt(text);
        self.send("POST", "/receipts", token, Some(body)).await
    }

    /// The id of the draft that the receipt `text` makes.
    async fn draft(&self, token: &str, text: &str) -> String {
        let draft = self.post(token, "/receipts", self.receipt(text)).await;
        draft["id"].as_str().unwrap().to_owned()
    }

    async fn account(&self, token: &str) -> String {
        let body = json!({
            "name": "Billetera", "kind": "cash", "currency": "COP", "balance": "20000"
        });
        let account = self.record(token, "/accounts", body).await;
        account["id"].as_str().unwrap().to_owned()
    }

    /// What the draft's expense is once its person says in which account and category.
    fn expense(&self, account: &str) -> Value {
        let occurred_at = (self.now - Duration::HOUR).format(&Rfc3339).unwrap();
        self.identified(json!({
            "accountId": account, "kind": "expense", "amount": "12500.50",
            "category": { "code": "groceries" }, "occurredAt": occurred_at
        }))
    }

    /// All a person sees that a transaction changes.
    async fn figures(&self, token: &str) -> Vec<Value> {
        let mut figures = Vec::new();
        for path in [
            "/accounts",
            "/transactions",
            "/months?month=2026-01",
            "/dashboard",
            "/budgets",
        ] {
            figures.push(self.get(token, path).await);
        }
        figures
    }
}

fn line(text: &str, x: u32, y: u32) -> Value {
    let corner = |x, y| json!({ "x": x, "y": y });
    let corners = [
        corner(x, y),
        corner(x + 300, y),
        corner(x + 300, y + 20),
        corner(x, y + 20),
    ];
    json!({ "text": text, "corners": corners })
}

fn confirm(draft: &str) -> String {
    format!("/drafts/{draft}/confirm")
}

#[tokio::test]
async fn a_draft_changes_no_figure_until_it_is_confirmed_and_then_counts_once() {
    let postgres = PostgresContainer::start().await;
    let app = App::start_on(postgres, datetime!(2026-01-15 17:00 UTC)).await;
    let ana = app.sign_in(ANA).await;
    let account = app.account(&ana).await;
    let budget = json!({
        "category": { "code": "groceries" }, "period": "month", "limit": "50000",
        "currency": "COP"
    });
    app.post(&ana, "/budgets", budget).await;
    let before = app.figures(&ana).await;

    let draft = app.draft(&ana, "one").await;
    let discarded = app.draft(&ana, "two").await;
    assert_eq!(app.figures(&ana).await, before);
    let page = app.get(&ana, "/drafts").await;
    assert_eq!(page["items"][0]["merchant"], json!(MERCHANT));
    assert_eq!(page["items"].as_array().unwrap().len(), 2);
    let path = format!("/drafts/{discarded}");
    assert_eq!(app.send("DELETE", &path, &ana, None).await.status, 200);
    assert_eq!(app.figures(&ana).await, before);

    // Refused by its date and by its account, the draft stays.
    let body = app.expense(&account);
    for (field, value, status, code) in [
        (
            "occurredAt",
            "2090-01-01T00:00:00Z",
            422,
            "TRANSACTION_DATE_NOT_VALID",
        ),
        ("accountId", draft.as_str(), 404, "ACCOUNT_NOT_FOUND"),
    ] {
        let mut refused = body.clone();
        refused[field] = json!(value);
        let refused = app
            .send("POST", &confirm(&draft), &ana, Some(refused))
            .await;
        assert_error(&refused, status, code);
    }
    app.get(&ana, &format!("/drafts/{draft}")).await;

    let first = app.post(&ana, &confirm(&draft), body.clone()).await;
    assert_eq!(first["accounts"][0]["balance"], json!("7499.50"));
    let after = app.figures(&ana).await;
    assert!(
        after
            .iter()
            .zip(&before)
            .all(|(after, before)| after != before)
    );
    let repeat = app.send("POST", &confirm(&draft), &ana, Some(body)).await;
    assert_eq!(repeat.status, 200, "{}", repeat.json());
    assert_eq!(repeat.json()["data"], first);
    let another = app.expense(&account);
    let another = app
        .send("POST", &confirm(&draft), &ana, Some(another))
        .await;
    assert_error(&another, 404, "DRAFT_NOT_FOUND");
    assert_eq!(app.figures(&ana).await, after);

    // The receipt is known while its transaction is there, and read again once it is deleted.
    let known = app.read(&ana, "one").await;
    assert_error(&known, 409, "RECEIPT_ALREADY_RECORDED");
    // Another receipt of the same purchase says which transaction it may be.
    let twin = app.draft(&ana, "three").await;
    let twin = app.get(&ana, &format!("/drafts/{twin}")).await;
    assert_eq!(twin["possibleDuplicate"], first["transaction"]);
    let transaction = first["transaction"]["id"].as_str().unwrap();
    let path = format!("/transactions/{transaction}");
    assert_eq!(app.send("DELETE", &path, &ana, None).await.status, 200);
    assert_eq!(app.draft(&ana, "one").await, draft);
}

#[tokio::test]
async fn another_person_s_draft_is_found_by_no_route() {
    let app = App::start().await;
    let ana = app.sign_in(ANA).await;
    let bea = app.sign_in(BEA).await;
    let account = app.account(&bea).await;
    let draft = app.draft(&ana, "one").await;

    let one = format!("/drafts/{draft}");
    for (method, path, body) in [
        ("GET", &one, None),
        ("DELETE", &one, None),
        ("POST", &confirm(&draft), Some(app.expense(&account))),
    ] {
        let answer = app.send(method, path, &bea, body).await;
        assert_error(&answer, 404, "DRAFT_NOT_FOUND");
    }
    let empty = json!({ "items": [], "next": null });
    assert_eq!(app.get(&bea, "/drafts").await, empty);
    assert_eq!(app.get(&bea, "/transactions").await, empty);
}

#[tokio::test]
async fn a_receipt_makes_one_draft_however_many_times_it_is_sent() {
    let app = App::start().await;
    let ana = app.sign_in(ANA).await;

    let first = app.post(&ana, "/receipts", app.receipt("one")).await;
    assert_eq!(first["state"], json!("ready"));
    assert_eq!(first["merchant"], json!(MERCHANT));
    assert_eq!(first["amount"], json!("12500.50"));
    assert_eq!(first["currency"], json!("COP"));
    let id = first["id"].as_str().unwrap();
    let path = format!("/drafts/{id}");
    assert_eq!(app.get(&ana, &path).await, first);

    let again = app.read(&ana, "one").await;
    assert_eq!(again.status, 200, "{}", again.json());
    assert_eq!(again.json()["data"], first);
    // Discarded, it is read again on the same draft.
    assert_eq!(app.send("DELETE", &path, &ana, None).await.status, 200);
    assert_eq!(app.draft(&ana, "one").await, id);

    let unreadable = json!({ "lines": [line(MERCHANT, 0, 0)] });
    let draft = app.post(&ana, "/receipts", unreadable.clone()).await;
    assert_eq!(draft["state"], json!("unreadable"));
    let anew = app.post(&ana, "/receipts", unreadable).await;
    assert_eq!(anew["id"], draft["id"]);
}

#[tokio::test]
async fn a_receipt_reaches_nothing_of_another_person_s() {
    let app = App::start().await;
    let ana = app.sign_in(ANA).await;
    let bea = app.sign_in(BEA).await;
    let theirs = app.account(&bea).await;
    let spent = app.expense(&theirs);
    app.post(&bea, "/transactions", spent).await;
    let empty = json!({ "name": "Vieja", "kind": "cash", "currency": "COP", "balance": "0" });
    let archived = app.record(&ana, "/accounts", empty).await;
    let archived = archived["id"].as_str().unwrap().to_owned();
    let path = format!("/accounts/{archived}/archive");
    assert_eq!(app.send("POST", &path, &ana, None).await.status, 200);

    for account in [theirs, archived] {
        let mut receipt = app.receipt("one");
        receipt["accountId"] = json!(account);
        let refused = app.send("POST", "/receipts", &ana, Some(receipt)).await;
        assert_error(&refused, 404, "ACCOUNT_NOT_FOUND");
    }
    // The same purchase, of the other person alone.
    let draft = app.post(&ana, "/receipts", app.receipt("one")).await;
    assert_eq!(draft["possibleDuplicate"], Value::Null);
    let draft = app.post(&bea, "/receipts", app.receipt("one")).await;
    assert_ne!(draft["possibleDuplicate"], Value::Null);
}

#[tokio::test]
async fn past_sixty_receipts_an_hour_a_person_waits_and_no_one_else_does() {
    let app = App::start().await;
    let ana = app.sign_in(ANA).await;
    let bea = app.sign_in(BEA).await;

    // Twice the limit, so that one hour refuses though it turns in between.
    let mut read = 0;
    let refused = loop {
        let answer = app.read(&ana, "one").await;
        if answer.status == 429 {
            break answer;
        }
        read += 1;
        assert!(read <= 120, "no receipt was refused");
    };

    assert!(read >= 60, "refused after {read}");
    assert_error(&refused, 429, "RATE_LIMITED");
    let wait: u32 = refused.header("retry-after").unwrap().parse().unwrap();
    assert!((1..=3_600).contains(&wait), "{wait}");
    app.draft(&bea, "one").await;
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
async fn nothing_of_what_was_read_is_in_any_log_whatever_becomes_of_the_request() {
    let app = App::start().await;
    let ana = app.sign_in(ANA).await;
    let account = app.account(&ana).await;
    let capture = Capture::default();
    // The default of this thread alone, where the test's runtime runs every task.
    let logging = tracing::subscriber::set_default(
        tracing_subscriber::fmt()
            .json()
            .with_max_level(tracing::Level::DEBUG)
            .with_writer(capture.clone())
            .finish(),
    );

    let confirmed = app.draft(&ana, "one").await;
    assert_eq!(app.read(&ana, "one").await.status, 200);
    let discarded = app.draft(&ana, "two").await;
    app.get(&ana, "/drafts").await;
    let path = format!("/drafts/{discarded}");
    app.get(&ana, &path).await;
    assert_eq!(app.send("DELETE", &path, &ana, None).await.status, 200);
    let body = app.expense(&account);
    app.post(&ana, &confirm(&confirmed), body).await;
    let known = app.read(&ana, "one").await;
    assert_error(&known, 409, "RECEIPT_ALREADY_RECORDED");
    let mut broken = app.receipt(LINE);
    broken["lines"][0]["corners"][0]["x"] = json!(LINE);
    let broken = app.send("POST", "/receipts", &ana, Some(broken)).await;
    assert_error(&broken, 422, "VALIDATION_FAILED");
    assert!(!broken.json().to_string().contains(LINE));
    // The refused reading rolls back in a task of this thread, which psql blocks: until it has, its
    // lock on the table would keep the rename waiting for good.
    let open = "SELECT count(*) FROM pg_stat_activity WHERE state LIKE 'idle in transaction%'";
    while app.postgres.psql(open) != "0" {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    app.postgres
        .psql("ALTER TABLE barras.transaction_drafts RENAME TO hidden");
    let failed = app.read(&ana, LINE).await;
    assert_error(&failed, 503, "CAPITAL_UNAVAILABLE");
    let failed = app.send("GET", "/drafts", &ana, None).await;
    assert_error(&failed, 503, "CAPITAL_UNAVAILABLE");
    drop(logging);

    let logged = String::from_utf8(capture.0.lock().unwrap().clone()).unwrap();
    assert!(logged.contains("request failed"), "{logged}");
    // With its cents: a duration in milliseconds may hold the digits of the whole part.
    for secret in [LINE, MERCHANT, "Saturno", "12500.5", "12.500,5"] {
        assert!(!logged.contains(secret), "{secret}: {logged}");
    }
}
