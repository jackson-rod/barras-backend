//! Everyone's capital at the end of a day in Postgres, against a real one in a container of each
//! test's own: the sums of each person by class and currency, archived holdings left out; a day
//! written once per person, whatever they open after it; the people walked a thousand at a time;
//! a person whose sum fits no amount left out whole, alone; a linked investment at the day's close,
//! to the cent that capital's own arithmetic gives; the CHECKs and the references of the
//! table; the rows gone with their person; a person below zero, and their Home on the days after;
//! and a failure the one code of an outage.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

use std::num::NonZeroU32;
use std::sync::Arc;

use barras_adapter_postgres::{
    CapitalDashboardRepository, CapitalSnapshotRepository, DatabaseUrl, Pools, migrate,
};
use barras_capital::application::{GetDashboard, RecordSnapshots};
use barras_capital::domain::asset_class::AssetClass;
use barras_capital::domain::holding;
use barras_capital::domain::quantity::{HeldQuantity, UnitPrice};
use barras_capital::domain::valuation::InstrumentClose;
use barras_capital::ports::{SnapshotBatch, SnapshotStore};
use barras_capital::testing::Fakes;
use barras_kernel::fixed_code::FixedCode;
use barras_kernel::{AppError, FixedClock, InstrumentId, UserId};
use barras_testkit::{PostgresContainer, closed_port};
use rust_decimal::Decimal;
use sqlx::{Connection, PgConnection};
use time::macros::{date, datetime};
use time::{Date, Duration};
use uuid::Uuid;

const DAY: Date = date!(2026 - 12 - 18);

/// A row of `barras.capital_snapshots` less its day: the person, the class, the currency and the
/// amount.
type Row = (UserId, String, String, Decimal);

struct Stored {
    container: PostgresContainer,
    snapshots: CapitalSnapshotRepository,
    dashboard: CapitalDashboardRepository,
}

impl Stored {
    async fn start() -> Self {
        let container = PostgresContainer::start().await;
        let url = DatabaseUrl::parse(container.url()).unwrap();
        migrate(&url).await.unwrap();
        let pools = Pools::new("barras-ingest", &url, &url, NonZeroU32::new(2).unwrap());
        Self {
            snapshots: CapitalSnapshotRepository::new(&pools),
            dashboard: CapitalDashboardRepository::new(&pools),
            container,
        }
    }

    async fn connect(&self) -> PgConnection {
        PgConnection::connect(self.container.url()).await.unwrap()
    }

    /// The people numbered `1` to `count`, in the order of their ids. They are stored the last
    /// first, so that a walk in the table's order is not one by id.
    async fn people(&self, count: i32) -> Vec<UserId> {
        let ids: Vec<Uuid> = sqlx::query_scalar(
            "INSERT INTO barras.users (id, email, role, created_at) \
             SELECT ('01900000-0000-7000-8000-' || lpad(n::text, 12, '0'))::uuid, \
                    'person' || n || '@example.com', 'trader', now() \
             FROM generate_series($1, 1, -1) AS n \
             RETURNING id",
        )
        .bind(count)
        .fetch_all(&mut self.connect().await)
        .await
        .unwrap();
        let mut people: Vec<UserId> = ids.into_iter().map(UserId::from_uuid).collect();
        people.sort();
        people
    }

    /// A bank account that holds `balance`, for each of `people`.
    async fn account(&self, people: &[UserId], currency: &str, balance: &str) {
        let people: Vec<Uuid> = people.iter().map(UserId::as_uuid).collect();
        sqlx::query(
            "INSERT INTO barras.accounts \
                 (id, user_id, name, kind, institution, currency, balance, created_at, updated_at) \
             SELECT uuidv7(), person, 'Ahorros', 'bank', 'nu', $2, $3::numeric, now(), now() \
             FROM unnest($1) AS person",
        )
        .bind(people)
        .bind(currency)
        .bind(balance)
        .execute(&mut self.connect().await)
        .await
        .unwrap();
    }

