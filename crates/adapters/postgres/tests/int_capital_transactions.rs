//! A person's income and expenses, against a real Postgres in a container of each test's own: each
//! write kept with the balances it changes; writes that meet on one account, on two crossed, on one
//! transaction, beside a hand correction and beside an archive, each made to wait for the other,
//! after which every balance is still its opening one and the transactions stored; the bounds; the
//! list by month in the person's zone, by kind, category and account, a page at a time; another
//! person's account, category and transaction found by none; the CHECKs, equal to the catalogs in
//! code and to the rule of `Note`; and every failure the one code of an outage.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

use std::num::NonZeroU32;

use barras_adapter_postgres::{
    CapitalAccountRepository, CapitalCategoryRepository, CapitalTransactionRepository, DatabaseUrl,
    Pools, migrate,
};
use barras_capital::domain::account::{Account, AccountChange, AccountId, NewAccount};
use barras_capital::domain::account_kind::AccountKind;
use barras_capital::domain::amount::Amount;
use barras_capital::domain::balance::{Balance, EnteredBalance};
use barras_capital::domain::category::{CategoryId, NewCategory};
use barras_capital::domain::category_choice::{CategoryChoice, CategoryFilter, DefaultCategory};
use barras_capital::domain::errors::CapitalError;
use barras_capital::domain::income_category::IncomeCategory;
use barras_capital::domain::name::Name;
use barras_capital::domain::note::Note;
use barras_capital::domain::transaction::{
    MonthInZone, Transaction, TransactionDetails, TransactionFilter, TransactionId, TransactionKey,
};
use barras_capital::domain::transaction_kind::TransactionKind::{self, Expense, Income};
use barras_capital::ports::{AccountStore, CategoryStore, TransactionRecorded, TransactionStore};
use barras_kernel::fixed_code::FixedCode;
use barras_kernel::{AppError, Currency, ExpenseCategory, Month, PageLimit, TimeZone, UserId};
use barras_testkit::{PostgresContainer, closed_port, repository_file};
use rust_decimal::Decimal;
use sqlx::{Connection, PgConnection};
use time::macros::datetime;
use time::{Duration, OffsetDateTime};
use tokio::task::{JoinHandle, JoinSet};
use uuid::Uuid;

type Written = Result<TransactionRecorded, CapitalError>;

struct Stored {
    container: PostgresContainer,
    accounts: CapitalAccountRepository,
    categories: CapitalCategoryRepository,
    transactions: CapitalTransactionRepository,
}

impl Stored {
    async fn start() -> Self {
        let container = PostgresContainer::start().await;
        let url = DatabaseUrl::parse(container.url()).unwrap();
        migrate(&url).await.unwrap();
        // Ten connections, so that ten writes at once each hold one and meet at the locks.
        let pools = Pools::new("barras-api", &url, &url, NonZeroU32::new(10).unwrap());
        Self {
            accounts: CapitalAccountRepository::new(&pools),
            categories: CapitalCategoryRepository::new(&pools),
            transactions: CapitalTransactionRepository::new(&pools),
            container,
        }
    }

    async fn connect(&self) -> PgConnection {
        PgConnection::connect(self.container.url()).await.unwrap()
    }

    /// A person with nothing else.
    async fn user(&self, n: u128) -> UserId {
        let id = Uuid::from_u128(0x0190_0000_0000_7000_8000_0000_0000_0000 + n);
        sqlx::query(
            "INSERT INTO barras.users (id, email, role, created_at) \
             VALUES ($1, $2, 'trader', now())",
        )
        .bind(id)
        .bind(format!("person{n}@example.com"))
        .execute(&mut self.connect().await)
        .await
        .unwrap();
        UserId::from_uuid(id)
    }

    /// An account of the person's that opens with `units` of `currency`.
    async fn account_in(&self, user: UserId, currency: Currency, units: i64) -> AccountId {
        let new = NewAccount {
            id: AccountId::generate(),
            name: Name::parse("Billetera").unwrap(),
            kind: AccountKind::Cash,
            institution: None,
            currency,
            balance: EnteredBalance::new(Decimal::from(units)).unwrap(),
        };
        self.accounts.create(user, new, at(0)).await.unwrap().id
    }

    async fn account(&self, user: UserId, units: i64) -> AccountId {
        self.account_in(user, Currency::COP, units).await
    }

    async fn category(&self, user: UserId, kind: TransactionKind, text: &str) -> CategoryId {
        let new = NewCategory {
            id: CategoryId::generate(),
            kind,
            name: Name::parse(text).unwrap(),
        };
        self.categories.create(user, new, at(0)).await.unwrap().id
    }

    async fn record(&self, user: UserId, details: TransactionDetails) -> Written {
        let id = TransactionId::generate();
        self.transactions.record(user, id, details, at(1)).await
    }

    async fn add(&self, user: UserId, details: TransactionDetails) -> Transaction {
        self.record(user, details).await.unwrap().transaction
    }

    async fn edit(&self, user: UserId, id: TransactionId, details: TransactionDetails) -> Written {
        self.transactions.edit(user, id, details, at(2)).await
    }

    /// A write that goes on while the test does.
    fn recording(&self, user: UserId, details: TransactionDetails) -> JoinHandle<Written> {
        let transactions = self.transactions.clone();
        let id = TransactionId::generate();
        tokio::spawn(async move { transactions.record(user, id, details, at(2)).await })
    }

