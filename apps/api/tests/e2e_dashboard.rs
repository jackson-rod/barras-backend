//! Home of `barras-api` (BAR-26 plan, task 4), in-process through `TestClient`, on the app of
//! `support`: the route over the read in Postgres, the rates through indicators and the arithmetic
//! of capital, with nothing faked but the clock and the emails.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // integration test crate: every item is test code

mod support;

use std::fs;

use barras_adapter_http::testing::{TestClient, TestRequest};
use barras_adapter_postgres::{DatabaseUrl, migrate, seed};
use barras_api::{Dependencies, build_app};
use barras_testkit::{PostgresContainer, repository_file};
use regex::Regex;
use serde_json::{Value, json};
use time::{OffsetDateTime, UtcOffset};

use support::{ANA, App, BEA, assert_error};

/// The person of `seeds/`.
const DEMO: &str = "demo@barras.test";

/// The day in Bogotá at `now`, as the dashboard writes it.
fn day_of(now: OffsetDateTime) -> String {
    let bogota = UtcOffset::from_hms(-5, 0, 0).unwrap();
    now.to_offset(bogota).date().to_string()
}

/// `schema` with its reference followed and the members of the schemas it is all of put together.
fn resolved(document: &Value, schema: &Value) -> Value {
    if let Some(name) = schema["$ref"].as_str() {
        let pointer = name.strip_prefix('#').unwrap();
        return resolved(document, document.pointer(pointer).unwrap());
    }
    let Some(parts) = schema["allOf"].as_array() else {
        return schema.clone();
    };
    let mut members = serde_json::Map::new();
    for part in parts {
        let part = resolved(document, part);
        members.extend(part["properties"].as_object().unwrap().clone());
    }
    json!({ "properties": members })
}

/// Fails unless `value` is what `schema` of the document describes: every member it requires and
/// no other, `null` only where it says so, and each text in its pattern.
fn assert_fits(document: &Value, schema: &Value, value: &Value, at: &str) {
    let schema = &resolved(document, schema);
    if let Some(options) = schema["oneOf"].as_array() {
        let null = json!({ "type": "null" });
        if !options.contains(&null) {
            // Told apart by `item`, as the activity is.
            let mut options = options.iter().map(|option| resolved(document, option));
            let told = json!([value["item"]]);
            let option = options.find(|option| option["properties"]["item"]["enum"] == told);
            let option = option.unwrap_or_else(|| panic!("{at} is none of its schemas"));
            return assert_fits(document, &option, value, at);
        }
        if value.is_null() {
            return;
        }
        let some = options.iter().find(|option| **option != null).unwrap();
        return assert_fits(document, some, value, at);
    }
    if value.is_null() {
        let types = schema["type"].as_array();
        let nullable = types.is_some_and(|types| types.contains(&json!("null")));
        assert!(nullable, "{at} is null");
        return;
    }
    if let Some(members) = schema["properties"].as_object() {
        let value = value.as_object().unwrap();
        for name in value.keys() {
            assert!(members.contains_key(name), "{at}.{name} is in no schema");
        }
        for (name, schema) in members {
            let member = value.get(name);
            let member = member.unwrap_or_else(|| panic!("{at}.{name} is missing"));
            assert_fits(document, schema, member, &format!("{at}.{name}"));
        }
    }
    if let Some(items) = value.as_array() {
        for (index, item) in items.iter().enumerate() {
            assert_fits(document, &schema["items"], item, &format!("{at}[{index}]"));
        }
    }
    if let Some(pattern) = schema["pattern"].as_str() {
        let text = value.as_str().unwrap();
        assert!(Regex::new(pattern).unwrap().is_match(text), "{at}: {text}");
    }
}

