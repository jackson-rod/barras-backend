//! The routes of what Barras read and a person has not confirmed (BAR-43 spec §3.9, §3.14; BAR-49
//! plan), in-process through `TestClient`, on the app of `support`, with a Postgres and a Valkey
//! container of each test's own: a draft counts nowhere until it is confirmed, once; what is refused
//! leaves it open; another person's is found by no route; and nothing of what was read is in any log.
//!
//! No route makes a draft yet, so a test keeps each through the use case and the store of the binary.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration test crate: every item is test code

mod support;

use std::io;
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex};

use barras_adapter_crypto::testing::TestKeys;
use barras_adapter_crypto::{DraftFingerprints, HmacKey};
use barras_adapter_postgres::{CapitalDraftRepository, DatabaseUrl, Pools};
use barras_capital::application::{KeepReading, KeepReadingInput};
use barras_capital::domain::amount::Amount;
use barras_capital::domain::claim::Made;
use barras_capital::domain::draft::{DraftSource, ReadKind, ReadParts};
use barras_capital::domain::errors::CapitalError;
use barras_capital::domain::merchant::Merchant;
use barras_capital::domain::transaction_kind::TransactionKind;
use barras_kernel::{AppError, Currency, FixedClock, UserId};
use barras_testkit::PostgresContainer;
use serde_json::{Value, json};
use time::format_description::well_known::Rfc3339;
use time::macros::datetime;
use time::{Duration, OffsetDateTime};
use tracing_subscriber::fmt::MakeWriter;

use support::{ANA, App, BEA, assert_error};

const MERCHANT: &str = "Droguería San Jorge";

/// What makes the drafts, on the app's own database.
struct Reader {
    keep: KeepReading,
    now: OffsetDateTime,
}

impl Reader {
    fn on(app: &App) -> Self {
        let url = DatabaseUrl::parse(app.postgres.url()).unwrap();
        let pools = Pools::new("barras-api", &url, &url, NonZeroU32::new(2).unwrap());
        let key = HmacKey::parse(&TestKeys::generate().draft_key).unwrap();
        Self {
            keep: KeepReading {
                drafts: Arc::new(CapitalDraftRepository::new(&pools)),
                fingerprints: Arc::new(DraftFingerprints::new(key)),
                clock: Arc::new(FixedClock::new(app.now)),
            },
            now: app.now,
        }
    }

    /// Reads the receipt `text` of an expense of 12,500.50 pesos made an hour ago: the draft's id,
    /// and whether it is a new reading.
    async fn read(&self, user: UserId, text: &str) -> Result<(String, bool), CapitalError> {
        let input = KeepReadingInput {
            user,
            source: DraftSource::Receipt,
            text: vec![MERCHANT.to_owned(), text.to_owned()],
            account: None,
            parts: Some(ReadParts {
                kind: Some(ReadKind::Kind(TransactionKind::Expense)),
                amount: Some(Amount::new("12500.50".parse().unwrap()).unwrap()),
                currency: Some(Currency::COP),
                occurred_at: Some(self.now - Duration::HOUR),
                merchant: Some(Merchant::parse(MERCHANT).unwrap()),
            }),
        };
        let made = self.keep.execute(input).await?;
        let is_new = matches!(made, Made::First(_));
        Ok((made.into_record().id.to_string(), is_new))
    }

    async fn draft(&self, user: UserId, text: &str) -> String {
        self.read(user, text).await.unwrap().0
    }
}

impl App {
    /// Signs in: the token and the person's id.
    async fn person(&self, email: &str) -> (String, UserId) {
        let token = self.sign_in(email).await;
        let id = format!("SELECT id FROM barras.users WHERE email = '{email}'");
        (token, UserId::parse(&self.postgres.psql(&id)).unwrap())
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

fn confirm(draft: &str) -> String {
    format!("/drafts/{draft}/confirm")
}

#[tokio::test]
async fn a_draft_changes_no_figure_until_it_is_confirmed_and_then_counts_once() {
    let postgres = PostgresContainer::start().await;
    let app = App::start_on(postgres, datetime!(2026-01-15 17:00 UTC)).await;
    let (ana, user) = app.person(ANA).await;
    let account = app.account(&ana).await;
    let budget = json!({
        "category": { "code": "groceries" }, "period": "month", "limit": "50000",
        "currency": "COP"
    });
    app.post(&ana, "/budgets", budget).await;
    let before = app.figures(&ana).await;
    let reader = Reader::on(&app);

    let draft = reader.draft(user, "one").await;
    let discarded = reader.draft(user, "two").await;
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
    let known = reader.read(user, "one").await.unwrap_err();
    assert_eq!(known.code(), CapitalError::RECEIPT_ALREADY_RECORDED);
    // Another receipt of the same purchase says which transaction it may be.
    let twin = reader.draft(user, "three").await;
    let twin = app.get(&ana, &format!("/drafts/{twin}")).await;
    assert_eq!(twin["possibleDuplicate"], first["transaction"]);
    let transaction = first["transaction"]["id"].as_str().unwrap();
    let path = format!("/transactions/{transaction}");
    assert_eq!(app.send("DELETE", &path, &ana, None).await.status, 200);
    assert_eq!(reader.read(user, "one").await.unwrap(), (draft, true));
}

#[tokio::test]
async fn another_person_s_draft_is_found_by_no_route() {
    let app = App::start().await;
    let (_, ana) = app.person(ANA).await;
    let (bea, _) = app.person(BEA).await;
    let account = app.account(&bea).await;
    let draft = Reader::on(&app).draft(ana, "one").await;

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
    let (ana, user) = app.person(ANA).await;
    let account = app.account(&ana).await;
    let reader = Reader::on(&app);
    let capture = Capture::default();
    // The default of this thread alone, where the test's runtime runs every task.
    let logging = tracing::subscriber::set_default(
        tracing_subscriber::fmt()
            .json()
            .with_max_level(tracing::Level::DEBUG)
            .with_writer(capture.clone())
            .finish(),
    );

    let confirmed = reader.draft(user, "one").await;
    reader.draft(user, "one").await;
    let discarded = reader.draft(user, "two").await;
    app.get(&ana, "/drafts").await;
    let path = format!("/drafts/{discarded}");
    app.get(&ana, &path).await;
    assert_eq!(app.send("DELETE", &path, &ana, None).await.status, 200);
    let body = app.expense(&account);
    app.post(&ana, &confirm(&confirmed), body).await;
    reader.read(user, "one").await.unwrap_err();
    // The refused reading rolls back in a task of this thread, which psql blocks: until it has, its
    // lock on the table would keep the rename waiting for good.
    let open = "SELECT count(*) FROM pg_stat_activity WHERE state LIKE 'idle in transaction%'";
    while app.postgres.psql(open) != "0" {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    app.postgres
        .psql("ALTER TABLE barras.transaction_drafts RENAME TO hidden");
    reader.read(user, "three").await.unwrap_err();
    let failed = app.send("GET", "/drafts", &ana, None).await;
    assert_error(&failed, 503, "CAPITAL_UNAVAILABLE");
    drop(logging);

    let logged = String::from_utf8(capture.0.lock().unwrap().clone()).unwrap();
    assert!(logged.contains("request failed"), "{logged}");
    for secret in [MERCHANT, "San Jorge", "12500"] {
        assert!(!logged.contains(secret), "{secret}: {logged}");
    }
}
