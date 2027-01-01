//! What the tests of each write that moves a balance share: a Postgres of the test's own, the
//! people and accounts in it, the locks a test holds to make writes meet, and the sum that every
//! balance must be.
#![allow(dead_code)] // each test binary builds the whole module and uses its part

use std::num::NonZeroU32;

use barras_adapter_postgres::{CapitalAccountRepository, DatabaseUrl, Pools, migrate};
use barras_capital::domain::account::{AccountId, NewAccount};
use barras_capital::domain::account_kind::AccountKind;
use barras_capital::domain::balance::Balance;
use barras_capital::domain::errors::CapitalError;
use barras_capital::domain::name::Name;
use barras_capital::ports::AccountStore;
use barras_capital::testing::account_attempt;
use barras_kernel::{AppError, Currency, UserId};
use barras_testkit::{PostgresContainer, closed_port};
use rust_decimal::Decimal;
use sqlx::{Connection, PgConnection};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

pub struct Ledger {
    container: PostgresContainer,
    pub pools: Pools,
    pub accounts: CapitalAccountRepository,
}

impl Ledger {
    pub async fn start() -> Self {
        let container = PostgresContainer::start().await;
        let url = DatabaseUrl::parse(container.url()).unwrap();
        migrate(&url).await.unwrap();
        // Ten connections, so that the writes that meet each hold one.
        let pools = Pools::new("barras-api", &url, &url, NonZeroU32::new(10).unwrap());
        Self {
            accounts: CapitalAccountRepository::new(&pools),
            pools,
            container,
        }
    }

    /// Pools whose read one reaches nothing, for a store that must read where it writes.
    pub fn primary_alone(&self) -> Pools {
        let primary = DatabaseUrl::parse(self.container.url()).unwrap();
        let connections = NonZeroU32::new(10).unwrap();
        Pools::new("barras-api", &primary, &out_of_reach(), connections)
    }

    pub async fn connect(&self) -> PgConnection {
        PgConnection::connect(self.container.url()).await.unwrap()
    }

    /// Runs a script in psql, as `infra/README.md` does, and answers the rows it prints.
    pub fn script(&self, script: &str) -> String {
        self.container.psql_script(script, &[])
    }

    /// Runs `statement` with `ids` as its `$1`.
    pub async fn run(&self, statement: &str, ids: &[Uuid]) {
        let run = sqlx::query(sqlx::AssertSqlSafe(statement.to_owned())).bind(ids);
        run.execute(&mut self.connect().await).await.unwrap();
    }

    /// A person with nothing else.
    pub async fn user(&self) -> UserId {
        let user = UserId::generate();
        let person = "INSERT INTO barras.users (id, email, role, created_at) \
                      SELECT id, id || '@example.com', 'trader', now() FROM unnest($1) AS id";
        self.run(person, &[user.as_uuid()]).await;
        user
    }

    /// An account of the person's that opens with `units` of `currency`.
    pub async fn account_in(&self, user: UserId, currency: Currency, units: i64) -> AccountId {
        let new = NewAccount {
            id: AccountId::generate(),
            name: Name::parse("Billetera").unwrap(),
            kind: AccountKind::Cash,
            institution: None,
            currency,
            balance: Balance::new(Decimal::from(units)).unwrap(),
        };
        self.accounts
            .create(user, account_attempt(new), at(0))
            .await
            .unwrap()
            .into_record()
            .id
    }

    pub async fn account(&self, user: UserId, units: i64) -> AccountId {
        self.account_in(user, Currency::COP, units).await
    }

    /// The account's opening balance and its balance, as stored.
    pub async fn balances(&self, id: AccountId) -> (Option<Decimal>, Decimal) {
        sqlx::query_as("SELECT opening_balance, balance FROM barras.accounts WHERE id = $1")
            .bind(id.as_uuid())
            .fetch_one(&mut self.connect().await)
            .await
            .unwrap()
    }

    pub async fn balance(&self, id: AccountId) -> Decimal {
        self.balances(id).await.1
    }

    pub async fn assert_adds_up(&self) {
        assert_adds_up(&mut self.connect().await).await;
    }