/// A figure and its changes of the three periods, each an amount and a percent.
fn measured(figure: &Value, name: &str) -> Vec<String> {
    let change = &figure["change"];
    let mut texts = vec![figure[name].as_str().unwrap().to_owned()];
    for period in ["oneDay", "sevenDays", "thirtyDays"] {
        let (amount, percent) = (&change[period]["amount"], &change[period]["percent"]);
        texts.push(format!(
            "{} {}%",
            amount.as_str().unwrap(),
            percent.as_str().unwrap()
        ));
    }
    texts
}

// Another person holds an account and an investment with a movement, and none of it shows. No job
// has run, so COP alone has a rate.
#[tokio::test]
async fn a_person_who_holds_nothing_sees_zeros_and_nothing_of_anothers() {
    let app = App::start().await;
    let ana = app.sign_in(ANA).await;
    let account = json!({
        "name": "Ahorros", "kind": "bank", "institution": "nu", "currency": "COP", "balance": "5"
    });
    app.record(&ana, "/accounts", account).await;
    let fund = json!({ "name": "Fondo", "class": "bank", "institution": "nu", "currency": "COP" });
    let fund = app.record(&ana, "/investments", fund).await;
    let path = format!("/investments/{}/movements", fund["id"].as_str().unwrap());
    let deposit =
        json!({ "kind": "deposit", "occurredAt": "2026-03-01T09:30:00-05:00", "amount": "10" });
    app.record(&ana, &path, deposit).await;

    let bea = app.sign_in(BEA).await;
    let data = app.get(&bea, "/dashboard").await;

    let change = json!({ "oneDay": null, "sevenDays": null, "thirtyDays": null });
    let class = |class| json!({ "class": class, "value": "0.00", "change": change });
    let none_of = |class| json!({ "class": class, "investments": 0, "accounts": 0 });
    let nothing = json!({
        "day": day_of(app.now),
        "currencies": ["COP"],
        "unconverted": [],
        "figures": [{
            "currency": "COP",
            "total": "0.00",
            "change": change,
            "classes": [class("crypto"), class("stocks"), class("bank")],
            "holdings": []
        }],
        "classes": [none_of("crypto"), none_of("stocks"), none_of("bank")],
        "holdings": [],
        "activity": [],
        "sources": []
    });
    assert_eq!(data, nothing);
    let hers = app.get(&ana, "/dashboard").await;
    assert_eq!(hers["figures"][0]["total"], "15.00");
}

/// The app on the seeds, at noon in Bogotá of the day after their last snapshot. The seeds follow
/// the day they run on, and a fixed time of the day they end at holds whatever the hour is.
async fn seeded() -> App {
    let postgres = PostgresContainer::start().await;
    let url = DatabaseUrl::parse(postgres.url()).unwrap();
    migrate(&url).await.unwrap();
    seed(&url, &repository_file("seeds")).await.unwrap();
    let noon = postgres.psql(
        "SELECT extract(epoch FROM (max(day) + 1 + time '12:00') AT TIME ZONE 'America/Bogota')::bigint
         FROM barras.capital_snapshots",
    );
    let noon = OffsetDateTime::from_unix_timestamp(noon.parse().unwrap()).unwrap();
    App::start_on(postgres, noon).await
}

