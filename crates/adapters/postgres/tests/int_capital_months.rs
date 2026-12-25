//! The sums of a person's income and expenses over some days, against a real Postgres in a
//! container of each test's own: where a month starts and ends in the person's time zone, at a
//! change of the clocks, in a leap February and at the turn of the year; how the sums are grouped,
//! and whose they are; the day it is in a zone; and every failure the one code of an outage.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

use std::num::NonZeroU32;

use barras_adapter_postgres::{
    CapitalAccountRepository, CapitalCashFlowRepository, CapitalCategoryRepository,
    CapitalTransactionRepository, DatabaseUrl, Pools, migrate,
};
use barras_capital::domain::account::{AccountId, NewAccount};
use barras_capital::domain::account_kind::AccountKind;
use barras_capital::domain::amount::Amount;
use barras_capital::domain::balance::Balance;
use barras_capital::domain::cash_flow::{CategorySum, DaysInZone};
use barras_capital::domain::category::{CategoryId, NewCategory};
use barras_capital::domain::category_choice::{CategoryChoice, DefaultCategory};
use barras_capital::domain::name::Name;
use barras_capital::domain::transaction::{TransactionDetails, TransactionId};
use barras_capital::domain::transaction_kind::TransactionKind::{self, Expense, Income};
use barras_capital::ports::{AccountStore, CashFlowStore, CategoryStore, TransactionStore};
use barras_capital::testing::{account_attempt, transaction_attempt};
use barras_kernel::{AppError, Currency, Month, TimeZone, UserId};
use barras_testkit::{PostgresContainer, closed_port};
use rust_decimal::Decimal;
use time::macros::{date, datetime};
use time::{Date, OffsetDateTime};
use uuid::Uuid;

/// When everything is written, which no sum reads.
const WRITTEN: OffsetDateTime = datetime!(2030-01-01 0:00 UTC);

struct Stored {
    container: PostgresContainer,
    accounts: CapitalAccountRepository,
    categories: CapitalCategoryRepository,
    transactions: CapitalTransactionRepository,
    flows: CapitalCashFlowRepository,
}

impl Stored {
    async fn start() -> Self {
        let container = PostgresContainer::start().await;
        let url = DatabaseUrl::parse(container.url()).unwrap();
        migrate(&url).await.unwrap();
        let pools = Pools::new("barras-api", &url, &url, NonZeroU32::new(2).unwrap());
        Self {
            accounts: CapitalAccountRepository::new(&pools),
            categories: CapitalCategoryRepository::new(&pools),
            transactions: CapitalTransactionRepository::new(&pools),
            flows: CapitalCashFlowRepository::new(&pools),
            container,
        }
    }

    fn user(&self) -> UserId {
        let id = Uuid::now_v7();
        self.container.psql(&format!(
            "INSERT INTO barras.users (id, email, role, created_at) \
             VALUES ('{id}', '{id}@example.com', 'trader', now())"
        ));
        UserId::from_uuid(id)
    }

    async fn account(&self, user: UserId, currency: Currency, units: i64) -> AccountId {
        let new = NewAccount {
            id: AccountId::generate(),
            name: Name::parse("Billetera").unwrap(),
            kind: AccountKind::Cash,
            institution: None,
            currency,
            balance: Balance::new(Decimal::from(units)).unwrap(),
        };
        self.accounts
            .create(user, account_attempt(new), WRITTEN)
            .await
            .unwrap()
            .into_record()
            .id
    }

    async fn add(
        &self,
        user: UserId,
        account: AccountId,
        category: CategoryChoice,
        cents: i64,
        occurred_at: OffsetDateTime,
    ) {
        let details = TransactionDetails {
            account,
            amount: Amount::new(Decimal::new(cents, 2)).unwrap(),
            category,
            occurred_at,
            note: None,
        };
        let id = TransactionId::generate();
        self.transactions
            .record(user, transaction_attempt(id, details), WRITTEN)
            .await
            .unwrap();
    }

    async fn month(&self, user: UserId, month: &str, zone: &str) -> Vec<CategorySum> {
        self.flows.sums(user, &days(month, zone)).await.unwrap()
    }
}

fn days(month: &str, zone: &str) -> DaysInZone {
    DaysInZone::of_month(Month::parse(month).unwrap(), TimeZone::parse(zone).unwrap())
}

fn category(kind: TransactionKind, code: &str) -> CategoryChoice {
    CategoryChoice::Default(DefaultCategory::read(kind, code).unwrap())
}