    fn editing(
        &self,
        user: UserId,
        id: TransactionId,
        details: TransactionDetails,
    ) -> JoinHandle<Written> {
        let transactions = self.transactions.clone();
        tokio::spawn(async move { transactions.edit(user, id, details, at(2)).await })
    }

    fn deleting(
        &self,
        user: UserId,
        id: TransactionId,
    ) -> JoinHandle<Result<Account, CapitalError>> {
        let transactions = self.transactions.clone();
        tokio::spawn(async move { transactions.delete(user, id, at(2)).await })
    }

    /// Gives `account` of `user` `count` incomes of 1 more, skipping the repository.
    async fn fill(&self, user: UserId, account: AccountId, count: i32) {
        sqlx::query(
            "INSERT INTO barras.transactions \
                 (id, user_id, account_id, kind, amount, category_code, occurred_at, created_at, \
                  updated_at) \
             SELECT uuidv7(), $1, $2, 'income', 1, 'other', now() - n * interval '1 minute', \
                    now(), now() \
             FROM generate_series(1, $3) AS n",
        )
        .bind(user.as_uuid())
        .bind(account.as_uuid())
        .bind(count)
        .execute(&mut self.connect().await)
        .await
        .unwrap();
    }

    async fn list(&self, user: UserId, filter: TransactionFilter) -> Vec<TransactionId> {
        let page = self
            .transactions
            .list(user, filter, PageLimit::new(50).unwrap(), None);
        let items = page.await.unwrap().items;
        items
            .into_iter()
            .map(|transaction| transaction.id)
            .collect()
    }

    /// The account's opening balance and its balance, as stored.
    async fn balances(&self, id: AccountId) -> (Option<Decimal>, Decimal) {
        sqlx::query_as("SELECT opening_balance, balance FROM barras.accounts WHERE id = $1")
            .bind(id.as_uuid())
            .fetch_one(&mut self.connect().await)
            .await
            .unwrap()
    }

    async fn balance(&self, id: AccountId) -> Decimal {
        self.balances(id).await.1
    }

    /// Adds the stored transactions of every account and compares: each balance is its opening
    /// one plus its income less its expenses, and an account never opened by one has none.
    async fn assert_adds_up(&self) {
        let adrift: Vec<(Uuid, Option<Decimal>, Decimal, Decimal, i64)> = sqlx::query_as(
            "SELECT a.id, a.opening_balance, a.balance, \
                    COALESCE(sum(CASE t.kind WHEN 'income' THEN t.amount ELSE -t.amount END), 0), \
                    count(t.id) \
             FROM barras.accounts a LEFT JOIN barras.transactions t ON t.account_id = a.id \
             GROUP BY a.id \
             HAVING a.balance <> COALESCE(a.opening_balance, a.balance) \
                        + COALESCE(sum(CASE t.kind WHEN 'income' THEN t.amount ELSE -t.amount END), 0) \
                 OR (a.opening_balance IS NULL AND count(t.id) > 0)",
        )
        .fetch_all(&mut self.connect().await)
        .await
        .unwrap();
        assert_eq!(adrift, []);
    }