// The figures were computed apart from this code, with exact fractions, from the rows of the seeds
// (BAR-26 plan S11).
#[tokio::test]
async fn the_seeded_person_sees_their_capital_in_every_currency_with_its_changes() {
    let app = seeded().await;
    let token = app.sign_in(DEMO).await;

    let data = app.get(&token, "/dashboard").await;

    assert_eq!(data["day"], json!(day_of(app.now)));
    assert_eq!(data["currencies"], json!(["COP", "USD", "EUR", "VES"]));
    let figures = data["figures"].as_array().unwrap();
    let totals: Vec<_> = figures
        .iter()
        .map(|figure| measured(figure, "total"))
        .collect();
    let expected = [
        [
            "12146688.80",
            "36161.01 0.30%",
            "274772.48 2.31%",
            "1178909.53 10.75%",
        ],
        ["3513.37", "10.46 0.30%", "66.62 1.93%", "282.73 8.75%"],
        ["3278.82", "9.76 0.30%", "64.81 2.02%", "275.92 9.19%"],
        [
            "3292453.88",
            "9801.72 0.30%",
            "136079.50 4.31%",
            "575808.50 21.20%",
        ],
    ];
    assert_eq!(totals, expected);
    let pesos = figures[0]["classes"].as_array().unwrap();
    let classes: Vec<_> = pesos.iter().map(|class| measured(class, "value")).collect();
    let expected = [
        [
            "1828520.82",
            "10717.57 0.59%",
            "81565.73 4.67%",
            "348704.78 23.56%",
        ],
        [
            "819050.00",
            "122550.00 17.60%",
            "112050.00 15.85%",
            "71800.00 9.61%",
        ],
        [
            "9499117.98",
            "-97106.56 -1.01%",
            "81156.75 0.86%",
            "758404.75 8.68%",
        ],
    ];
    assert_eq!(classes, expected);

    let document = fs::read_to_string(repository_file("openapi.json")).unwrap();
    let document: Value = serde_json::from_str(&document).unwrap();
    let schema = json!({ "$ref": "#/components/schemas/Dashboard" });
    assert_fits(&document, &schema, &data, "data");
}

#[tokio::test]
async fn the_seeded_person_sees_what_they_hold_and_their_latest_activity() {
    let app = seeded().await;
    let token = app.sign_in(DEMO).await;

    let data = app.get(&token, "/dashboard").await;

    let held: Vec<Value> = data["holdings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|held| {
            json!([
                held["name"],
                held["class"],
                held["value"],
                held["quantity"],
                held["valuedBy"]
            ])
        })
        .collect();
    assert_eq!(
        json!(held),
        json!([
            ["BTC", "crypto", "528.89", "0.006", "market"],
            ["Ecopetrol", "stocks", "694750.00", "350", "entered"],
            ["ISA", "stocks", "124300.00", "5", "entered"],
            ["Trading", "bank", "1200.50", null, "entered"],
            ["Savings", "bank", "3250000.00", null, "entered"],
            [
                "CDT Bancolombia",
                "bank",
                "2042953.34",
                "2042953.34",
                "entered"
            ],
            ["Wallet", "bank", "180000.00", null, "entered"],
            ["Credit card", "bank", "-124300.00", null, "entered"]
        ])
    );
    let activity: Vec<Value> = data["activity"]
        .as_array()
        .unwrap()
        .iter()
        .map(|done| match done["item"].as_str().unwrap() {
            "movement" => json!([done["name"], done["kind"], done["amount"], done["quantity"]]),
            "transfer" => json!([
                done["fromAccountName"],
                done["toAccountName"],
                done["sent"],
                done["received"]
            ]),
            _ => json!([
                done["accountName"],
                done["kind"],
                done["amount"],
                done["category"]["code"]
            ]),
        })
        .collect();
    // All but the movements of the first seeds follow the day the seeds run on.
    assert_eq!(
        json!(activity),
        json!([
            ["ISA", "buy", "124300.00", "5"],
            ["Savings", "Credit card", "200000.00", "200000.00"],
            ["Credit card", "expense", "189900.00", "leisure"],
            ["Wallet", "expense", "92000.00", null],
            ["Savings", "expense", "642750.50", "groceries"],
            ["Savings", "expense", "1800000.00", "housing"],
            ["Savings", "income", "4500000.00", "salary"],
            ["Wallet", "expense", "85000.00", null],
            ["Savings", "expense", "1650000.00", "debt"],
            ["Savings", "expense", "1800000.00", "housing"]
        ])
    );
    let sources: Vec<&Value> = data["sources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|owed| &owed["source"])
        .collect();
    assert_eq!(
        sources,
        [
            "Superintendencia Financiera de Colombia",
            "ExchangeRate-API",
            "Bitstamp"
        ]
    );
}

/// The listed Bitcoin, priced in USD, as the migrations list it.
const BTC_USD: &str = "01a295e5-e000-7000-8000-0000000a0001";