    /// An investment of `person` worth `value`, with no movement: the statement reads the value
    /// alone.
    async fn investment(&self, person: UserId, class: AssetClass, currency: &str, value: &str) {
        sqlx::query(
            "INSERT INTO barras.investments \
                 (id, user_id, name, class, institution, currency, quantity, value, \
                  created_at, updated_at) \
             VALUES (uuidv7(), $1, 'Inversión', $2, 'other', $3, 0, $4::numeric, now(), now())",
        )
        .bind(person.as_uuid())
        .bind(class.code())
        .bind(currency)
        .bind(value)
        .execute(&mut self.connect().await)
        .await
        .unwrap();
    }

    /// Crypto of `person` that follows the instrument, `quantity` of it, its stored value 7.
    async fn linked(&self, person: UserId, instrument: InstrumentId, quantity: &str) {
        sqlx::query(
            "INSERT INTO barras.investments \
                 (id, user_id, name, class, institution, currency, instrument_id, quantity, \
                  last_price, value, created_at, updated_at) \
             VALUES (uuidv7(), $1, 'Cripto', 'crypto', 'other', 'USD', $2, $3::numeric, 1, 7, \
                     now(), now())",
        )
        .bind(person.as_uuid())
        .bind(instrument.as_uuid())
        .bind(quantity)
        .execute(&mut self.connect().await)
        .await
        .unwrap();
    }

    /// Archives everything `person` holds, its figures left as they are.
    async fn archive_all(&self, person: UserId) {
        for table in ["accounts", "investments"] {
            let archive =
                format!("UPDATE barras.{table} SET archived_at = now() WHERE user_id = $1");
            sqlx::query(sqlx::AssertSqlSafe(archive))
                .bind(person.as_uuid())
                .execute(&mut self.connect().await)
                .await
                .unwrap();
        }
    }

    /// The batch after `after`, for `DAY`.
    async fn record(&self, after: Option<UserId>) -> SnapshotBatch {
        self.snapshots.record(DAY, &[], after).await.unwrap()
    }

    /// The rows of `day`, in the order of the key.
    async fn rows(&self, day: Date) -> Vec<Row> {
        let rows: Vec<(Uuid, String, String, Decimal)> = sqlx::query_as(
            "SELECT user_id, class, currency, amount FROM barras.capital_snapshots \
             WHERE day = $1 ORDER BY user_id, class, currency",
        )
        .bind(day)
        .fetch_all(&mut self.connect().await)
        .await
        .unwrap();
        rows.into_iter()
            .map(|(person, class, currency, amount)| {
                (UserId::from_uuid(person), class, currency, amount)
            })
            .collect()
    }

    /// Writes a snapshot of `person` that skips the repository; answers the SQLSTATE and the
    /// constraint of its refusal, or `None` when it passed.
    async fn insert(&self, person: UserId, columns: Columns) -> Option<(String, String)> {
        let written = sqlx::query(
            "INSERT INTO barras.capital_snapshots (user_id, day, class, currency, amount) \
             VALUES ($1, $2::date, $3, $4, $5::numeric)",
        )
        .bind(person.as_uuid())
        .bind(columns.day)
        .bind(columns.class)
        .bind(columns.currency)
        .bind(columns.amount)
        .execute(&mut self.connect().await)
        .await;
        let refused = written.err()?;
        let refusal = refused.as_database_error().unwrap();
        Some((
            refusal.code().unwrap().into_owned(),
            refusal.constraint().unwrap().to_owned(),
        ))
    }
}

/// A snapshot's columns, as the text a write that skips the repository gives them.
#[derive(Debug, Clone, Copy)]
struct Columns {
    day: &'static str,
    class: &'static str,
    currency: &'static str,
    amount: &'static str,
}

const COLUMNS: Columns = Columns {
    day: "2026-12-18",
    class: "bank",
    currency: "COP",
    amount: "0",
};

