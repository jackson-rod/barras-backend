//! The route of Home (BAR-22 spec §3.11; BAR-26 plan R1-R4, S6): everything it answers of a
//! person's capital, in the shape the app reads, and what it answers when nothing is held or a
//! port is down.

use barras_capital::domain::asset_class::AssetClass;
use barras_capital::domain::exchange_rate::{Attribution, ExchangeRate, PesosPerUnit};
use barras_capital::testing::SnapshotRow;
use barras_kernel::Currency;
use time::Date;
use time::macros::date;

use super::investments::{created, created_by_another, crypto, savings};
use super::movements::record;
use super::*;

/// The three days the fixture's today, 2026-11-28 in Bogotá, is compared with, the week's aside:
/// no test of these has a snapshot of it.
const YESTERDAY: Date = date!(2026 - 11 - 27);
const A_MONTH_AGO: Date = date!(2026 - 10 - 29);

const SOURCE: Attribution = Attribution {
    source: "Banco de la República",
    text: "Tasa de cambio del Banco de la República",
    link: "https://example.com/trm",
};

async fn read(fixture: &Fixture) -> TestResponse {
    fixture.send("GET", "/api/v1/dashboard", None).await
}

/// The data of the fixture's person's dashboard.
async fn dashboard(fixture: &Fixture) -> Value {
    let response = read(fixture).await;
    assert_eq!(response.status, 200, "{}", response.json());
    response.json()["data"].take()
}

/// A dollar is worth 4,000 pesos on every day a test reads.
fn put_the_dollar(fixture: &Fixture) {
    fixture.fakes.rates.put(ExchangeRate {
        day: date!(2026 - 10 - 01),
        currency: Currency::USD,
        pesos: PesosPerUnit::new("4000".parse().unwrap()).unwrap(),
        attributions: vec![SOURCE],
    });
}

fn put_snapshot(fixture: &Fixture, day: Date, class: AssetClass, currency: Currency, amount: &str) {
    fixture.fakes.snapshots.put(SnapshotRow {
        user: fixture.user,
        day,
        class,
        currency,
        amount: amount.parse().unwrap(),
    });
}

/// Records the movement `body` describes, and answers its id.
async fn recorded(fixture: &Fixture, investment: &str, body: Value) -> String {
    let response = record(fixture, investment, body).await;
    assert_eq!(response.status, 201, "{}", response.json());
    let id = &response.json()["data"]["movement"]["id"];
    id.as_str().unwrap().to_owned()
}

/// A block of a currency in which nothing is held, and nothing was.
fn empty_block(currency: &str) -> Value {
    let change = json!({ "oneDay": null, "sevenDays": null, "thirtyDays": null });
    let class = |class| json!({ "class": class, "value": "0.00", "change": change });
    json!({
        "currency": currency,
        "total": "0.00",
        "change": change,
        "classes": [class("crypto"), class("stocks"), class("bank")],
        "holdings": []
    })
}

#[tokio::test]
async fn a_person_who_holds_nothing_gets_every_figure_at_zero_and_empty_lists() {
    let fixture = Fixture::new();
    put_the_dollar(&fixture);
    created_by_another(&fixture).await;

    let data = dashboard(&fixture).await;

    let none_of = |class| json!({ "class": class, "investments": 0, "accounts": 0 });
    assert_eq!(
        data,
        json!({
            "day": "2026-11-28",
            "currencies": ["COP", "USD"],
            "unconverted": [],
            "figures": [empty_block("COP"), empty_block("USD")],
            "classes": [none_of("crypto"), none_of("stocks"), none_of("bank")],
            "holdings": [],
            "activity": [],
            "sources": [{
                "source": SOURCE.source,
                "text": SOURCE.text,
                "link": SOURCE.link
            }]
        })
    );
}

/// What the person of the next test holds, and the ids they have.
struct Held {
    bitcoin: String,
    account: String,
    deposit: String,
    euros: String,
    bought: String,
    deposited: String,
}

/// 0.5 bitcoin bought at 80 dollars and worth 100 today, an account of 1,500,000 pesos, a deposit
/// of 10,000 pesos, and 12.34 euros, whose rate nobody knows.
async fn hold_something(fixture: &Fixture) -> Held {
    let bitcoin = created(fixture, crypto()).await;
    let buy = json!({
        "kind": "buy", "occurredAt": "2026-11-01T10:00:00-05:00",
        "quantity": "0.5", "unitPrice": "80"
    });
    let bought = recorded(fixture, &bitcoin, buy).await;
    let price = json!({
        "kind": "price_update", "occurredAt": "2026-11-28T09:00:00-05:00", "unitPrice": "100"
    });
    recorded(fixture, &bitcoin, price).await;
    let deposit = created(fixture, savings()).await;
    let deposited = json!({
        "kind": "deposit", "occurredAt": "2026-11-28T10:00:00-05:00", "amount": "10000"
    });
    let deposited = recorded(fixture, &deposit, deposited).await;
    let euros = with(
        with(cash(), "currency", json!("EUR")),
        "balance",
        json!("12.34"),
    );
    Held {
        bitcoin,
        account: fixture.created(bank()).await,
        deposit,
        euros: fixture.created(euros).await,
        bought,
        deposited,
    }
}