    /// Returns once `count` sessions of the database wait for a lock.
    async fn waiting_for_a_lock(&self, count: i64) {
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

    /// Writes a transaction of `account` with one column of it set to `value`, SQL as written,
    /// skipping the repository; answers the SQLSTATE and the constraint of its refusal, or `None`
    /// when it passed.
    async fn insert(
        &self,
        user: UserId,
        account: AccountId,
        column: &str,
        value: &str,
    ) -> Option<(String, String)> {
        let mut values = [
            ("kind", "'expense'"),
            ("amount", "1"),
            ("category_code", "'other'"),
            ("category_id", "NULL"),
            ("occurred_at", "now()"),
            ("note", "NULL"),
        ];
        for one in &mut values {
            if one.0 == column {
                one.1 = value;
            }
        }
        let [kind, amount, code, id, occurred_at, note] = values.map(|(_, value)| value);
        let statement = format!(
            "INSERT INTO barras.transactions \
                 (id, user_id, account_id, kind, amount, category_code, category_id, occurred_at, \
                  note, created_at, updated_at) \
             VALUES (uuidv7(), '{}', '{}', {kind}, {amount}, {code}, {id}, {occurred_at}, {note}, \
                     now(), now())",
            user.as_uuid(),
            account.as_uuid(),
        );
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

/// A lock a test takes on rows, to hold the writes that meet there until they all wait.
struct Held(PgConnection);

impl Held {
    async fn on(stored: &Stored, statement: &str, ids: &[Uuid]) -> Self {
        let mut connection = stored.connect().await;
        sqlx::raw_sql("BEGIN")
            .execute(&mut connection)
            .await
            .unwrap();
        sqlx::query(sqlx::AssertSqlSafe(statement.to_owned()))
            .bind(ids)
            .execute(&mut connection)
            .await
            .unwrap();
        Self(connection)
    }

    async fn accounts(stored: &Stored, ids: &[AccountId]) -> Self {
        let ids: Vec<Uuid> = ids.iter().map(|id| id.as_uuid()).collect();
        let statement = "SELECT FROM barras.accounts WHERE id = ANY($1) FOR UPDATE";
        Self::on(stored, statement, &ids).await
    }

    async fn transaction(stored: &Stored, id: TransactionId) -> Self {
        let statement = "SELECT FROM barras.transactions WHERE id = ANY($1) FOR UPDATE";
        Self::on(stored, statement, &[id.as_uuid()]).await
    }

    async fn release(mut self) {
        sqlx::raw_sql("COMMIT").execute(&mut self.0).await.unwrap();
    }
}

fn code<T>(answer: &Result<T, CapitalError>) -> Option<&'static str> {
    answer.as_ref().err().map(AppError::code)
}

/// A time `minutes` after a fixed one, in whole seconds, which Postgres keeps exactly.
fn at(minutes: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap() + Duration::minutes(minutes)
}

fn units(units: i64) -> Decimal {
    Decimal::from(units)
}

fn transaction(kind: TransactionKind, account: AccountId, amount: i64) -> TransactionDetails {
    TransactionDetails {
        account,
        amount: Amount::new(units(amount)).unwrap(),
        category: CategoryChoice::Default(DefaultCategory::read(kind, "other").unwrap()),
        occurred_at: at(0),
        note: None,
    }
}

fn income(account: AccountId, amount: i64) -> TransactionDetails {
    transaction(Income, account, amount)
}

fn expense(account: AccountId, amount: i64) -> TransactionDetails {
    transaction(Expense, account, amount)
}

fn own(details: TransactionDetails, id: CategoryId, kind: TransactionKind) -> TransactionDetails {
    let category = CategoryChoice::Own { id, kind };
    TransactionDetails {
        category,
        ..details
    }
}

fn dated(details: TransactionDetails, occurred_at: OffsetDateTime) -> TransactionDetails {
    TransactionDetails {
        occurred_at,
        ..details
    }
}

#[tokio::test]
async fn each_write_is_kept_with_the_balances_it_changes() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let pesos = stored.account(user, 100).await;
    let dollars = stored.account_in(user, Currency::USD, 10).await;
    let pets = stored.category(user, Expense, "Mascotas").await;
    let details = TransactionDetails {
        note: Some(Note::parse("Veterinaria").unwrap()),
        ..own(expense(pesos, 130), pets, Expense)
    };

    let recorded = stored.record(user, details.clone()).await.unwrap();
    assert_eq!(recorded.transaction.details, details);
    assert_eq!(recorded.transaction.currency, Currency::COP);
    let account = recorded.accounts.account;
    assert_eq!(account.balance.amount(), units(-30));
    assert_eq!(
        account.opening_balance.map(Balance::amount),
        Some(units(100))
    );
    assert_eq!(account.updated_at, at(1));
    assert_eq!(stored.balances(pesos).await, (Some(units(100)), units(-30)));

    let id = recorded.transaction.id;
    let edited = stored.edit(user, id, income(dollars, 5)).await.unwrap();
    assert_eq!(edited.transaction.details, income(dollars, 5));
    assert_eq!(edited.transaction.currency, Currency::USD);
    assert_eq!(edited.accounts.left.unwrap().balance.amount(), units(100));
    assert_eq!(stored.balances(pesos).await, (Some(units(100)), units(100)));
    assert_eq!(stored.balances(dollars).await, (Some(units(10)), units(15)));
    stored.assert_adds_up().await;

    let account = stored.transactions.delete(user, id, at(3)).await.unwrap();
    assert_eq!((account.id, account.balance.amount()), (dollars, units(10)));
    assert_eq!(stored.list(user, TransactionFilter::default()).await, []);
    let again = stored.transactions.delete(user, id, at(3)).await;
    assert_eq!(code(&again), Some("TRANSACTION_NOT_FOUND"));
    stored.assert_adds_up().await;
}

#[tokio::test]
async fn ten_writes_at_once_on_one_account_all_count() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let account = stored.account(user, 1_000).await;

    let held = Held::accounts(&stored, &[account]).await;
    let mut writes = JoinSet::new();
    for n in 1..=10 {
        let transactions = stored.transactions.clone();
        let details = if n % 2 == 0 {
            income(account, n)
        } else {
            expense(account, n)
        };
        writes.spawn(async move {
            let id = TransactionId::generate();
            transactions.record(user, id, details, at(1)).await
        });
    }
    stored.waiting_for_a_lock(10).await;
    held.release().await;

    for written in writes.join_all().await {
        assert_eq!(code(&written), None);
    }
    // 2 + 4 + 6 + 8 + 10 less 1 + 3 + 5 + 7 + 9; and the opening balance is what the first found.
    let balances = stored.balances(account).await;
    assert_eq!(balances, (Some(units(1_000)), units(1_005)));
    stored.assert_adds_up().await;
}

#[tokio::test]
async fn edits_that_cross_between_two_accounts_never_wait_in_a_circle() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let one = stored.account(user, 100).await;
    let two = stored.account(user, 100).await;
    let leaves_one = stored.add(user, expense(one, 10)).await.id;
    let leaves_two = stored.add(user, expense(two, 30)).await.id;

    // Held both, so that each edit waits at the first account it takes: had each taken its own
    // first, both would get one, then wait for the other's.
    let held = Held::accounts(&stored, &[one, two]).await;
    let first = stored.editing(user, leaves_one, expense(two, 10));
    let second = stored.editing(user, leaves_two, expense(one, 30));
    stored.waiting_for_a_lock(2).await;
    held.release().await;

    assert_eq!(code(&first.await.unwrap()), None);
    assert_eq!(code(&second.await.unwrap()), None);
    assert_eq!(stored.balance(one).await, units(70));
    assert_eq!(stored.balance(two).await, units(90));
    stored.assert_adds_up().await;
}