fn row(person: UserId, class: AssetClass, currency: &str, amount: &str) -> Row {
    (
        person,
        class.code().to_owned(),
        currency.to_owned(),
        amount.parse().unwrap(),
    )
}

fn batch(last: Option<UserId>, rows: u64, left_out: u64) -> SnapshotBatch {
    SnapshotBatch {
        last,
        rows,
        left_out,
    }
}

#[tokio::test]
async fn a_person_has_a_row_per_class_and_currency_with_their_accounts_in_bank() {
    let stored = Stored::start().await;
    let [saver, trader, idle] = stored.people(3).await[..] else {
        panic!("three people");
    };
    stored.account(&[saver], "COP", "1000.10").await;
    stored.account(&[saver], "COP", "0.95").await;
    stored.account(&[saver], "USD", "20").await;
    stored
        .investment(saver, AssetClass::Bank, "COP", "500")
        .await;
    stored
        .investment(trader, AssetClass::Crypto, "USD", "528.89")
        .await;
    stored
        .investment(trader, AssetClass::Crypto, "USD", "0.11")
        .await;
    stored
        .investment(trader, AssetClass::Stocks, "COP", "0")
        .await;

    let recorded = stored.record(None).await;

    assert_eq!(recorded, batch(Some(idle), 4, 0));
    assert_eq!(
        stored.rows(DAY).await,
        [
            row(saver, AssetClass::Bank, "COP", "1501.05"),
            row(saver, AssetClass::Bank, "USD", "20.00"),
            row(trader, AssetClass::Crypto, "USD", "529.00"),
            row(trader, AssetClass::Stocks, "COP", "0.00"),
        ]
    );
}

#[tokio::test]
async fn what_is_archived_is_left_out_whatever_it_holds() {
    let stored = Stored::start().await;
    let [gone, kept] = stored.people(2).await[..] else {
        panic!("two people");
    };
    for person in [gone, kept] {
        stored.account(&[person], "COP", "7").await;
        stored
            .investment(person, AssetClass::Crypto, "COP", "9")
            .await;
        stored.archive_all(person).await;
    }
    stored.account(&[kept], "COP", "1").await;

    let recorded = stored.record(None).await;

    assert_eq!(recorded, batch(Some(kept), 1, 0));
    let rows = stored.rows(DAY).await;
    assert_eq!(rows, [row(kept, AssetClass::Bank, "COP", "1")]);
}

#[tokio::test]
async fn a_day_is_written_once_per_person_and_each_day_on_its_own() {
    let stored = Stored::start().await;
    let people = stored.people(2).await;
    stored.account(&people[..1], "COP", "100").await;
    stored.record(None).await;
    let first = [row(people[0], AssetClass::Bank, "COP", "100")];

    // The first opens another class, and the second their first one, after the day was written.
    stored
        .investment(people[0], AssetClass::Crypto, "USD", "5")
        .await;
    stored.account(&people[1..], "COP", "30").await;
    let again = stored.record(None).await;

    assert_eq!(again, batch(Some(people[1]), 1, 0));
    let late = row(people[1], AssetClass::Bank, "COP", "30");
    assert_eq!(stored.rows(DAY).await, [first[0].clone(), late.clone()]);

    let next = DAY.next_day().unwrap();
    let recorded = stored.snapshots.record(next, &[], None).await.unwrap();

    assert_eq!(recorded.rows, 3);
    let crypto = row(people[0], AssetClass::Crypto, "USD", "5");
    assert_eq!(
        stored.rows(next).await,
        [first[0].clone(), crypto, late.clone()]
    );
    assert_eq!(stored.rows(DAY).await, [first[0].clone(), late]);
}

#[tokio::test]
async fn the_people_are_walked_a_thousand_at_a_time_by_id() {
    let stored = Stored::start().await;
    let people = stored.people(1_001).await;
    stored.account(&people, "COP", "2.50").await;

    let first = stored.record(None).await;
    let second = stored.record(first.last).await;
    let third = stored.record(second.last).await;

    assert_eq!(first, batch(Some(people[999]), 1_000, 0));
    assert_eq!(second, batch(Some(people[1_000]), 1, 0));
    assert_eq!(third, batch(None, 0, 0));
    let all: Vec<Row> = people
        .iter()
        .map(|person| row(*person, AssetClass::Bank, "COP", "2.50"))
        .collect();
    assert_eq!(stored.rows(DAY).await, all);
}

