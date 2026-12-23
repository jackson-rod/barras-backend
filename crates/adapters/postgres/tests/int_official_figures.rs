//! The official figures and the rates of the banks in Postgres, against a real one in a container of
//! each test's own: a run done twice, a month revised and a cut corrected; the newest month of each
//! series with the one before it; the pages of a series; the latest cut of each bank for each
//! product, at the oldest day shown and before it; the prune; what the tables refuse; the pool of
//! each method; and every failure the one code of an outage.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

use std::num::NonZeroU32;

use barras_adapter_postgres::{
    BankRateRepository, DatabaseUrl, ObservationRepository, Pools, migrate,
};
use barras_indicators::domain::bank_rate::{AnnualRate, BankProduct, BankRate, CDT_TERMS};
use barras_indicators::domain::observation::{LatestFigures, Observation};
use barras_indicators::domain::period::Period;
use barras_indicators::domain::series::Series;
use barras_indicators::ports::{BankRateStore, ObservationStore};
use barras_indicators::testing::{cdt, observation};
use barras_kernel::fixed_code::FixedCode as _;
use barras_kernel::{AppError, Institution};
use barras_testkit::{PostgresContainer, closed_port};
use rust_decimal::Decimal;
use sqlx::{Connection, PgConnection};
use time::macros::{date, datetime};
use time::{Date, OffsetDateTime};

const NOW: OffsetDateTime = datetime!(2026-12-23 13:00 UTC);

struct Stored {
    container: PostgresContainer,
    /// Whose read pool reaches nothing, so that every test shows what a run uses: the primary.
    written: (ObservationRepository, BankRateRepository),
    /// Whose primary reaches nothing, so that every test shows what is read on the read pool.
    read: (ObservationRepository, BankRateRepository),
}

impl Stored {
    async fn start() -> Self {
        let container = PostgresContainer::start().await;
        let url = DatabaseUrl::parse(container.url()).unwrap();
        migrate(&url).await.unwrap();
        Self {
            container,
            written: repositories(&url, &out_of_reach()),
            read: repositories(&out_of_reach(), &url),
        }
    }

    async fn months(&self, series: Series, months: &[Observation]) {
        self.written.0.upsert(series, months, NOW).await.unwrap();
    }

    async fn rates(&self, rates: &[BankRate]) {
        self.written.1.upsert(rates).await.unwrap();
    }

    /// The latest rates no older than `oldest`, in a fixed order.
    async fn latest_rates(&self, oldest: Date) -> Vec<BankRate> {
        let mut rates = self.read.1.latest(oldest).await.unwrap();
        rates.sort_by_key(|rate| (rate.institution.code(), rate.product.min_days()));
        rates
    }

    /// The constraint that refuses `statement`; none when it runs.
    async fn refusal(&self, statement: &str) -> Option<String> {
        let mut connection = PgConnection::connect(self.container.url()).await.unwrap();
        let refused = sqlx::query(sqlx::AssertSqlSafe(statement.to_owned()))
            .execute(&mut connection)
            .await
            .err()?;
        let refused = refused.as_database_error().unwrap();
        Some(refused.constraint().unwrap().to_owned())
    }
}

fn repositories(
    primary: &DatabaseUrl,
    read: &DatabaseUrl,
) -> (ObservationRepository, BankRateRepository) {
    let pools = Pools::new("barras-ingest", primary, read, NonZeroU32::new(4).unwrap());
    (
        ObservationRepository::new(&pools),
        BankRateRepository::new(&pools),
    )
}

/// A URL at which no database answers.
fn out_of_reach() -> DatabaseUrl {
    let url = format!(
        "postgres://barras:secret@127.0.0.1:{}/barras",
        closed_port()
    );
    DatabaseUrl::parse(&url).unwrap()
}

fn month(text: &str) -> Period {
    Period::parse(text).unwrap()
}

fn rate(institution: Institution, product: BankProduct, cut_date: Date, rate: &str) -> BankRate {
    BankRate {
        institution,
        product,
        cut_date,
        rate: AnnualRate::new(Decimal::from_str_exact(rate).unwrap()).unwrap(),
    }
}

#[tokio::test]
async fn the_migration_lists_every_series_of_the_module_and_no_other() {
    let stored = Stored::start().await;

    let listed = stored.container.psql(
        "SELECT string_agg(code || ' ' || unit || ' ' || source, ',' ORDER BY code) \
         FROM barras.indicator_series",
    );

    let mut series: Vec<String> = Series::ALL
        .iter()
        .map(|series| format!("{} {} oecd", series.code(), series.unit()))
        .collect();
    series.sort();
    assert_eq!(listed, series.join(","));
}

