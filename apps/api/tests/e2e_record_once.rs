//! A request the app sends again because it lost the answer (BAR-43 spec §3.16; ADR-0056), in-process
//! through `TestClient`, on the app of `support`, with a Postgres and a Valkey container of each
//! test's own: the record made once, whether the tries follow each other or meet; the answer of a
//! repeat; and that of an id which holds another record or a deleted one.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration test crate: every item is test code

mod support;

use barras_testkit::PostgresContainer;
use serde_json::{Value, json};
use time::Duration;
use time::format_description::well_known::Rfc3339;
use time::macros::datetime;

use support::{ANA, App, BEA, assert_error};

/// The listed Ethereum, priced in dollars, as the migrations list it.
const ETH_USD: &str = "01a295e5-e000-7000-8000-0000000a0003";

/// A request that makes a record, and what tells it apart.
struct Kind {
    path: String,
    /// The body with its id.
    body: Value,
    /// A field of the body and another value it may hold.
    other: (&'static str, Value),
}

/// What a person holds: two accounts of 1,000 pesos each and an investment of nothing.
struct Money {
    token: String,
    from: String,
    to: String,
    coins: String,
}

impl App {
    /// The app at noon of 15 January 2026 in Bogotá.
    async fn in_january() -> Self {
        let postgres = PostgresContainer::start().await;
        Self::start_on(postgres, datetime!(2026-01-15 17:00 UTC)).await
    }

    async fn money(&self, email: &str) -> Money {
        let token = self.sign_in(email).await;
        let account = json!({
            "name": "Billetera", "kind": "cash", "currency": "COP", "balance": "1000"
        });
        let investment = json!({
            "name": "Bitcoin", "class": "crypto", "institution": "binance", "currency": "COP"
        });
        let made = async |path, body| {
            let made = self.record(&token, path, body).await;
            made["id"].as_str().unwrap().to_owned()
        };
        Money {
            from: made("/accounts", account.clone()).await,
            to: made("/accounts", account).await,
            coins: made("/investments", investment).await,
            token,
        }
    }

    /// Every kind of record, as `money`'s person sends it.
    fn kinds(&self, money: &Money) -> Vec<Kind> {
        let account = json!({
            "name": "Ahorros", "kind": "bank", "institution": "nu", "currency": "COP",
            "balance": "50"
        });
        let investment = json!({
            "name": "Ethereum", "class": "crypto", "institution": "binance", "currency": "USD",
            "instrumentId": ETH_USD
        });
        let mut kinds = self.moves(money);
        kinds.extend([
            Kind {
                path: "/accounts".to_owned(),
                body: self.identified(account),
                other: ("balance", json!("51")),
            },
            Kind {
                path: "/investments".to_owned(),
                body: self.identified(investment),
                other: ("instrumentId", Value::Null),
            },
        ]);
        kinds
    }

    /// The kinds a person may delete, which move money.
    fn moves(&self, money: &Money) -> Vec<Kind> {
        // A second ahead of the server's clock, as a phone's may be: it is stored cut to the clock.
        let ahead = (self.now + Duration::seconds(1)).format(&Rfc3339).unwrap();
        let expense = json!({
            "accountId": money.from, "kind": "expense", "amount": "30",
            "category": { "code": "dining" }, "occurredAt": ahead, "note": "Almuerzo"
        });
        let transfer = json!({
            "fromAccountId": money.from, "toAccountId": money.to, "sent": "30",
            "occurredAt": ahead
        });
        let buy = json!({
            "kind": "buy", "quantity": "1", "unitPrice": "30", "occurredAt": ahead,
            "account": { "id": money.from }
        });
        vec![
            Kind {
                path: "/transactions".to_owned(),
                body: self.identified(expense),
                other: ("amount", json!("31")),
            },
            Kind {
                path: "/transfers".to_owned(),
                body: self.identified(transfer),
                other: ("sent", json!("31")),
            },
            Kind {
                path: format!("/investments/{}/movements", money.coins),
                body: self.identified(buy),
                other: ("unitPrice", json!("31")),
            },
        ]
    }

    /// Everything the person has: every balance and every list.
    async fn everything(&self, money: &Money) -> Vec<Value> {
        let movements = format!("/investments/{}/movements", money.coins);
        let lists = ["/accounts", "/transactions", "/transfers", "/investments"];
        let mut all = Vec::new();
        for path in lists.into_iter().chain([movements.as_str()]) {
            all.push(self.get(&money.token, path).await);
        }
        all
    }
}

fn with(mut body: Value, field: &str, value: Value) -> Value {
    body[field] = value;
    body
}

#[tokio::test]
async fn a_body_sent_twice_makes_one_record_and_its_id_makes_no_other() {
    let app = App::in_january().await;
    let ana = app.money(ANA).await;
    let bea = app.money(BEA).await;
    let kinds = app.kinds(&ana);

    for Kind { path, body, other } in &kinds {
        let first = app.post(&ana.token, path, body.clone()).await;
        let after = app.everything(&ana).await;

        let repeat = app.send("POST", path, &ana.token, Some(body.clone())).await;
        assert_eq!(repeat.status, 200, "{path}: {}", repeat.json());
        assert_eq!(repeat.json()["data"], first, "{path}");
        let taken = with(body.clone(), other.0, other.1.clone());
        let taken = app.send("POST", path, &ana.token, Some(taken)).await;
        assert_error(&taken, 409, "RECORD_ID_TAKEN");
        // Another person's id answers the same words, whatever the kind they send it with.
        for theirs in app.kinds(&bea) {
            let stolen = with(theirs.body, "id", body["id"].clone());
            let stolen = app.send("POST", &theirs.path, &bea.token, Some(stolen));
            assert_eq!(stolen.await.json(), taken.json(), "{path} {}", theirs.path);
        }

        assert_eq!(app.everything(&ana).await, after, "{path}");
    }
}

#[tokio::test]
async fn a_body_sent_twice_at_once_makes_one_record() {
    let app = App::in_january().await;
    let ana = app.money(ANA).await;

    for Kind { path, body, .. } in &app.kinds(&ana) {
        let send = || app.send("POST", path, &ana.token, Some(body.clone()));
        let (one, two) = tokio::join!(send(), send());

        let mut statuses = [one.status, two.status];
        statuses.sort_unstable();
        assert_eq!(statuses, [200, 201], "{path}");
        assert_eq!(one.json()["data"], two.json()["data"], "{path}");
    }
}

#[tokio::test]
async fn a_repeat_of_a_deleted_record_makes_nothing() {
    let app = App::in_january().await;
    let ana = app.money(ANA).await;
    let before = app.everything(&ana).await;

    for Kind { path, body, other } in &app.moves(&ana) {
        app.post(&ana.token, path, body.clone()).await;
        let one = format!("{path}/{}", body["id"].as_str().unwrap());
        let deleted = app.send("DELETE", &one, &ana.token, None).await;
        assert_eq!(deleted.status, 200, "{path}: {}", deleted.json());

        let changed = with(body.clone(), other.0, other.1.clone());
        for body in [body.clone(), changed] {
            let again = app.send("POST", path, &ana.token, Some(body)).await;
            assert_error(&again, 409, "RECORD_DELETED");
        }
        assert_eq!(app.everything(&ana).await, before, "{path}");
    }
}