#[tokio::test]
async fn two_edits_of_one_transaction_follow_one_another_across_its_accounts() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let mut accounts = Vec::new();
    for _ in 0..3 {
        accounts.push(stored.account(user, 100).await);
    }
    let id = stored.add(user, expense(accounts[0], 10)).await.id;

    // Each would undo it in the first account had it read the row before it waited for it.
    let held = Held::transaction(&stored, id).await;
    let first = stored.editing(user, id, expense(accounts[1], 20));
    let second = stored.editing(user, id, income(accounts[2], 5));
    stored.waiting_for_a_lock(2).await;
    held.release().await;

    assert_eq!(code(&first.await.unwrap()), None);
    assert_eq!(code(&second.await.unwrap()), None);
    stored.assert_adds_up().await;
    let mut balances = Vec::new();
    for account in accounts {
        balances.push(stored.balance(account).await);
    }
    let either = [
        [units(100), units(80), units(100)],
        [units(100), units(100), units(105)],
    ];
    assert!(either.iter().any(|last| balances == last), "{balances:?}");
}

#[tokio::test]
async fn an_edit_and_a_deletion_of_one_transaction_undo_it_once() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    for edit_first in [true, false] {
        let from = stored.account(user, 100).await;
        let to = stored.account(user, 100).await;
        let id = stored.add(user, expense(from, 10)).await.id;

        let held = Held::transaction(&stored, id).await;
        let (edit, delete);
        if edit_first {
            edit = stored.editing(user, id, expense(to, 20));
            stored.waiting_for_a_lock(1).await;
            delete = stored.deleting(user, id);
        } else {
            delete = stored.deleting(user, id);
            stored.waiting_for_a_lock(1).await;
            edit = stored.editing(user, id, expense(to, 20));
        }
        stored.waiting_for_a_lock(2).await;
        held.release().await;

        // The deletion always finds it; the edit does only when it comes first.
        assert_eq!(code(&delete.await.unwrap()), None);
        let edited = code(&edit.await.unwrap());
        assert!(
            [None, Some("TRANSACTION_NOT_FOUND")].contains(&edited),
            "{edited:?}"
        );
        assert_eq!(stored.list(user, TransactionFilter::default()).await, []);
        assert_eq!(stored.balance(from).await, units(100));
        assert_eq!(stored.balance(to).await, units(100));
        stored.assert_adds_up().await;
    }
}

#[tokio::test]
async fn a_write_beside_a_hand_correction_keeps_both() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let account = stored.account(user, 100).await;
    stored.add(user, expense(account, 10)).await;

    let held = Held::accounts(&stored, &[account]).await;
    let write = stored.recording(user, expense(account, 5));
    stored.waiting_for_a_lock(1).await;
    let accounts = stored.accounts.clone();
    let correction = tokio::spawn(async move {
        let change = AccountChange {
            name: Name::parse("Billetera").unwrap(),
            institution: None,
            balance: Some(EnteredBalance::new(units(500)).unwrap()),
        };
        accounts.update(user, account, change, at(2)).await
    });
    stored.waiting_for_a_lock(2).await;
    held.release().await;

    assert_eq!(code(&write.await.unwrap()), None);
    assert_eq!(code(&correction.await.unwrap()), None);
    // 500 when the correction came last, and 495 when the write did.
    let balance = stored.balance(account).await;
    assert!([units(500), units(495)].contains(&balance), "{balance}");
    stored.assert_adds_up().await;
}

#[tokio::test]
async fn a_write_beside_the_archive_of_its_account_is_in_it_or_refused() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    for write_first in [true, false] {
        let account = stored.account(user, 0).await;
        let held = Held::accounts(&stored, &[account]).await;
        let accounts = stored.accounts.clone();
        let archiving = async move { accounts.archive(user, account, at(2)).await };
        let (write, archive);
        if write_first {
            write = stored.recording(user, income(account, 5));
            stored.waiting_for_a_lock(1).await;
            archive = tokio::spawn(archiving);
        } else {
            archive = tokio::spawn(archiving);
            stored.waiting_for_a_lock(1).await;
            write = stored.recording(user, income(account, 5));
        }
        stored.waiting_for_a_lock(2).await;
        held.release().await;

        let codes = (code(&write.await.unwrap()), code(&archive.await.unwrap()));
        let allowed = [
            (None, Some("ACCOUNT_NOT_EMPTY")),
            (Some("ACCOUNT_NOT_FOUND"), None),
        ];
        assert!(allowed.contains(&codes), "{codes:?}");
        stored.assert_adds_up().await;
    }
}

#[tokio::test]
async fn a_write_that_waits_for_the_archive_of_its_category_finds_none() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let account = stored.account(user, 100).await;
    let pets = stored.category(user, Expense, "Mascotas").await;
    let archived = "UPDATE barras.categories SET archived_at = now() WHERE id = ANY($1)";

    let held = Held::on(&stored, archived, &[pets.as_uuid()]).await;
    let write = stored.recording(user, own(expense(account, 5), pets, Expense));
    stored.waiting_for_a_lock(1).await;
    held.release().await;

    assert_eq!(code(&write.await.unwrap()), Some("CATEGORY_NOT_FOUND"));
    assert_eq!(stored.balances(account).await, (None, units(100)));
    stored.assert_adds_up().await;
}