#[tokio::test]
async fn a_run_done_twice_keeps_the_months_once_and_a_month_revised_takes_its_new_value() {
    let stored = Stored::start().await;
    let (runs, lists) = (&stored.written.0, &stored.read.0);
    assert!(!runs.holds(Series::Inflation).await.unwrap());
    let months = [
        observation("2026-10", "6.30"),
        observation("2026-11", "-0.40"),
    ];
    for _ in 0..2 {
        stored.months(Series::Inflation, &months).await;
    }
    assert!(runs.holds(Series::Inflation).await.unwrap());
    assert!(!runs.holds(Series::Unemployment).await.unwrap());

    let revised = observation("2026-10", "1000");
    let later = NOW + time::Duration::DAY;
    runs.upsert(Series::Inflation, &[revised], later)
        .await
        .unwrap();

    let kept = lists.newest(Series::Inflation, None, 50).await.unwrap();
    assert_eq!(kept, [months[1], revised]);
    let fetched = stored.container.psql(
        "SELECT string_agg(to_char(fetched_at AT TIME ZONE 'UTC', 'DD'), ',' ORDER BY period) \
         FROM barras.indicator_observations",
    );
    assert_eq!(fetched, "24,23");
}

#[tokio::test]
async fn the_newest_month_of_each_series_comes_with_the_calendar_month_before_it() {
    let stored = Stored::start().await;
    assert_eq!(stored.read.0.latest().await.unwrap(), []);

    let [september, december, january] =
        ["2026-09", "2025-12", "2026-01"].map(|month| observation(month, "8.43"));
    // The month before January is of the year before.
    stored.months(Series::Inflation, &[january, december]).await;
    // September is not the month before November.
    let november = observation("2026-11", "9.10");
    stored
        .months(Series::Unemployment, &[november, september])
        .await;

    let mut latest = stored.read.0.latest().await.unwrap();
    latest.sort_by_key(|figures| figures.series.code());
    assert_eq!(
        latest,
        [
            LatestFigures {
                series: Series::Inflation,
                latest: january,
                previous: Some(december)
            },
            LatestFigures {
                series: Series::Unemployment,
                latest: november,
                previous: None
            },
        ]
    );
}

#[tokio::test]
async fn the_pages_of_a_series_follow_each_other_without_a_gap_or_a_repeat() {
    let stored = Stored::start().await;
    let every: Vec<_> = (0..7)
        .map(|back| Observation {
            period: month("2026-03").back(back),
            ..observation("2026-03", "6.62")
        })
        .collect();
    stored.months(Series::Inflation, &every).await;
    let other = observation("2026-02", "9");
    stored.months(Series::Unemployment, &[other]).await;

    let mut before = None;
    let mut read = Vec::new();
    for length in [3, 3, 1, 0] {
        let page = stored.read.0.newest(Series::Inflation, before, 3).await;
        let page = page.unwrap();
        assert_eq!(page.len(), length);
        before = page.last().map(|last| last.period).or(before);
        read.extend(page);
    }
    assert_eq!(read, every);

    // A month that is not kept has its place all the same.
    let page = stored
        .read
        .0
        .newest(Series::Unemployment, Some(month("2030-01")), 3);
    assert_eq!(page.await.unwrap(), [other]);
}

#[tokio::test]
async fn each_bank_shows_the_latest_cut_of_its_savings_and_of_its_cdts() {
    let stored = Stored::start().await;
    let (monday, friday) = (date!(2026 - 12 - 21), date!(2026 - 12 - 18));
    let savings = BankProduct::Savings;
    // The CDT of 30 days, which the bank did not sell on Monday, is not shown beside Monday's.
    let of_friday = [
        rate(Institution::Bbva, cdt(30), friday, "8"),
        rate(Institution::Bbva, cdt(90), friday, "9"),
    ];
    let shown = [
        rate(Institution::Bancolombia, cdt(361), friday, "9.5"),
        rate(Institution::Bbva, savings, friday, "0.05"),
        rate(Institution::Bbva, cdt(90), monday, "9.1"),
        rate(Institution::Bbva, cdt(180), monday, "9.4"),
    ];
    stored.rates(&of_friday).await;
    for _ in 0..2 {
        stored.rates(&shown).await;
    }

    assert_eq!(stored.latest_rates(friday).await, shown);
    // The oldest day is shown, and the day before it is not.
    assert_eq!(stored.latest_rates(monday).await, shown[2..]);
    let after = date!(2026 - 12 - 22);
    assert_eq!(stored.latest_rates(after).await, []);

    let corrected = rate(Institution::Bbva, cdt(90), monday, "9.2");
    stored.rates(&[corrected]).await;
    assert_eq!(stored.latest_rates(monday).await, [corrected, shown[3]]);
}

