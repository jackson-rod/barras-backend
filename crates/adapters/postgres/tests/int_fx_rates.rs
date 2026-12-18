//! What indicators keeps in Postgres, against a real one in a container of each test's own: the
//! rates, written twice harmlessly and replaced on conflict, every source and the extremes of a
//! rate read back; the row of a day and no other; the rate in force on each day, as
//! `in_force::pick` answers it; the table's refusals; every currency indicators rates listed among
//! the currencies the table takes; the pool each method takes; and every failure the one code of
//! an outage.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

use std::num::NonZeroU32;

use barras_adapter_postgres::{DatabaseUrl, Pools, RateRepository, migrate};
use barras_indicators::domain::in_force::{self, RateInForce};
use barras_indicators::domain::rate::{CopPerUnit, RATED, Rate, RateSource};
use barras_indicators::ports::RateStore;
use barras_kernel::{AppError, Currency};
use barras_testkit::{PostgresContainer, closed_port};
use rust_decimal::Decimal;
use sqlx::{Connection, PgConnection};
use time::{Date, Duration, Month, OffsetDateTime};

struct Stored {
    container: PostgresContainer,
    rates: RateRepository,
}

impl Stored {
    async fn start() -> Self {
        let container = PostgresContainer::start().await;
        let url = DatabaseUrl::parse(container.url()).unwrap();
        migrate(&url).await.unwrap();
        Self {
            rates: RateRepository::new(&pools(&url, &url)),
            container,
        }
    }

    fn url(&self) -> DatabaseUrl {
        DatabaseUrl::parse(self.container.url()).unwrap()
    }

    async fn connect(&self) -> PgConnection {
        PgConnection::connect(self.container.url()).await.unwrap()
    }

    /// Every row of the table, by currency and day: its value, source and `fetched_at`, read by a
    /// statement that skips the repository.
    async fn rows(&self) -> Vec<(String, Date, Decimal, String, OffsetDateTime)> {
        sqlx::query_as(
            "SELECT currency, valid_on, cop_per_unit, source, fetched_at \
             FROM barras.fx_rates ORDER BY currency, valid_on",
        )
        .fetch_all(&mut self.connect().await)
        .await
        .unwrap()
    }

    /// Inserts a row as given, skipping the repository; answers the SQLSTATE and the constraint
    /// of its refusal, or `None` when it passed.
    async fn insert(&self, currency: &str, value: &str, source: &str) -> Option<(String, String)> {
        let inserted = sqlx::query(
            "INSERT INTO barras.fx_rates (currency, valid_on, cop_per_unit, source, fetched_at) \
             VALUES ($1, $2, $3::numeric, $4, now())",
        )
        .bind(currency)
        .bind(day(18))
        .bind(value)
        .bind(source)
        .execute(&mut self.connect().await)
        .await;
        let refused = inserted.err()?;
        let refusal = refused.as_database_error().unwrap();
        Some((
            refusal.code().unwrap().into_owned(),
            refusal.constraint().unwrap().to_owned(),
        ))
    }
}

fn pools(primary: &DatabaseUrl, read: &DatabaseUrl) -> Pools {
    Pools::new("barras-ingest", primary, read, NonZeroU32::new(4).unwrap())
}

/// A URL at which no database answers.
fn out_of_reach() -> DatabaseUrl {
    let url = format!(
        "postgres://barras:secret@127.0.0.1:{}/barras",
        closed_port()
    );
    DatabaseUrl::parse(&url).unwrap()
}

/// The `n`th of December 2026.
fn day(n: u8) -> Date {
    Date::from_calendar_date(2026, Month::December, n).unwrap()
}

/// A time `minutes` after a fixed one, in whole seconds, which Postgres keeps exactly.
fn at(minutes: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap() + Duration::minutes(minutes)
}

fn decimal(text: &str) -> Decimal {
    Decimal::from_str_exact(text).unwrap()
}

fn rate(currency: Currency, valid_on: Date, value: &str, source: RateSource) -> Rate {
    Rate {
        currency,
        valid_on,
        cop_per_unit: CopPerUnit::new(decimal(value)).unwrap(),
        source,
    }
}

fn usd(valid_on: Date, value: &str) -> Rate {
    rate(Currency::USD, valid_on, value, RateSource::DatosGovCo)
}

fn crossed(currency: Currency, valid_on: Date, value: &str) -> Rate {
    rate(currency, valid_on, value, RateSource::OpenErApi)
}

fn in_force_on(day: Date, row: Rate) -> RateInForce {
    RateInForce {
        day,
        currency: row.currency,
        valid_on: row.valid_on,
        cop_per_unit: row.cop_per_unit,
        source: row.source,
    }
}