#[tokio::test]
async fn the_archive_of_a_category_waits_for_the_write_that_takes_it() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let account = stored.account(user, 100).await;
    let pets = stored.category(user, Expense, "Mascotas").await;
    // The write holds the category and waits to store its transaction, which the lock on the
    // whole table keeps out.
    let table = "LOCK TABLE barras.transactions IN SHARE MODE";
    let mut holder = stored.connect().await;
    sqlx::raw_sql("BEGIN").execute(&mut holder).await.unwrap();
    sqlx::raw_sql(table).execute(&mut holder).await.unwrap();
    let write = stored.recording(user, own(expense(account, 5), pets, Expense));
    stored.waiting_for_a_lock(1).await;
    let categories = stored.categories.clone();
    let archive = tokio::spawn(async move { categories.archive(user, pets, at(2)).await });
    stored.waiting_for_a_lock(2).await;
    sqlx::raw_sql("COMMIT").execute(&mut holder).await.unwrap();

    assert_eq!(code(&write.await.unwrap()), None);
    assert_eq!(code(&archive.await.unwrap()), None);
    stored.assert_adds_up().await;
}

// The purge holds the person first, then reaches the accounts and their transactions. A write that
// held a row of either while it waited would leave each waiting for the other.
#[tokio::test]
async fn a_write_waits_for_who_holds_the_person_with_nothing_the_purge_reaches() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let account = stored.account(user, 100).await;
    let edited = stored.add(user, expense(account, 5)).await.id;
    let deleted = stored.add(user, expense(account, 6)).await.id;
    let person = "SELECT FROM barras.users WHERE id = ANY($1) FOR UPDATE";
    let mut purge = Held::on(&stored, person, &[user.as_uuid()]).await;

    let record = stored.recording(user, expense(account, 7));
    let edit = stored.editing(user, edited, expense(account, 8));
    let delete = stored.deleting(user, deleted);
    stored.waiting_for_a_lock(3).await;
    for rows in ["transactions", "accounts"] {
        let free = format!("SELECT FROM barras.{rows} WHERE user_id = $1 FOR UPDATE NOWAIT");
        sqlx::query(sqlx::AssertSqlSafe(free))
            .bind(user.as_uuid())
            .execute(&mut purge.0)
            .await
            .unwrap();
    }
    sqlx::query("DELETE FROM barras.users WHERE id = $1")
        .bind(user.as_uuid())
        .execute(&mut purge.0)
        .await
        .unwrap();
    purge.release().await;

    assert_eq!(code(&record.await.unwrap()), Some("ACCOUNT_NOT_FOUND"));
    assert_eq!(code(&edit.await.unwrap()), Some("TRANSACTION_NOT_FOUND"));
    assert_eq!(code(&delete.await.unwrap()), Some("TRANSACTION_NOT_FOUND"));
}

#[tokio::test]
async fn a_person_at_the_limit_records_no_more_and_a_deletion_makes_room() {
    let stored = Stored::start().await;
    let (user, other) = (stored.user(1).await, stored.user(2).await);
    let account = stored.account(user, 0).await;
    let first = stored.add(user, income(account, 1)).await.id;
    stored.fill(user, account, 99_998).await;

    let last = stored.record(user, income(account, 1)).await;
    let refused = stored.record(user, income(account, 1)).await;

    assert_eq!(code(&last), None);
    assert_eq!(code(&refused), Some("TRANSACTION_LIMIT_REACHED"));
    // An edit adds none, and another person has a limit of their own.
    let edited = stored.edit(user, first, income(account, 2)).await;
    assert_eq!(code(&edited), None);
    let theirs = stored.account(other, 0).await;
    assert_eq!(code(&stored.record(other, income(theirs, 1)).await), None);
    stored
        .transactions
        .delete(user, first, at(3))
        .await
        .unwrap();
    assert_eq!(code(&stored.record(user, income(account, 1)).await), None);
}

/// The time Postgres says it took to count what `user` has, as a record does.
async fn time_to_count(connection: &mut PgConnection, user: UserId) -> (f64, String) {
    let plan: Vec<String> = sqlx::query_scalar(
        "EXPLAIN (ANALYZE, BUFFERS) SELECT count(*) FROM barras.transactions WHERE user_id = $1",
    )
    .bind(user.as_uuid())
    .fetch_all(connection)
    .await
    .unwrap();
    let line = plan
        .iter()
        .find_map(|line| line.strip_prefix("Execution Time: "));
    let time = line.unwrap().trim_end_matches(" ms").parse().unwrap();
    (time, plan.join("\n"))
}

// Among the transactions of others, as a database that has lived holds them.
#[tokio::test]
async fn the_count_at_the_limit_reads_the_index_alone() {
    let stored = Stored::start().await;
    let (user, other) = (stored.user(1).await, stored.user(2).await);
    for (person, count) in [(user, 100_000), (other, 100_000)] {
        let account = stored.account(person, 0).await;
        stored.fill(person, account, count).await;
    }
    let mut connection = stored.connect().await;

    let (fresh, _) = time_to_count(&mut connection, user).await;
    sqlx::raw_sql("VACUUM (ANALYZE) barras.transactions")
        .execute(&mut connection)
        .await
        .unwrap();
    let (time, plan) = time_to_count(&mut connection, user).await;

    println!("counted in {time} ms, {fresh} ms before the first vacuum\n{plan}");
    assert!(plan.contains("Index Only Scan"), "{plan}");
}