/// Each sum's category, currency, day and amount.
fn parts(sums: &[CategorySum]) -> Vec<(CategoryChoice, Currency, Date, String)> {
    sums.iter()
        .map(|sum| {
            let amount = sum.amount.amount().to_string();
            (sum.category, sum.currency, sum.day, amount)
        })
        .collect()
}

#[tokio::test]
async fn a_month_holds_the_instants_from_its_first_midnight_in_the_zone_to_the_next_s() {
    let stored = Stored::start().await;
    let other = category(Expense, "other");
    // The month in the zone, its first second, its last, and one that another zone would move.
    for (zone, month, first, last, late) in [
        (
            "America/Bogota",
            "2026-12",
            datetime!(2026-12-01 05:00 UTC),
            datetime!(2027-01-01 04:59:59 UTC),
            // 23:30 on the last day.
            datetime!(2027-01-01 04:30 UTC),
        ),
        (
            "America/Bogota",
            "2027-01",
            datetime!(2027-01-01 05:00 UTC),
            datetime!(2027-02-01 04:59:59 UTC),
            datetime!(2027-02-01 04:30 UTC),
        ),
        (
            "UTC",
            "2027-01",
            datetime!(2027-01-01 0:00 UTC),
            datetime!(2027-01-31 23:59:59 UTC),
            // The same 23:30 of December in Bogotá.
            datetime!(2027-01-01 04:30 UTC),
        ),
        (
            "America/Bogota",
            "2028-02",
            datetime!(2028-02-01 05:00 UTC),
            datetime!(2028-03-01 04:59:59 UTC),
            datetime!(2028-02-29 17:00 UTC),
        ),
        (
            "America/Bogota",
            "2027-02",
            datetime!(2027-02-01 05:00 UTC),
            datetime!(2027-03-01 04:59:59 UTC),
            datetime!(2027-02-28 17:00 UTC),
        ),
        // The clocks go back on 1 November 2026: the month starts 4 hours from UTC and ends 5.
        (
            "America/New_York",
            "2026-11",
            datetime!(2026-11-01 04:00 UTC),
            datetime!(2026-12-01 04:59:59 UTC),
            datetime!(2026-11-01 05:30 UTC),
        ),
        // They go forward on 14 March 2027: it starts 5 hours from UTC and ends 4.
        (
            "America/New_York",
            "2027-03",
            datetime!(2027-03-01 05:00 UTC),
            datetime!(2027-04-01 03:59:59 UTC),
            datetime!(2027-03-14 07:00 UTC),
        ),
    ] {
        let user = stored.user();
        let account = stored.account(user, Currency::COP, 0).await;
        for inside in [first, last, late] {
            stored.add(user, account, other, 1, inside).await;
        }
        for outside in [
            first - time::Duration::SECOND,
            last + time::Duration::SECOND,
        ] {
            stored.add(user, account, other, 10_000, outside).await;
        }

        let sums = stored.month(user, month, zone).await;
        let total: Decimal = sums.iter().map(|sum| sum.amount.amount()).sum();
        assert_eq!(total, Decimal::new(3, 2), "{month} in {zone}");
    }
}

#[tokio::test]
async fn a_week_holds_the_instants_from_its_monday_s_midnight_in_the_zone_to_the_next_s() {
    let stored = Stored::start().await;
    let other = category(Expense, "other");
    for (zone, day, first, last) in [
        // Across two months and two years.
        (
            "America/Bogota",
            date!(2026 - 12 - 31),
            datetime!(2026-12-28 05:00 UTC),
            datetime!(2027-01-04 04:59:59 UTC),
        ),
        // The clocks go back on Sunday 1 November 2026: it starts 4 hours from UTC and ends 5.
        (
            "America/New_York",
            date!(2026 - 11 - 01),
            datetime!(2026-10-26 04:00 UTC),
            datetime!(2026-11-02 04:59:59 UTC),
        ),
    ] {
        let user = stored.user();
        let account = stored.account(user, Currency::COP, 0).await;
        for inside in [first, last] {
            stored.add(user, account, other, 1, inside).await;
        }
        for outside in [
            first - time::Duration::SECOND,
            last + time::Duration::SECOND,
        ] {
            stored.add(user, account, other, 10_000, outside).await;
        }

        let week = DaysInZone::of_week(day, TimeZone::parse(zone).unwrap());
        let sums = stored.flows.sums(user, &week).await.unwrap();
        let total: Decimal = sums.iter().map(|sum| sum.amount.amount()).sum();
        assert_eq!(total, Decimal::new(2, 2), "{zone}");
    }
}