    /// Returns once `count` sessions of the database wait for a lock.
    pub async fn waiting_for_a_lock(&self, count: i64) {
        let mut watcher = self.connect().await;
        let mut waiting: i64 = 0;
        for _ in 0..500 {
            waiting = sqlx::query_scalar(
                "SELECT count(*) FROM pg_stat_activity \
                 WHERE datname = current_database() AND wait_event_type = 'Lock'",
            )
            .fetch_one(&mut watcher)
            .await
            .unwrap();
            if waiting == count {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(waiting, count, "the sessions waiting for a lock");
    }

    /// Runs `statement`, SQL as written, skipping the repositories: the SQLSTATE and the constraint
    /// of its refusal, or `None` when it passed.
    pub async fn refusal(&self, statement: String) -> Option<(String, String)> {
        let written = sqlx::query(sqlx::AssertSqlSafe(statement))
            .execute(&mut self.connect().await)
            .await;
        let refused = written.err()?;
        let refusal = refused.as_database_error().unwrap();
        Some((
            refusal.code().unwrap().into_owned(),
            refusal.constraint().unwrap_or_default().to_owned(),
        ))
    }
}

/// A URL at which no database answers.
pub fn out_of_reach() -> DatabaseUrl {
    let port = closed_port();
    DatabaseUrl::parse(&format!("postgres://barras:secret@127.0.0.1:{port}/barras")).unwrap()
}

/// Adds up what is stored of every account and compares: each balance is its opening one plus all
/// that moved it, and an account that something moved has an opening one.
pub async fn assert_adds_up(connection: &mut PgConnection) {
    let adrift: Vec<(Uuid, Option<Decimal>, Decimal, Decimal)> = sqlx::query_as(
        "WITH moved (account_id, net) AS ( \
             SELECT account_id, CASE kind WHEN 'income' THEN amount ELSE -amount END \
             FROM barras.transactions \
             UNION ALL SELECT from_account_id, -sent FROM barras.transfers \
             UNION ALL SELECT to_account_id, received FROM barras.transfers \
             UNION ALL \
             SELECT account_id, \
                    CASE WHEN kind IN ('sell', 'withdrawal') THEN account_amount \
                         ELSE -account_amount END \
             FROM barras.investment_movements WHERE account_id IS NOT NULL \
         ) \
         SELECT a.id, a.opening_balance, a.balance, COALESCE(sum(m.net), 0) \
         FROM barras.accounts a LEFT JOIN moved m ON m.account_id = a.id \
         GROUP BY a.id \
         HAVING a.balance <> COALESCE(a.opening_balance, a.balance) + COALESCE(sum(m.net), 0) \
             OR (a.opening_balance IS NULL AND count(m.net) > 0)",
    )
    .fetch_all(connection)
    .await
    .unwrap();
    assert_eq!(adrift, []);
}

/// Locks held by a session of the test's own until it lets them go.
pub struct Held(PgConnection);

impl Held {
    /// Holds the rows `statement` locks, which takes `ids` as its `$1`.
    pub async fn on(ledger: &Ledger, statement: &str, ids: &[Uuid]) -> Self {
        let mut held = Self(ledger.connect().await);
        sqlx::raw_sql("BEGIN").execute(&mut held.0).await.unwrap();
        held.run(statement, ids).await;
        held
    }

    pub async fn accounts(ledger: &Ledger, ids: &[AccountId]) -> Self {
        let ids: Vec<Uuid> = ids.iter().map(|id| id.as_uuid()).collect();
        let statement = "SELECT FROM barras.accounts WHERE id = ANY($1) FOR UPDATE";
        Self::on(ledger, statement, &ids).await
    }

    /// The purge's first step: the person's row.
    pub async fn person(ledger: &Ledger, user: UserId) -> Self {
        let statement = "SELECT FROM barras.users WHERE id = ANY($1) FOR UPDATE";
        Self::on(ledger, statement, &[user.as_uuid()]).await
    }

    /// The lock under which the person's records of `namespace` are counted, its key in hexadecimal.
    pub async fn count(ledger: &Ledger, namespace: &str, user: UserId) -> Self {
        let statement = format!(
            "SELECT pg_advisory_xact_lock('x{namespace}'::bit(32)::int, \
                 ('x' || right(id::text, 8))::bit(32)::int) FROM unnest($1) AS id"
        );
        Self::on(ledger, &statement, &[user.as_uuid()]).await
    }

    pub async fn run(&mut self, statement: &str, ids: &[Uuid]) {
        let run = sqlx::query(sqlx::AssertSqlSafe(statement.to_owned())).bind(ids);
        run.execute(&mut self.0).await.unwrap();
    }

    /// The rest of the purge of the person held, which fails at once when another session holds a
    /// row of theirs in one of `tables`, as a write that waits for the person must not.
    pub async fn purge(mut self, user: UserId, tables: &[&str]) {
        for table in tables {
            let free =
                format!("SELECT FROM barras.{table} WHERE user_id = ANY($1) FOR UPDATE NOWAIT");
            self.run(&free, &[user.as_uuid()]).await;
        }
        let person = "DELETE FROM barras.users WHERE id = ANY($1)";
        self.run(person, &[user.as_uuid()]).await;
        self.release().await;
    }

    pub async fn release(mut self) {
        sqlx::raw_sql("COMMIT").execute(&mut self.0).await.unwrap();
    }
}

pub fn code<T>(answer: &Result<T, CapitalError>) -> Option<&'static str> {
    answer.as_ref().err().map(AppError::code)
}

/// A time `minutes` after a fixed one, in whole seconds, which Postgres keeps exactly.
pub fn at(minutes: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap() + Duration::minutes(minutes)
}

pub fn units(units: i64) -> Decimal {
    Decimal::from(units)
}