fn row_of(
    rate: Rate,
    fetched_at: OffsetDateTime,
) -> (String, Date, Decimal, String, OffsetDateTime) {
    (
        rate.currency.as_str().to_owned(),
        rate.valid_on,
        rate.cop_per_unit.value(),
        rate.source.code().to_owned(),
        fetched_at,
    )
}

#[tokio::test]
async fn writing_the_same_rates_twice_is_harmless() {
    let stored = Stored::start().await;
    let rates = [
        crossed(Currency::EUR, day(18), "3706.386535"),
        usd(day(18), "3459.43"),
    ];

    stored.rates.upsert(&rates, at(0)).await.unwrap();
    stored.rates.upsert(&rates, at(0)).await.unwrap();

    assert_eq!(
        stored.rows().await,
        [row_of(rates[0], at(0)), row_of(rates[1], at(0))]
    );
}

#[tokio::test]
async fn a_rate_written_again_takes_the_new_value_source_and_time() {
    let stored = Stored::start().await;
    let kept = crossed(Currency::VES, day(18), "3.677231");
    stored
        .rates
        .upsert(&[usd(day(18), "3459.43"), kept], at(0))
        .await
        .unwrap();

    let again = crossed(Currency::USD, day(18), "3460.1");
    stored.rates.upsert(&[again], at(5)).await.unwrap();

    assert_eq!(
        stored.rows().await,
        [row_of(again, at(5)), row_of(kept, at(0))]
    );
}

#[tokio::test]
async fn every_source_and_the_extremes_of_a_rate_read_back() {
    let stored = Stored::start().await;
    let mut written = Vec::new();
    for (n, source) in (1..).zip(RateSource::ALL) {
        for (offset, value) in [(0, "0.000001"), (10, "99999999999999.999999")] {
            written.push(rate(Currency::EUR, day(n + offset), value, source));
        }
    }

    stored.rates.upsert(&written, at(0)).await.unwrap();

    for rate in written {
        let read = stored.rates.rate_on(rate.currency, rate.valid_on).await;
        assert_eq!(read.unwrap(), Some(rate));
    }
}

#[tokio::test]
async fn the_row_of_a_day_is_read_and_no_other() {
    let stored = Stored::start().await;
    let row = usd(day(10), "3459.43");
    stored.rates.upsert(&[row], at(0)).await.unwrap();

    assert_eq!(
        stored.rates.rate_on(Currency::USD, day(10)).await.unwrap(),
        Some(row)
    );
    for (currency, other) in [
        (Currency::USD, day(9)),
        (Currency::USD, day(11)),
        (Currency::EUR, day(10)),
    ] {
        let read = stored.rates.rate_on(currency, other).await.unwrap();
        assert_eq!(read, None, "{currency:?} on {other}");
    }
}

#[tokio::test]
async fn the_rate_in_force_is_the_latest_row_at_or_before_each_day() {
    let stored = Stored::start().await;
    let rows = [
        usd(day(10), "3450"),
        usd(day(11), "3451"),
        usd(day(14), "3454"),
        crossed(Currency::EUR, day(12), "3706.386535"),
    ];
    stored.rates.upsert(&rows, at(0)).await.unwrap();
    // The days out of order, one before every row; the currencies out of the list's order, one
    // with no row at all.
    let days = [day(15), day(9), day(13), day(11)];
    let currencies = [Currency::VES, Currency::EUR, Currency::USD];

    let read = stored.rates.in_force(&days, &currencies).await.unwrap();

    let expected = [
        in_force_on(day(15), rows[3]),
        in_force_on(day(15), rows[2]),
        in_force_on(day(13), rows[3]),
        in_force_on(day(13), rows[1]),
        in_force_on(day(11), rows[1]),
    ];
    assert_eq!(read, expected);
    assert_eq!(read, in_force::pick(&rows, &days, &currencies));
}

#[tokio::test]
async fn no_day_or_no_currency_has_no_rate_in_force() {
    let stored = Stored::start().await;
    stored
        .rates
        .upsert(&[usd(day(10), "3459.43")], at(0))
        .await
        .unwrap();

    assert_eq!(
        stored.rates.in_force(&[], &[Currency::USD]).await.unwrap(),
        []
    );
    assert_eq!(stored.rates.in_force(&[day(10)], &[]).await.unwrap(), []);
}