#[tokio::test]
async fn a_person_whose_sum_fits_no_amount_is_left_out_of_every_class_and_the_others_are_written() {
    const MOST: &str = "999999999999999999.99";
    let stored = Stored::start().await;
    let [rich, a_cent_past, at_the_edge, other] = stored.people(4).await[..] else {
        panic!("four people");
    };
    stored.account(&[rich], "COP", MOST).await;
    stored.account(&[rich], "COP", MOST).await;
    stored
        .investment(rich, AssetClass::Crypto, "USD", "5")
        .await;
    // 10^18 to the cent, the first sum that fits no amount.
    stored.account(&[a_cent_past], "COP", MOST).await;
    stored.account(&[a_cent_past], "COP", "0.01").await;
    stored.account(&[at_the_edge], "COP", MOST).await;
    stored
        .investment(at_the_edge, AssetClass::Stocks, "COP", MOST)
        .await;
    stored.account(&[other], "COP", "1").await;

    let recorded = stored.record(None).await;

    assert_eq!(recorded, batch(Some(other), 3, 2));
    assert_eq!(
        stored.rows(DAY).await,
        [
            row(at_the_edge, AssetClass::Bank, "COP", MOST),
            row(at_the_edge, AssetClass::Stocks, "COP", MOST),
            row(other, AssetClass::Bank, "COP", "1"),
        ]
    );
}

// The lower bound, as the upper one above: one person past it must never stop their batch.
#[tokio::test]
async fn a_person_whose_sum_passes_the_lower_bound_is_left_out_and_the_others_are_written() {
    const LEAST: &str = "-999999999999999999.99";
    let stored = Stored::start().await;
    let [lost, a_cent_past, at_the_edge, other] = stored.people(4).await[..] else {
        panic!("four people");
    };
    stored.account(&[lost], "COP", LEAST).await;
    stored.account(&[lost], "COP", LEAST).await;
    stored
        .investment(lost, AssetClass::Crypto, "USD", "5")
        .await;
    // -10^18 to the cent, the first sum that fits no amount.
    stored.account(&[a_cent_past], "COP", LEAST).await;
    stored.account(&[a_cent_past], "COP", "-0.01").await;
    stored.account(&[at_the_edge], "COP", LEAST).await;
    stored.account(&[other], "COP", "1").await;

    let recorded = stored.record(None).await;

    assert_eq!(recorded, batch(Some(other), 2, 2));
    assert_eq!(
        stored.rows(DAY).await,
        [
            row(at_the_edge, AssetClass::Bank, "COP", LEAST),
            row(other, AssetClass::Bank, "COP", "1"),
        ]
    );
}

// The night is written by what the job runs, and Home is read by its use case: a night below zero
// must not fail Home on any of the days that compare with it.
#[tokio::test]
async fn a_person_below_zero_at_night_reads_their_home_1_7_and_30_days_later() {
    let stored = Stored::start().await;
    let person = stored.people(1).await[0];
    stored.account(&[person], "COP", "-80.50").await;
    stored.account(&[person], "COP", "30").await;
    let fakes = Fakes::default();
    let job = RecordSnapshots {
        closes: fakes.closes.clone(),
        snapshots: Arc::new(stored.snapshots.clone()),
    };
    let recorded = job.execute(DAY.next_day().unwrap()).await.unwrap();
    assert_eq!((recorded.day, recorded.rows), (DAY, 1));
    let night = [row(person, AssetClass::Bank, "COP", "-50.50")];
    assert_eq!(stored.rows(DAY).await, night);
    stored.account(&[person], "COP", "10").await;

    for (days, period) in [(1, 0), (7, 1), (30, 2)] {
        // Noon in Bogotá, so many days after the night.
        let now = datetime!(2026-12-18 17:00 UTC) + Duration::days(days);
        let home = GetDashboard {
            store: Arc::new(stored.dashboard.clone()),
            prices: fakes.prices.clone(),
            rates: fakes.rates.clone(),
            clock: Arc::new(FixedClock::new(now)),
        };

        let home = home.execute(person).await.unwrap();

        let total = &home.blocks[0].capital.total;
        assert_eq!(total.value.amount().to_string(), "-40.50", "{days}");
        let changes = total.change;
        let changes = [changes.one_day, changes.seven_days, changes.thirty_days];
        for (n, change) in changes.into_iter().enumerate() {
            let change = change.map(|change| (change.amount.amount(), change.percent.is_none()));
            let expected = (n == period).then(|| (Decimal::new(1_000, 2), true));
            assert_eq!(change, expected, "{days} days later, period {n}");
        }
    }
}