// Bitcoin is quoted at 120 dollars, closed yesterday at 100 and 30 days ago at 60, and traded in no
// hour of the 7th day back, when the person's own price was 80.
#[tokio::test]
async fn a_linked_investment_counts_at_its_market_price_and_moves_from_the_day_s_close() {
    let postgres = PostgresContainer::start().await;
    migrate(&DatabaseUrl::parse(postgres.url()).unwrap())
        .await
        .unwrap();
    let now = OffsetDateTime::now_utc();
    let day = day_of(now);
    postgres.psql(&format!(
        "INSERT INTO barras.quotes_latest
         VALUES ('{BTC_USD}', 120, 0, 1, 1, 1, 1, '{day} 00:00-05');
         INSERT INTO barras.market_bars
         SELECT '{BTC_USD}', '1h', '{day} 00:00-05'::timestamptz + since, 1, 1000, 1, close, 1
         FROM (VALUES (interval '0', 999), ('-1 hour', 100), ('-2 hours', 998),
                      ('-29 days -1 hour', 60)) AS bar (since, close);
         INSERT INTO barras.fx_rates (currency, valid_on, cop_per_unit, source, fetched_at)
         VALUES ('USD', '{day}', 4000, 'datos_gov_co', now())"
    ));
    let app = App::start_on(postgres, now).await;
    let token = app.sign_in(ANA).await;
    let bitcoin = json!({
        "name": "Bitcoin", "class": "crypto", "institution": "binance", "currency": "USD",
        "instrumentId": BTC_USD
    });
    let opened = app.record(&token, "/investments", bitcoin).await;
    let path = format!("/investments/{}/movements", opened["id"].as_str().unwrap());
    let buy = json!({
        "kind": "buy", "occurredAt": "2026-03-01T09:30:00-05:00", "quantity": "0.5",
        "unitPrice": "80"
    });
    app.record(&token, &path, buy).await;
    let account = json!({
        "name": "Ahorros", "kind": "bank", "institution": "nu", "currency": "COP", "balance": "5"
    });
    app.record(&token, "/accounts", account).await;

    let data = app.get(&token, "/dashboard").await;

    let [bitcoin, account] = [0, 1].map(|index| &data["holdings"][index]);
    assert_eq!(bitcoin["value"], "60.00");
    assert_eq!(bitcoin["valuedBy"], "market");
    assert_eq!(bitcoin["quoteAt"], format!("{day}T05:00:00.000Z"));
    assert_eq!(
        bitcoin["change"],
        json!({ "oneDay": "20.00", "sevenDays": "50.00", "thirtyDays": "100.00" })
    );
    assert_eq!(account["valuedBy"], "entered");
    let sources: Vec<_> = data["sources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|owed| &owed["source"])
        .collect();
    assert_eq!(
        sources,
        ["Superintendencia Financiera de Colombia", "Bitstamp"]
    );
    assert_eq!(account["quoteAt"], Value::Null);
    let totals: Vec<_> = data["figures"]
        .as_array()
        .unwrap()
        .iter()
        .map(|figure| json!([figure["currency"], figure["total"]]))
        .collect();
    assert_eq!(
        json!(totals),
        json!([["COP", "240005.00"], ["USD", "60.00"]])
    );

    let document = fs::read_to_string(repository_file("openapi.json")).unwrap();
    let document: Value = serde_json::from_str(&document).unwrap();
    let schema = json!({ "$ref": "#/components/schemas/Dashboard" });
    assert_fits(&document, &schema, &data, "data");
}

#[tokio::test]
async fn home_asks_for_an_accepted_token() {
    let dependencies = Dependencies::offline().unwrap();
    let client = TestClient::new(build_app(dependencies).unwrap().http());

    let response = client
        .send(TestRequest::new("GET", "/api/v1/dashboard"))
        .await;

    assert_error(&response, 401, "UNAUTHENTICATED");
}