#[tokio::test]
async fn the_table_refuses_cop_an_unlisted_currency_a_rate_not_above_zero_and_an_unknown_source() {
    let stored = Stored::start().await;

    let refusals = [
        stored.insert("COP", "1", "datos_gov_co").await,
        stored.insert("GBP", "5000", "open_er_api").await,
        stored.insert("EUR", "0", "open_er_api").await,
        stored.insert("EUR", "-1", "open_er_api").await,
        stored.insert("EUR", "NaN", "open_er_api").await,
        stored.insert("EUR", "3706.386535", "bcv").await,
    ];
    let refused =
        |sqlstate: &str, constraint: &str| Some((sqlstate.to_owned(), constraint.to_owned()));
    assert_eq!(
        refusals,
        [
            refused("23514", "fx_rates_currency_check"),
            refused("23503", "fx_rates_currency_fkey"),
            refused("23514", "fx_rates_cop_per_unit_check"),
            refused("23514", "fx_rates_cop_per_unit_check"),
            refused("23514", "fx_rates_cop_per_unit_check"),
            refused("23514", "fx_rates_source_check"),
        ]
    );
    for (currency, source) in [("VES", "open_er_api"), ("USD", "datos_gov_co")] {
        let passed = stored.insert(currency, "0.000001", source).await;
        assert_eq!(passed, None, "{currency} from {source}");
    }
}

#[tokio::test]
async fn a_row_that_does_not_read_back_is_an_outage() {
    let stored = Stored::start().await;
    let mut connection = stored.connect().await;
    sqlx::query("ALTER TABLE barras.fx_rates DROP CONSTRAINT fx_rates_source_check")
        .execute(&mut connection)
        .await
        .unwrap();
    assert_eq!(stored.insert("EUR", "3706.386535", "bcv").await, None);

    let read = stored.rates.rate_on(Currency::EUR, day(18)).await;
    let in_force = stored.rates.in_force(&[day(18)], &[Currency::EUR]).await;

    let codes = [read.unwrap_err().code(), in_force.unwrap_err().code()];
    assert_eq!(codes, ["INDICATORS_UNAVAILABLE"; 2]);
}

#[tokio::test]
async fn the_rate_in_force_is_read_on_the_read_pool_and_the_rest_on_the_primary() {
    let stored = Stored::start().await;
    let row = usd(day(10), "3459.43");

    let primary_alone = RateRepository::new(&pools(&stored.url(), &out_of_reach()));
    primary_alone.upsert(&[row], at(0)).await.unwrap();
    let day_row = primary_alone.rate_on(Currency::USD, day(10)).await;
    assert_eq!(day_row.unwrap(), Some(row));
    let in_force = primary_alone.in_force(&[day(10)], &[Currency::USD]).await;
    assert_eq!(in_force.unwrap_err().code(), "INDICATORS_UNAVAILABLE");

    let read_alone = RateRepository::new(&pools(&out_of_reach(), &stored.url()));
    let in_force = read_alone.in_force(&[day(10)], &[Currency::USD]).await;
    assert_eq!(in_force.unwrap(), [in_force_on(day(10), row)]);
    let rows = [row];
    let (written, day_row) = tokio::join!(
        read_alone.upsert(&rows, at(0)),
        read_alone.rate_on(Currency::USD, day(10)),
    );
    let codes = [written.unwrap_err().code(), day_row.unwrap_err().code()];
    assert_eq!(codes, ["INDICATORS_UNAVAILABLE"; 2]);
}

#[tokio::test]
async fn a_database_out_of_reach_is_an_outage_for_every_method() {
    let url = out_of_reach();
    let rates = RateRepository::new(&pools(&url, &url));

    let (written_rates, days, currencies) = ([usd(day(18), "3459.43")], [day(18)], [Currency::USD]);

    let (written, read, in_force) = tokio::join!(
        rates.upsert(&written_rates, at(0)),
        rates.rate_on(Currency::USD, day(18)),
        rates.in_force(&days, &currencies),
    );

    let codes = [
        written.unwrap_err().code(),
        read.unwrap_err().code(),
        in_force.unwrap_err().code(),
    ];
    assert_eq!(codes, ["INDICATORS_UNAVAILABLE"; 3]);
}

#[tokio::test]
async fn writing_no_rate_runs_no_statement() {
    let url = out_of_reach();
    let rates = RateRepository::new(&pools(&url, &url));

    rates.upsert(&[], at(0)).await.unwrap();
}

#[tokio::test]
async fn every_rated_currency_is_one_the_table_takes() {
    let stored = Stored::start().await;

    // A rate's currency must be a row of `barras.currencies`, so a currency rated but not listed
    // there would fail every upsert of its job.
    let listed: Vec<String> = sqlx::query_scalar("SELECT code FROM barras.currencies")
        .fetch_all(&mut stored.connect().await)
        .await
        .unwrap();

    let missing: Vec<&str> = RATED
        .iter()
        .map(Currency::as_str)
        .filter(|code| !listed.iter().any(|listed| listed == code))
        .collect();
    assert_eq!(missing, Vec::<&str>::new());
}