/// A day ago, 1,000,000 pesos in the bank and 25 dollars in crypto; a month ago, nothing.
fn put_the_past(fixture: &Fixture) {
    put_snapshot(
        fixture,
        YESTERDAY,
        AssetClass::Bank,
        Currency::COP,
        "1000000.00",
    );
    put_snapshot(
        fixture,
        YESTERDAY,
        AssetClass::Crypto,
        Currency::USD,
        "25.00",
    );
    put_snapshot(
        fixture,
        A_MONTH_AGO,
        AssetClass::Bank,
        Currency::COP,
        "0.00",
    );
}

/// A change a day ago and, from nothing, a month ago, when no percent tells it.
fn change(one_day: &str, percent: Option<&str>, thirty_days: &str) -> Value {
    json!({
        "oneDay": { "amount": one_day, "percent": percent },
        "sevenDays": null,
        "thirtyDays": { "amount": thirty_days, "percent": null }
    })
}

#[tokio::test]
async fn the_figures_come_in_each_currency_with_a_rate_and_with_their_changes() {
    let fixture = Fixture::new();
    put_the_dollar(&fixture);
    put_the_past(&fixture);
    let held = hold_something(&fixture).await;

    let data = dashboard(&fixture).await;

    assert_eq!(data["currencies"], json!(["COP", "USD"]));
    assert_eq!(
        data["unconverted"],
        json!([{ "currency": "EUR", "amount": "12.34" }])
    );
    assert_eq!(
        data["figures"],
        json!([
            {
                "currency": "COP",
                "total": "1710000.00",
                "change": change("610000.00", Some("55.45"), "1710000.00"),
                "classes": [
                    {
                        "class": "crypto",
                        "value": "200000.00",
                        "change": change("100000.00", Some("100.00"), "200000.00")
                    },
                    { "class": "stocks", "value": "0.00", "change": change("0.00", None, "0.00") },
                    {
                        "class": "bank",
                        "value": "1510000.00",
                        "change": change("510000.00", Some("51.00"), "1510000.00")
                    }
                ],
                "holdings": [
                    { "id": held.bitcoin, "value": "200000.00" },
                    { "id": held.account, "value": "1500000.00" },
                    { "id": held.deposit, "value": "10000.00" },
                    { "id": held.euros, "value": null }
                ]
            },
            {
                "currency": "USD",
                "total": "427.50",
                "change": change("152.50", Some("55.45"), "427.50"),
                "classes": [
                    {
                        "class": "crypto",
                        "value": "50.00",
                        "change": change("25.00", Some("100.00"), "50.00")
                    },
                    { "class": "stocks", "value": "0.00", "change": change("0.00", None, "0.00") },
                    {
                        "class": "bank",
                        "value": "377.50",
                        "change": change("127.50", Some("51.00"), "377.50")
                    }
                ],
                "holdings": [
                    { "id": held.bitcoin, "value": "50.00" },
                    { "id": held.account, "value": "375.00" },
                    { "id": held.deposit, "value": "2.50" },
                    { "id": held.euros, "value": null }
                ]
            }
        ])
    );
}

#[tokio::test]
async fn the_holdings_come_by_class_then_value_each_in_its_own_currency() {
    let fixture = Fixture::new();
    put_the_dollar(&fixture);
    let held = hold_something(&fixture).await;

    let data = dashboard(&fixture).await;

    assert_eq!(
        data["classes"],
        json!([
            { "class": "crypto", "investments": 1, "accounts": 0 },
            { "class": "stocks", "investments": 0, "accounts": 0 },
            { "class": "bank", "investments": 1, "accounts": 2 }
        ])
    );
    assert_eq!(
        data["holdings"],
        json!([
            {
                "id": held.bitcoin, "holding": "investment", "name": "Bitcoin", "class": "crypto",
                "institution": "binance", "currency": "USD", "value": "50.00",
                "valuedBy": "entered", "quoteAt": null, "quantity": "0.5",
                "change": { "oneDay": "25.00", "sevenDays": "25.00", "thirtyDays": null }
            },
            {
                "id": held.account, "holding": "account", "name": "Ahorros", "class": "bank",
                "institution": "bancolombia", "currency": "COP", "value": "1500000.00",
                "valuedBy": "entered", "quoteAt": null,
                "quantity": null, "change": null
            },
            {
                "id": held.deposit, "holding": "investment", "name": "CDT", "class": "bank",
                "institution": "bancolombia", "currency": "COP", "value": "10000.00",
                "valuedBy": "entered", "quoteAt": null,
                "quantity": "10000",
                "change": { "oneDay": null, "sevenDays": null, "thirtyDays": null }
            },
            {
                "id": held.euros, "holding": "account", "name": "Billetera", "class": "bank",
                "institution": null, "currency": "EUR", "value": "12.34",
                "valuedBy": "entered", "quoteAt": null, "quantity": null,
                "change": null
            }
        ])
    );
}