// `infra/README.md` gives the statement for after a rollback, whose code writes `balance` alone.
#[tokio::test]
async fn the_repair_of_the_rollback_makes_every_opening_balance_add_up_again() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let (stale, sound) = (
        stored.account(user, 100).await,
        stored.account(user, 7).await,
    );
    let untouched = stored.account(user, 50).await;
    stored.add(user, income(stale, 30)).await;
    stored.add(user, expense(stale, 10)).await;
    let gone = stored.add(user, expense(sound, 4)).await.id;
    stored.transactions.delete(user, gone, at(2)).await.unwrap();
    sqlx::query("UPDATE barras.accounts SET balance = 500 WHERE id = $1")
        .bind(stale.as_uuid())
        .execute(&mut stored.connect().await)
        .await
        .unwrap();
    let guide = std::fs::read_to_string(repository_file("infra/README.md")).unwrap();
    let (_, from) = guide.split_once("<<'SQL'\n").unwrap();
    let (repair, _) = from.split_once("\nSQL\n").unwrap();

    stored.container.psql_script(repair, &[]);

    assert_eq!(stored.balances(stale).await, (Some(units(480)), units(500)));
    assert_eq!(stored.balances(sound).await, (Some(units(7)), units(7)));
    assert_eq!(stored.balances(untouched).await, (None, units(50)));
    stored.assert_adds_up().await;
}

#[tokio::test]
async fn a_balance_past_either_bound_is_refused_and_nothing_is_written() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let account = stored.account(user, 0).await;
    let kept = stored.add(user, income(account, 1)).await;
    for (sign, further, back) in [("", Income, Expense), ("-", Expense, Income)] {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE barras.accounts SET balance = {sign}999999999999999999.99, \
                 opening_balance = {sign}999999999999999999.99"
        )))
        .execute(&mut stored.connect().await)
        .await
        .unwrap();
        let before = stored.balances(account).await;

        let refused = stored.record(user, transaction(further, account, 1)).await;
        assert_eq!(code(&refused), Some("BALANCE_OUT_OF_RANGE"));
        let more = match further {
            Income => income(account, 2),
            Expense => expense(account, 1),
        };
        let refused = stored.edit(user, kept.id, more).await;
        assert_eq!(code(&refused), Some("BALANCE_OUT_OF_RANGE"));

        assert_eq!(stored.balances(account).await, before);
        let all = stored.list(user, TransactionFilter::default()).await;
        assert_eq!(all, [kept.id]);
        let within = stored.record(user, transaction(back, account, 1)).await;
        let within = within.unwrap().transaction.id;
        stored
            .transactions
            .delete(user, within, at(3))
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn what_is_not_the_person_s_is_found_by_no_write_and_changes_nothing() {
    let stored = Stored::start().await;
    let (user, other) = (stored.user(1).await, stored.user(2).await);
    let mine = stored.account(user, 100).await;
    let theirs = stored.account(other, 100).await;
    let their_pets = stored.category(other, Expense, "Mascotas").await;
    let archived = stored.account(user, 0).await;
    let of_archived = stored.add(user, expense(archived, 1)).await.id;
    let undo = stored.add(user, income(archived, 1)).await.id;
    stored
        .accounts
        .archive(user, archived, at(1))
        .await
        .unwrap();
    let my_own = stored.add(user, expense(mine, 1)).await.id;
    let their_own = stored.add(other, expense(theirs, 1)).await.id;

    for account in [theirs, archived, AccountId::generate()] {
        let recorded = stored.record(user, expense(account, 1)).await;
        assert_eq!(code(&recorded), Some("ACCOUNT_NOT_FOUND"));
        let moved = stored.edit(user, my_own, expense(account, 1)).await;
        assert_eq!(code(&moved), Some("ACCOUNT_NOT_FOUND"));
    }
    for id in [of_archived, undo] {
        let moved = stored.edit(user, id, expense(mine, 1)).await;
        assert_eq!(code(&moved), Some("ACCOUNT_NOT_FOUND"));
        let deleted = stored.transactions.delete(user, id, at(2)).await;
        assert_eq!(code(&deleted), Some("ACCOUNT_NOT_FOUND"));
    }
    for category in [their_pets, CategoryId::generate()] {
        let details = own(expense(mine, 1), category, Expense);
        let recorded = stored.record(user, details.clone()).await;
        assert_eq!(code(&recorded), Some("CATEGORY_NOT_FOUND"));
        let edited = stored.edit(user, my_own, details).await;
        assert_eq!(code(&edited), Some("CATEGORY_NOT_FOUND"));
    }
    for id in [their_own, TransactionId::generate()] {
        let edited = stored.edit(user, id, expense(mine, 1)).await;
        assert_eq!(code(&edited), Some("TRANSACTION_NOT_FOUND"));
        let deleted = stored.transactions.delete(user, id, at(2)).await;
        assert_eq!(code(&deleted), Some("TRANSACTION_NOT_FOUND"));
    }

    assert_eq!(stored.balance(mine).await, units(99));
    assert_eq!(stored.balance(theirs).await, units(99));
    stored.assert_adds_up().await;
}

#[tokio::test]
async fn a_category_archived_since_is_kept_by_an_edit_and_never_taken_anew() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let account = stored.account(user, 100).await;
    let pets = stored.category(user, Expense, "Mascotas").await;
    let with_it = own(expense(account, 1), pets, Expense);
    let has_it = stored.add(user, with_it.clone()).await.id;
    let lacks_it = stored.add(user, expense(account, 1)).await.id;
    // Of the wrong kind while it is active, too.
    let turned = own(income(account, 1), pets, Income);
    let refused = stored.record(user, turned.clone()).await;
    assert_eq!(code(&refused), Some("CATEGORY_NOT_FOUND"));
    stored.categories.archive(user, pets, at(1)).await.unwrap();

    let kept = stored.edit(user, has_it, own(expense(account, 9), pets, Expense));
    assert_eq!(code(&kept.await), None);
    for (id, details) in [(has_it, turned), (lacks_it, with_it)] {
        let refused = stored.edit(user, id, details).await;
        assert_eq!(code(&refused), Some("CATEGORY_NOT_FOUND"));
    }
    stored.assert_adds_up().await;
}

