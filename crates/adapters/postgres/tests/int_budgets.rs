//! A person's budgets, against a real Postgres in a container of each test's own: what is written
//! reads back, oldest first and the person's alone; one per category and period, two creates at once
//! included; what the database itself refuses; a create beside the purge; and every failure the one
//! code of an outage.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // an integration test: a step that fails must fail the test

use std::num::NonZeroU32;
use std::time::Duration;

use barras_adapter_postgres::{BudgetRepository, DatabaseUrl, Pools, migrate};
use barras_budgets::domain::budget::{
    Budget, BudgetCategory, BudgetChange, BudgetId, CategoryId, NewBudget,
};
use barras_budgets::domain::errors::BudgetsError;
use barras_budgets::domain::limit::Limit;
use barras_budgets::domain::period::Period;
use barras_budgets::ports::BudgetStore;
use barras_kernel::fixed_code::FixedCode;
use barras_kernel::{AppError, Currency, ExpenseCategory, UserId};
use barras_testkit::{PostgresContainer, closed_port};
use rust_decimal::Decimal;
use sqlx::{Connection, PgConnection};
use time::OffsetDateTime;
use time::macros::datetime;
use uuid::Uuid;

const NOW: OffsetDateTime = datetime!(2026-12-24 17:00 UTC);

struct Stored {
    container: PostgresContainer,
    budgets: BudgetRepository,
}