#[tokio::test]
async fn the_latest_activity_comes_newest_first_without_the_price_updates() {
    let fixture = Fixture::new();
    let held = hold_something(&fixture).await;

    let data = dashboard(&fixture).await;

    assert_eq!(
        data["activity"],
        json!([
            {
                "item": "movement", "id": held.deposited, "investmentId": held.deposit, "name": "CDT",
                "class": "bank", "kind": "deposit", "occurredAt": "2026-11-28T15:00:00.000Z",
                "currency": "COP", "amount": "10000.00", "quantity": null
            },
            {
                "item": "movement", "id": held.bought, "investmentId": held.bitcoin, "name": "Bitcoin",
                "class": "crypto", "kind": "buy", "occurredAt": "2026-11-01T15:00:00.000Z",
                "currency": "USD", "amount": "40.00", "quantity": "0.5"
            }
        ])
    );
}

#[tokio::test]
async fn the_latest_activity_tells_a_transaction_from_a_movement_and_never_its_note() {
    let fixture = Fixture::new();
    let held = hold_something(&fixture).await;
    let expense = json!({
        "accountId": held.account, "kind": "expense", "amount": "2.5",
        "category": { "code": "groceries" }, "occurredAt": "2026-11-20T12:00:00-05:00",
        "note": "Regalo de cumple"
    });
    let recorded = fixture
        .send("POST", "/api/v1/transactions", Some(expense))
        .await;
    assert_eq!(recorded.status, 201, "{}", recorded.json());

    let data = dashboard(&fixture).await;

    let items: Vec<&Value> = (0..3).map(|n| &data["activity"][n]["item"]).collect();
    assert_eq!(items, ["movement", "transaction", "movement"]);
    assert_eq!(
        data["activity"][1],
        json!({
            "item": "transaction", "id": recorded.json()["data"]["transaction"]["id"],
            "accountId": held.account, "accountName": "Ahorros", "kind": "expense",
            "category": { "code": "groceries", "id": null },
            "occurredAt": "2026-11-20T17:00:00.000Z", "currency": "COP", "amount": "2.50"
        })
    );
    assert!(!data.to_string().contains("Regalo"), "{data}");
}

#[tokio::test]
async fn the_latest_activity_shows_a_transfer_with_both_accounts_and_never_its_note() {
    let fixture = Fixture::new();
    let held = hold_something(&fixture).await;
    let transfer = json!({
        "fromAccountId": held.account, "toAccountId": held.euros, "sent": "9000", "received": "2.5",
        "occurredAt": "2026-11-20T12:00:00-05:00", "note": "Para el viaje"
    });
    let recorded = fixture
        .send("POST", "/api/v1/transfers", Some(transfer))
        .await;
    assert_eq!(recorded.status, 201, "{}", recorded.json());

    let data = dashboard(&fixture).await;

    let items: Vec<&Value> = (0..3).map(|n| &data["activity"][n]["item"]).collect();
    assert_eq!(items, ["movement", "transfer", "movement"]);
    assert_eq!(
        data["activity"][1],
        json!({
            "item": "transfer", "id": recorded.json()["data"]["transfer"]["id"],
            "fromAccountId": held.account, "fromAccountName": "Ahorros",
            "toAccountId": held.euros, "toAccountName": "Billetera",
            "sent": "9000.00", "sentCurrency": "COP",
            "received": "2.50", "receivedCurrency": "EUR",
            "occurredAt": "2026-11-20T17:00:00.000Z"
        })
    );
    assert!(!data.to_string().contains("viaje"), "{data}");
}

// The price of today is recorded first, so that the buy before it is worth what an amount holds.
#[tokio::test]
async fn a_buy_for_more_than_an_amount_holds_answers_its_amount_as_null() {
    let fixture = Fixture::new();
    let bitcoin = created(&fixture, crypto()).await;
    let price = json!({
        "kind": "price_update", "occurredAt": "2026-11-28T09:00:00-05:00", "unitPrice": "0.01"
    });
    recorded(&fixture, &bitcoin, price).await;
    let buy = json!({
        "kind": "buy", "occurredAt": "2026-11-01T10:00:00-05:00",
        "quantity": "100000000000000000", "unitPrice": "10"
    });
    recorded(&fixture, &bitcoin, buy).await;

    let data = dashboard(&fixture).await;

    assert_eq!(data["activity"][0]["amount"], Value::Null);
    assert_eq!(data["activity"][0]["quantity"], "100000000000000000");
    assert_eq!(data["holdings"][0]["value"], "1000000000000000.00");
}

#[tokio::test]
async fn home_answers_unavailable_while_the_store_or_the_rates_are_down() {
    let fixture = Fixture::new();
    for outage in [&fixture.fakes.dashboard.outage, &fixture.fakes.rates.outage] {
        outage.set(true);

        assert_error(&read(&fixture).await, 503, "CAPITAL_UNAVAILABLE");
        outage.set(false);
    }
    assert_eq!(read(&fixture).await.status, 200);
}