#[tokio::test]
async fn the_list_goes_newest_first_then_by_id_a_page_at_a_time() {
    let stored = Stored::start().await;
    let (user, other) = (stored.user(1).await, stored.user(2).await);
    let account = stored.account(user, 0).await;
    let theirs = stored.account(other, 0).await;
    stored.add(other, income(theirs, 1)).await;
    let mut expected = Vec::new();
    for minutes in [-2, -1, -2, -3, -2] {
        let details = dated(income(account, 1), at(minutes));
        expected.push(stored.add(user, details).await);
    }
    expected.sort_by_key(|one| std::cmp::Reverse(TransactionKey::of(one)));

    let limit = PageLimit::new(2).unwrap();
    let (mut given, mut after) = (Vec::new(), None);
    for goes_on in [true, true, false] {
        let page = stored
            .transactions
            .list(user, TransactionFilter::default(), limit, after);
        let page = page.await.unwrap();
        given.extend(page.items);
        assert_eq!(page.next.is_some(), goes_on);
        after = page
            .next
            .map(|next| TransactionKey::decode(next.as_str()).unwrap());
    }

    assert_eq!(given, expected);
}

#[tokio::test]
async fn a_month_runs_between_two_midnights_of_the_zone_whatever_its_clocks_do() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let account = stored.account(user, 0).await;
    let microsecond = Duration::MICROSECOND;
    // The first instants of a month and of the next: Bogotá has no summer time; Santiago's clocks
    // go from UTC-4 to UTC-3 within September; UTC's last month ends the calendar's year.
    for (zone, month, start, end) in [
        (
            "America/Bogota",
            "2026-02",
            datetime!(2026-02-01 05:00 UTC),
            datetime!(2026-03-01 05:00 UTC),
        ),
        (
            "America/Santiago",
            "2026-09",
            datetime!(2026-09-01 04:00 UTC),
            datetime!(2026-10-01 03:00 UTC),
        ),
        (
            "UTC",
            "2025-12",
            datetime!(2025-12-01 00:00 UTC),
            datetime!(2026-01-01 00:00 UTC),
        ),
    ] {
        let mut ids = Vec::new();
        for occurred_at in [start - microsecond, start, end - microsecond, end] {
            let details = dated(income(account, 1), occurred_at);
            ids.push(stored.add(user, details).await.id);
        }
        let filter = TransactionFilter {
            month: Some(MonthInZone {
                month: Month::parse(month).unwrap(),
                zone: TimeZone::parse(zone).unwrap(),
            }),
            ..TransactionFilter::default()
        };
        assert_eq!(stored.list(user, filter).await, [ids[2], ids[1]], "{zone}");
    }
    // The ends of what a month may name answer too, with nothing in them.
    for month in ["0000-01", "0001-01", "9999-12"] {
        let filter = TransactionFilter {
            month: Some(MonthInZone {
                month: Month::parse(month).unwrap(),
                zone: TimeZone::DEFAULT,
            }),
            ..TransactionFilter::default()
        };
        assert_eq!(stored.list(user, filter).await, [], "{month}");
    }
}

#[tokio::test]
async fn the_filters_add_up_and_one_that_names_what_is_not_the_person_s_finds_none() {
    let stored = Stored::start().await;
    let (user, other) = (stored.user(1).await, stored.user(2).await);
    let one = stored.account(user, 5).await;
    let two = stored.account(user, 0).await;
    let pets = stored.category(user, Expense, "Mascotas").await;
    let unused = stored.category(user, Expense, "Regalos").await;
    let theirs = stored.account(other, 0).await;
    let their_pets = stored.category(other, Expense, "Mascotas").await;
    stored
        .add(other, own(expense(theirs, 1), their_pets, Expense))
        .await;
    let pet = dated(own(expense(one, 5), pets, Expense), at(-1));
    let pet = stored.add(user, pet).await.id;
    let rest = stored.add(user, dated(expense(two, 1), at(-2))).await.id;
    let gain = stored.add(user, dated(income(two, 1), at(-3))).await.id;
    // Archived since, and theirs still.
    stored.categories.archive(user, pets, at(2)).await.unwrap();
    stored.accounts.archive(user, one, at(2)).await.unwrap();
    let all = TransactionFilter::default;
    let other_code = || Some(CategoryFilter::code(None, "other").unwrap());

    for (filter, expected) in [
        (all(), vec![pet, rest, gain]),
        (
            TransactionFilter {
                kind: Some(Income),
                ..all()
            },
            vec![gain],
        ),
        (
            TransactionFilter {
                account: Some(one),
                ..all()
            },
            vec![pet],
        ),
        (
            TransactionFilter {
                category: Some(CategoryFilter::Own(pets)),
                ..all()
            },
            vec![pet],
        ),
        (
            TransactionFilter {
                category: Some(CategoryFilter::Own(unused)),
                ..all()
            },
            vec![],
        ),
        (
            TransactionFilter {
                category: other_code(),
                ..all()
            },
            vec![rest, gain],
        ),
        (
            TransactionFilter {
                category: other_code(),
                kind: Some(Expense),
                account: Some(two),
                ..all()
            },
            vec![rest],
        ),
    ] {
        assert_eq!(
            stored.list(user, filter.clone()).await,
            expected,
            "{filter:?}"
        );
    }

    let limit = PageLimit::DEFAULT;
    for account in [theirs, AccountId::generate()] {
        let filter = TransactionFilter {
            account: Some(account),
            ..all()
        };
        let refused = stored.transactions.list(user, filter, limit, None).await;
        assert_eq!(code(&refused), Some("ACCOUNT_NOT_FOUND"));
    }
    for category in [their_pets, CategoryId::generate()] {
        let filter = TransactionFilter {
            category: Some(CategoryFilter::Own(category)),
            ..all()
        };
        let refused = stored.transactions.list(user, filter, limit, None).await;
        assert_eq!(code(&refused), Some("CATEGORY_NOT_FOUND"));
    }
}