impl Stored {
    async fn start() -> Self {
        let container = PostgresContainer::start().await;
        let url = DatabaseUrl::parse(container.url()).unwrap();
        migrate(&url).await.unwrap();
        Self {
            budgets: BudgetRepository::new(&pools(&url)),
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

    /// A category of expenses `user` made.
    fn category(&self, user: UserId) -> BudgetCategory {
        let id = Uuid::now_v7();
        self.container.psql(&format!(
            "INSERT INTO barras.categories (id, user_id, kind, name, created_at, updated_at) \
             VALUES ('{id}', '{user}', 'expense', '{id}', now(), now())"
        ));
        BudgetCategory::Own(CategoryId::from_uuid(id))
    }

    async fn create(&self, user: UserId, new: &NewBudget) -> Result<Budget, BudgetsError> {
        self.budgets.create(user, new.clone(), NOW).await
    }

    async fn list(&self, user: UserId) -> Vec<Budget> {
        self.budgets.list(user).await.unwrap()
    }

    /// Whether Postgres stores a budget with these values, written as SQL.
    async fn stores(&self, connection: &mut PgConnection, user: UserId, values: &str) -> bool {
        let statement = format!(
            "INSERT INTO barras.budgets \
                 (id, user_id, category_code, category_id, period, amount, currency, created_at, \
                  updated_at) \
             VALUES (uuidv7(), '{user}', {values}, now(), now())"
        );
        let mut step = connection.begin().await.unwrap();
        let stored = sqlx::raw_sql(sqlx::AssertSqlSafe(statement))
            .execute(&mut *step)
            .await;
        step.rollback().await.unwrap();
        stored.is_ok()
    }
}

fn pools(url: &DatabaseUrl) -> Pools {
    Pools::new("barras-api", url, url, NonZeroU32::new(4).unwrap())
}

fn limit(units: i64) -> Limit {
    Limit::new(Decimal::from(units)).unwrap()
}

fn new(category: Option<BudgetCategory>, period: Period) -> NewBudget {
    NewBudget {
        id: BudgetId::generate(),
        category,
        period,
        limit: limit(100),
        currency: Currency::COP,
    }
}

#[tokio::test]
async fn budgets_read_back_oldest_first_and_the_person_s_alone_through_a_change_and_a_deletion() {
    let stored = Stored::start().await;
    let (ana, bea) = (stored.user(), stored.user());
    let pets = stored.category(ana);
    let dining = BudgetCategory::Default(ExpenseCategory::Dining);
    let mut kept = Vec::new();
    for (minute, category) in [Some(pets), None, Some(dining)].into_iter().enumerate() {
        let at = NOW + time::Duration::minutes(minute.try_into().unwrap());
        let new = new(category, Period::Month);
        let made = stored.budgets.create(ana, new.clone(), at).await.unwrap();
        assert_eq!(made, new.open(at));
        kept.push(made);
    }
    assert_eq!(kept[0].limit.amount().to_string(), "100.00");
    let theirs = stored.create(bea, &new(None, Period::Month)).await.unwrap();
    assert_eq!(stored.list(ana).await, kept);

    let change = BudgetChange {
        limit: limit(7),
        currency: Currency::USD,
    };
    let later = NOW + time::Duration::HOUR;
    let changed = stored.budgets.update(ana, kept[1].id, change, later).await;
    kept[1].limit = change.limit;
    kept[1].currency = change.currency;
    kept[1].updated_at = later;
    assert_eq!(changed.unwrap(), kept[1]);

    for id in [theirs.id, BudgetId::generate()] {
        let refused = stored.budgets.update(ana, id, change, later).await;
        assert_eq!(refused.unwrap_err().code(), BudgetsError::BUDGET_NOT_FOUND);
        let refused = stored.budgets.delete(ana, id).await;
        assert_eq!(refused.unwrap_err().code(), BudgetsError::BUDGET_NOT_FOUND);
    }
    stored.budgets.delete(ana, kept[0].id).await.unwrap();
    assert_eq!(stored.list(ana).await, kept[1..]);
    assert_eq!(stored.list(bea).await, vec![theirs]);
}

#[tokio::test]
async fn one_budget_per_category_and_period_even_of_two_creates_at_once() {
    let stored = Stored::start().await;
    let (ana, bea) = (stored.user(), stored.user());
    let pets = stored.category(ana);
    let groceries = BudgetCategory::Default(ExpenseCategory::Groceries);
    for category in [None, Some(groceries), Some(pets)] {
        for period in [Period::Month, Period::Week] {
            let (one, other) = (new(category, period), new(category, period));
            let (one, other) = tokio::join!(stored.create(ana, &one), stored.create(ana, &other));
            let refused = match (one, other) {
                (Ok(_), Err(refused)) | (Err(refused), Ok(_)) => refused,
                both => panic!("one create alone is kept: {both:?}"),
            };
            assert_eq!(refused.code(), BudgetsError::BUDGET_EXISTS);
        }
    }
    assert_eq!(stored.list(ana).await.len(), 6);
    stored.create(bea, &new(None, Period::Week)).await.unwrap();
}

#[tokio::test]
async fn the_database_refuses_what_the_module_never_writes() {
    let stored = Stored::start().await;
    let (ana, bea) = (stored.user(), stored.user());
    let BudgetCategory::Own(pets) = stored.category(ana) else {
        unreachable!("an own category")
    };
    let mut connection = PgConnection::connect(stored.container.url()).await.unwrap();
    // Every code of the catalog, and the person's own category.
    for category in ExpenseCategory::ALL {
        let values = format!("'{}', NULL, 'week', 0.01, 'COP'", category.code());
        assert!(stored.stores(&mut connection, ana, &values).await);
    }
    let own = format!("NULL, '{pets}', 'month', 1, 'COP'");
    assert!(stored.stores(&mut connection, ana, &own).await);
    assert!(!stored.stores(&mut connection, bea, &own).await);
    for values in [
        &format!("'dining', '{pets}', 'month', 1, 'COP'"),
        "'salary', NULL, 'month', 1, 'COP'",
        "NULL, NULL, 'year', 1, 'COP'",
        "NULL, NULL, 'month', 0, 'COP'",
        "NULL, NULL, 'month', 'NaN', 'COP'",
        "NULL, NULL, 'month', 1, 'XXX'",
    ] {
        assert!(
            !stored.stores(&mut connection, ana, values).await,
            "{values}"
        );
    }
}

// The purge holds the person first, then reaches their categories and their budgets. A create that
// held the category before the person would wait for the purge, and the purge for it.
#[tokio::test]
async fn a_create_beside_the_purge_waits_with_nothing_it_reaches_and_leaves_no_budget() {
    let stored = Stored::start().await;
    let user = stored.user();
    let own = new(Some(stored.category(user)), Period::Month);
    let mut purge = PgConnection::connect(stored.container.url()).await.unwrap();
    let mut step = purge.begin().await.unwrap();
    sqlx::query("SELECT FROM barras.users WHERE id = $1 FOR UPDATE")
        .bind(user.as_uuid())
        .execute(&mut *step)
        .await
        .unwrap();

    let deleted = async {
        waiting_for_a_lock(stored.container.url()).await;
        sqlx::query("DELETE FROM barras.users WHERE id = $1")
            .bind(user.as_uuid())
            .execute(&mut *step)
            .await
            .unwrap();
        step.commit().await.unwrap();
    };
    let (created, ()) = tokio::join!(stored.create(user, &own), deleted);

    let error = created.unwrap_err();
    assert_eq!(error.code(), BudgetsError::UNAVAILABLE);
    let cause = std::error::Error::source(&error).unwrap().to_string();
    assert_eq!(cause, "the person of the budget is gone");
    let count = "SELECT count(*) FROM barras.budgets";
    assert_eq!(stored.container.psql(count), "0");
}

/// Returns once a session waits for a lock. It asks through a connection, since `psql` would hold
/// the one thread of the test, and what it waits for with it.
async fn waiting_for_a_lock(url: &str) {
    let mut watcher = PgConnection::connect(url).await.unwrap();
    for _ in 0..500 {
        let waiting: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM pg_stat_activity \
             WHERE datname = current_database() AND wait_event_type = 'Lock'",
        )
        .fetch_one(&mut watcher)
        .await
        .unwrap();
        if waiting > 0 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("no session waits for a lock");
}

#[tokio::test]
async fn a_database_out_of_reach_is_an_outage() {
    let url = format!(
        "postgres://barras:barras@127.0.0.1:{}/barras",
        closed_port()
    );
    let budgets = BudgetRepository::new(&pools(&DatabaseUrl::parse(&url).unwrap()));
    let user = UserId::generate();
    let id = BudgetId::generate();
    let change = BudgetChange {
        limit: limit(1),
        currency: Currency::COP,
    };
    let failures = [
        budgets.list(user).await.unwrap_err(),
        budgets
            .create(user, new(None, Period::Month), NOW)
            .await
            .unwrap_err(),
        budgets.update(user, id, change, NOW).await.unwrap_err(),
        budgets.delete(user, id).await.unwrap_err(),
    ];
    for failure in failures {
        assert_eq!(failure.code(), BudgetsError::UNAVAILABLE);
    }
}