fn closed(instrument: InstrumentId, price: &str) -> InstrumentClose {
    InstrumentClose {
        instrument,
        price: UnitPrice::new(price.parse().unwrap()).unwrap(),
    }
}

#[tokio::test]
async fn a_linked_investment_counts_at_the_close_of_its_instrument_and_a_day_written_stays() {
    let stored = Stored::start().await;
    let [linked, unclosed] = stored.people(2).await[..] else {
        panic!("two people");
    };
    let [bitcoin, ether, other] = [(); 3].map(|()| InstrumentId::generate());
    // Two on one instrument, one on another, one on none, and one archived.
    stored.linked(linked, bitcoin, "0.1").await;
    stored.linked(linked, bitcoin, "0.3").await;
    stored.linked(linked, ether, "2").await;
    stored
        .investment(linked, AssetClass::Crypto, "USD", "0.05")
        .await;
    stored.linked(unclosed, other, "0").await;
    stored.archive_all(unclosed).await;
    stored.linked(unclosed, other, "9").await;
    let closes = [closed(bitcoin, "88250.55"), closed(ether, "3000")];

    let recorded = stored.snapshots.record(DAY, &closes, None).await.unwrap();

    assert_eq!(recorded, batch(Some(unclosed), 2, 0));
    // 8825.06 + 26475.17 + 6000 + 0.05.
    let written = [
        row(linked, AssetClass::Crypto, "USD", "41300.28"),
        row(unclosed, AssetClass::Crypto, "USD", "7"),
    ];
    assert_eq!(stored.rows(DAY).await, written);

    let later = [closed(bitcoin, "1"), closed(other, "1")];
    let again = stored.snapshots.record(DAY, &later, None).await.unwrap();

    assert_eq!(again, batch(Some(unclosed), 0, 0));
    assert_eq!(stored.rows(DAY).await, written);
}

// The product is worked out twice, here in SQL and in `holding::value` for Home, and the two must
// agree to the cent: on a tie over an odd cent and over an even one, on the least to each side of
// it, on the widest products, and on where a product stops being a value.
#[tokio::test]
async fn a_close_values_a_holding_in_sql_as_capital_does_in_rust() {
    let cases = [
        ("0.5", "0.03", "0.02"),
        ("0.5", "0.05", "0.03"),
        ("0.499999999999999999", "0.05", "0.02"),
        ("0.500000000000000001", "0.05", "0.03"),
        ("1234567890.123456789", "0.000000000000000001", "0.00"),
        ("0", "88250.5", "0.00"),
        ("999999999999999999.99", "1", "999999999999999999.99"),
        // 10^18 once rounded, and far past it: the stored value.
        ("999999999999999999.995", "1", "7"),
        ("999999999999999999", "999999999999999999", "7"),
    ];
    let stored = Stored::start().await;
    let people = stored.people(cases.len().try_into().unwrap()).await;
    let mut closes = Vec::new();
    let mut expected = Vec::new();
    for (person, (quantity, price, amount)) in people.into_iter().zip(cases) {
        let instrument = InstrumentId::generate();
        stored.linked(person, instrument, quantity).await;
        let close = closed(instrument, price);
        let held = HeldQuantity::new(quantity.parse().unwrap()).unwrap();
        let in_rust = holding::value(held, close.price).map(|value| value.amount());
        let amount: Decimal = amount.parse().unwrap();
        assert_eq!(in_rust.unwrap_or(Decimal::from(7)), amount, "{quantity}");
        closes.push(close);
        expected.push((person, "crypto".to_owned(), "USD".to_owned(), amount));
    }

    stored.snapshots.record(DAY, &closes, None).await.unwrap();

    assert_eq!(stored.rows(DAY).await, expected);
}