#[tokio::test]
async fn the_table_takes_what_the_domain_does_and_nothing_else() {
    let stored = Stored::start().await;
    let (user, other) = (stored.user(1).await, stored.user(2).await);
    let account = stored.account(user, 0).await;
    let theirs = stored.account(other, 0).await;
    let their_pets = stored.category(other, Expense, "Mascotas").await;

    // Every code of both catalogs, and those of one kind alone never of the other.
    let incomes = IncomeCategory::ALL.iter().map(|one| one.code());
    let expenses = ExpenseCategory::ALL.iter().map(|one| one.code());
    for (kind, codes) in [
        (Income, incomes.collect::<Vec<_>>()),
        (Expense, expenses.collect()),
    ] {
        for code in codes {
            let category = DefaultCategory::read(kind, code).unwrap();
            let details = TransactionDetails {
                category: CategoryChoice::Default(category),
                ..transaction(kind, account, 1)
            };
            assert_eq!(
                self::code(&stored.record(user, details).await),
                None,
                "{code}"
            );
        }
    }
    let longest = stored.insert(user, account, "note", "repeat('ñ', 200)");
    assert_eq!(longest.await, None);

    let check = "23514";
    for (column, value, constraint) in [
        // Of no catalog, so its category fits none: Postgres names the first of the two.
        (
            "kind",
            "'transfer'",
            "transactions_category_code_fits_kind_check",
        ),
        ("kind", "'income'", ""),
        ("amount", "0", "transactions_amount_check"),
        ("amount", "-1", "transactions_amount_check"),
        ("amount", "'NaN'", "transactions_amount_check"),
        ("category_code", "NULL", "transactions_one_category_check"),
        ("category_id", "uuidv7()", "transactions_one_category_check"),
        (
            "category_code",
            "'salary'",
            "transactions_category_code_fits_kind_check",
        ),
        (
            "category_code",
            "'Mascotas'",
            "transactions_category_code_fits_kind_check",
        ),
        (
            "occurred_at",
            "'1899-12-31 23:59:59-05'",
            "transactions_occurred_at_check",
        ),
        (
            "occurred_at",
            "'infinity'",
            "transactions_occurred_at_check",
        ),
        ("note", "''", "transactions_note_check"),
        ("note", "' a'", "transactions_note_check"),
        ("note", "E'a\\nb'", "transactions_note_check"),
        ("note", "E'a\\u202Eb'", "transactions_note_check"),
        ("note", "repeat('ñ', 201)", "transactions_note_check"),
    ] {
        let refused = stored.insert(user, account, column, value).await;
        // `other` is a category of both kinds.
        let expected = (!constraint.is_empty()).then(|| (check.to_owned(), constraint.to_owned()));
        assert_eq!(refused, expected, "{column} {value}");
    }

    // Another person's account or category, even past the repository.
    let refused = stored.insert(user, theirs, "amount", "1").await.unwrap();
    assert_eq!(refused.0, "23503");
    let statement = format!(
        "INSERT INTO barras.transactions \
             (id, user_id, account_id, kind, amount, category_id, occurred_at, created_at, \
              updated_at) \
         VALUES (uuidv7(), '{}', '{}', 'expense', 1, '{}', now(), now(), now())",
        user.as_uuid(),
        account.as_uuid(),
        their_pets.as_uuid(),
    );
    let refused = sqlx::query(sqlx::AssertSqlSafe(statement))
        .execute(&mut stored.connect().await)
        .await
        .unwrap_err();
    let refused = refused.as_database_error().and_then(|error| error.code());
    assert_eq!(refused.as_deref(), Some("23503"));
}

#[tokio::test]
async fn a_database_that_does_not_answer_is_the_code_of_an_outage() {
    let url = format!(
        "postgres://barras:barras@127.0.0.1:{}/barras",
        closed_port()
    );
    let url = DatabaseUrl::parse(&url).unwrap();
    let pools = Pools::new("barras-api", &url, &url, NonZeroU32::new(4).unwrap());
    let transactions = CapitalTransactionRepository::new(&pools);
    let user = UserId::from_uuid(Uuid::from_u128(1));
    let id = TransactionId::generate();
    let details = || expense(AccountId::generate(), 1);

    let (list, record, edit, delete) = tokio::join!(
        transactions.list(user, TransactionFilter::default(), PageLimit::DEFAULT, None),
        transactions.record(user, id, details(), at(0)),
        transactions.edit(user, id, details(), at(0)),
        transactions.delete(user, id, at(0)),
    );

    let codes = [code(&list), code(&record), code(&edit), code(&delete)];
    assert_eq!(codes, [Some("CAPITAL_UNAVAILABLE"); 4]);
}