#[tokio::test]
async fn the_sums_are_by_category_currency_and_bogota_day_and_of_the_person_alone() {
    let stored = Stored::start().await;
    let (ana, bea) = (stored.user(), stored.user());
    let pesos = stored.account(ana, Currency::COP, 0).await;
    let dollars = stored.account(ana, Currency::USD, 0).await;
    let archived = stored.account(ana, Currency::COP, 7).await;
    let theirs = stored.account(bea, Currency::COP, 0).await;
    let pets = NewCategory {
        id: CategoryId::generate(),
        kind: Expense,
        name: Name::parse("Mascotas").unwrap(),
    };
    let pets = stored
        .categories
        .create(ana, pets, WRITTEN)
        .await
        .unwrap()
        .id;
    let pets = CategoryChoice::Own {
        id: pets,
        kind: Expense,
    };
    let (other, gain) = (category(Expense, "other"), category(Income, "other"));
    // In UTC all are of 2 December; in Bogotá the first is of the 1st.
    let (night, noon) = (
        datetime!(2026-12-02 04:30 UTC),
        datetime!(2026-12-02 17:00 UTC),
    );
    for (account, category, cents, at) in [
        (pesos, other, 100, night),
        (pesos, other, 25, noon),
        (pesos, other, 50, noon + time::Duration::HOUR),
        (archived, other, 700, noon),
        (dollars, other, 30, noon),
        (pesos, pets, 40, noon),
        (pesos, gain, 9, noon),
    ] {
        stored.add(ana, account, category, cents, at).await;
    }
    stored.add(bea, theirs, other, 99_999, noon).await;
    stored.container.psql(&format!(
        "UPDATE barras.accounts SET archived_at = now(), balance = 0 WHERE id = '{archived}'"
    ));

    let sums = stored.month(ana, "2026-12", "UTC").await;

    let (first, second) = (date!(2026 - 12 - 01), date!(2026 - 12 - 02));
    let (cop, usd) = (Currency::COP, Currency::USD);
    assert_eq!(
        parts(&sums),
        [
            (other, cop, first, "1.00".to_owned()),
            (other, cop, second, "7.75".to_owned()),
            (other, usd, second, "0.30".to_owned()),
            (pets, cop, second, "0.40".to_owned()),
            (gain, cop, second, "0.09".to_owned()),
        ]
    );
    assert_eq!(stored.month(ana, "2026-11", "UTC").await, []);
    let theirs = stored.month(bea, "2026-12", "UTC").await;
    assert_eq!(parts(&theirs), [(other, cop, second, "999.99".to_owned())]);
}

#[tokio::test]
async fn the_ends_of_the_calendar_hold_nothing_and_fail_nothing() {
    let stored = Stored::start().await;
    let user = stored.user();
    for month in ["0000-01", "0001-01", "9999-12"] {
        for zone in ["America/Bogota", "Pacific/Kiritimati"] {
            assert_eq!(stored.month(user, month, zone).await, [], "{month}");
        }
    }
}

#[tokio::test]
async fn the_day_is_the_one_of_the_zone() {
    let stored = Stored::start().await;
    let at = datetime!(2027-01-01 04:30 UTC);
    for (zone, day) in [
        ("America/Bogota", date!(2026 - 12 - 31)),
        ("UTC", date!(2027 - 01 - 01)),
        ("America/New_York", date!(2026 - 12 - 31)),
    ] {
        let zone = TimeZone::parse(zone).unwrap();
        assert_eq!(stored.flows.day_in(&zone, at).await.unwrap(), day);
    }
}

#[tokio::test]
async fn a_database_out_of_reach_is_an_outage() {
    let url = format!(
        "postgres://barras:barras@127.0.0.1:{}/barras",
        closed_port()
    );
    let url = DatabaseUrl::parse(&url).unwrap();
    let pools = Pools::new("barras-api", &url, &url, NonZeroU32::MIN);
    let flows = CapitalCashFlowRepository::new(&pools);

    let sums = flows
        .sums(UserId::generate(), &days("2026-12", "UTC"))
        .await;
    assert_eq!(sums.unwrap_err().code(), "CAPITAL_UNAVAILABLE");
    let day = flows.day_in(&TimeZone::DEFAULT, WRITTEN).await;
    assert_eq!(day.unwrap_err().code(), "CAPITAL_UNAVAILABLE");
}