#[tokio::test]
async fn deleting_the_person_deletes_their_snapshots() {
    let stored = Stored::start().await;
    let people = stored.people(2).await;
    stored.account(&people, "COP", "1").await;
    stored.record(None).await;

    sqlx::query("DELETE FROM barras.users WHERE id = $1")
        .bind(people[0].as_uuid())
        .execute(&mut stored.connect().await)
        .await
        .unwrap();

    let rows = stored.rows(DAY).await;
    assert_eq!(rows, [row(people[1], AssetClass::Bank, "COP", "1")]);
}

#[tokio::test]
async fn every_class_and_currency_passes_and_a_row_outside_the_rules_is_refused() {
    let stored = Stored::start().await;
    let person = stored.people(1).await[0];
    let currencies: Vec<String> = sqlx::query_scalar("SELECT code FROM barras.currencies")
        .fetch_all(&mut stored.connect().await)
        .await
        .unwrap();

    for class in AssetClass::ALL {
        for currency in &currencies {
            let columns = Columns {
                class: class.code(),
                currency: currency.clone().leak(),
                amount: "999999999999999999.99",
                ..COLUMNS
            };
            assert_eq!(stored.insert(person, columns).await, None, "{columns:?}");
        }
    }

    let owed = Columns {
        day: "2026-12-17",
        amount: "-999999999999999999.99",
        ..COLUMNS
    };
    assert_eq!(stored.insert(person, owed).await, None);

    let check = "23514";
    let refused = [
        (
            check,
            "capital_snapshots_class_check",
            Columns {
                class: "cash",
                ..COLUMNS
            },
        ),
        (
            check,
            "capital_snapshots_day_check",
            Columns {
                day: "infinity",
                ..COLUMNS
            },
        ),
        (
            check,
            "capital_snapshots_day_check",
            Columns {
                day: "-infinity",
                ..COLUMNS
            },
        ),
        (
            check,
            "capital_snapshots_amount_check",
            Columns {
                amount: "NaN",
                ..COLUMNS
            },
        ),
        (
            "23503",
            "capital_snapshots_currency_fkey",
            Columns {
                currency: "GBP",
                ..COLUMNS
            },
        ),
        ("23505", "capital_snapshots_pkey", COLUMNS),
    ];
    for (code, constraint, columns) in refused {
        let refusal = Some((code.to_owned(), constraint.to_owned()));
        assert_eq!(stored.insert(person, columns).await, refusal, "{columns:?}");
    }
    let stranger = UserId::generate();
    assert_eq!(
        stored.insert(stranger, COLUMNS).await,
        Some((
            "23503".to_owned(),
            "capital_snapshots_user_id_fkey".to_owned()
        ))
    );
}

#[tokio::test]
async fn a_database_out_of_reach_is_an_outage() {
    let url = format!(
        "postgres://barras:secret@127.0.0.1:{}/barras",
        closed_port()
    );
    let url = DatabaseUrl::parse(&url).unwrap();
    let pools = Pools::new("barras-ingest", &url, &url, NonZeroU32::new(2).unwrap());

    let refused = CapitalSnapshotRepository::new(&pools)
        .record(DAY, &[], None)
        .await;

    assert_eq!(refused.unwrap_err().code(), "CAPITAL_UNAVAILABLE");
}