#[tokio::test]
async fn every_product_of_every_institution_reads_back_and_the_prune_keeps_its_day() {
    let stored = Stored::start().await;
    let (old, kept) = (date!(2025 - 11 - 17), date!(2025 - 11 - 18));
    let every = |cut_date| {
        let products = CDT_TERMS.map(BankProduct::Cdt).into_iter();
        let products: Vec<_> = products.chain([BankProduct::Savings]).collect();
        let mut rates: Vec<_> = Institution::ALL
            .iter()
            .flat_map(|&institution| {
                products
                    .iter()
                    .map(move |&product| rate(institution, product, cut_date, "100"))
            })
            .collect();
        rates.sort_by_key(|rate| (rate.institution.code(), rate.product.min_days()));
        rates
    };
    stored.rates(&every(old)).await;
    assert_eq!(stored.latest_rates(old).await, every(old));
    stored.rates(&every(kept)).await;

    let pruned = stored.written.1.prune(kept).await.unwrap();

    assert_eq!(pruned, every(old).len() as u64);
    assert_eq!(stored.latest_rates(old).await, every(kept));
    assert_eq!(stored.written.1.prune(kept).await.unwrap(), 0);
}

#[tokio::test]
async fn the_tables_refuse_what_the_domain_refuses() {
    let stored = Stored::start().await;
    let month = |series: &str, period: &str, value: &str| {
        format!(
            "INSERT INTO barras.indicator_observations (series_code, period, value, fetched_at) \
             VALUES ('{series}', '{period}', {value}, now())"
        )
    };
    let rate = |product: &str, min_days: i32, max_days: &str, rate: &str| {
        format!(
            "INSERT INTO barras.bank_rates \
                 (institution, product, min_days, max_days, rate, cut_date) \
             VALUES ('bbva', '{product}', {min_days}, {max_days}, {rate}, '2026-12-21')"
        )
    };

    for (statement, constraint) in [
        (
            month("gdp", "2026-11-01", "1"),
            "indicator_observations_series_code_fkey",
        ),
        (
            month("inflation", "2026-11-02", "1"),
            "indicator_observations_period_check",
        ),
        (
            month("inflation", "2026-11-01", "1000.01"),
            "indicator_observations_value_check",
        ),
        (rate("loan", 30, "NULL", "9"), "bank_rates_product_check"),
        (rate("savings", 30, "NULL", "9"), "bank_rates_check"),
        (rate("cdt", 0, "30", "9"), "bank_rates_check"),
        (rate("cdt", -1, "30", "9"), "bank_rates_check"),
        (rate("savings", 0, "30", "9"), "bank_rates_check1"),
        (rate("cdt", 30, "29", "9"), "bank_rates_check1"),
        (rate("cdt", 30, "30", "0"), "bank_rates_rate_check"),
        (rate("cdt", 30, "30", "100.01"), "bank_rates_rate_check"),
    ] {
        let refusal = stored.refusal(&statement).await;
        assert_eq!(refusal.as_deref(), Some(constraint), "{statement}");
    }
    for taken in [
        month("inflation", "2026-11-01", "-100"),
        rate("savings", 0, "NULL", "0.01"),
        rate("cdt", 361, "NULL", "100"),
    ] {
        assert_eq!(stored.refusal(&taken).await, None, "{taken}");
    }
}

#[tokio::test]
async fn every_method_answers_unavailable_when_its_pool_is_out_of_reach_and_writes_nothing_of_nothing()
 {
    let url = out_of_reach();
    let (figures, banks) = repositories(&url, &url);
    let day = date!(2026 - 12 - 21);
    let months = [observation("2026-11", "6.62")];
    let rates = [rate(Institution::Nu, BankProduct::Savings, day, "9")];

    let (holds, upsert, latest, newest) = tokio::join!(
        figures.holds(Series::Inflation),
        figures.upsert(Series::Inflation, &months, NOW),
        figures.latest(),
        figures.newest(Series::Inflation, None, 1),
    );
    let (written, read, pruned) =
        tokio::join!(banks.upsert(&rates), banks.latest(day), banks.prune(day));

    let codes = [
        holds.unwrap_err().code(),
        upsert.unwrap_err().code(),
        latest.unwrap_err().code(),
        newest.unwrap_err().code(),
        written.unwrap_err().code(),
        read.unwrap_err().code(),
        pruned.unwrap_err().code(),
    ];
    assert_eq!(codes, ["INDICATORS_UNAVAILABLE"; 7]);

    // Without a row, no statement.
    figures.upsert(Series::Inflation, &[], NOW).await.unwrap();
    banks.upsert(&[]).await.unwrap();
}
