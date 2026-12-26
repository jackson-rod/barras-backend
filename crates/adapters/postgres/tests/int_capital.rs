//! What capital keeps in Postgres, against a real one in a container of each test's own: a
//! person's accounts, listed oldest first and then by id, their own and active alone; each write
//! deciding inside its transaction as the domain does, on the account as stored: an update's
//! institution judged against the stored kind, an archive refused while the account holds money,
//! another person's account and an archived one found by neither; the limit of 50 held under the
//! person's lock, by ten creates at once too; the CHECKs, equal to the catalogs in code and to the
//! rules of the domain's types; the accounts gone with their person; and every failure the one
//! code of an outage.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

use std::num::NonZeroU32;

use barras_adapter_postgres::{CapitalAccountRepository, DatabaseUrl, Pools, migrate};
use barras_capital::domain::account::{Account, AccountChange, AccountId, NewAccount};
use barras_capital::domain::account_kind::AccountKind;
use barras_capital::domain::balance::Balance;
use barras_capital::domain::claim::Made;
use barras_capital::domain::errors::CapitalError;
use barras_capital::domain::name::Name;
use barras_capital::domain::place::Kept;
use barras_capital::ports::AccountStore;
use barras_capital::testing::account_attempt;
use barras_kernel::currencies::CURRENCIES;
use barras_kernel::fixed_code::FixedCode;
use barras_kernel::{AppError, Currency, Institution, UserId};
use barras_testkit::{PostgresContainer, closed_port};
use rust_decimal::Decimal;
use sqlx::{Connection, PgConnection};
use time::{Duration, OffsetDateTime};
use tokio::task::JoinSet;
use uuid::Uuid;

struct Stored {
    container: PostgresContainer,
    accounts: CapitalAccountRepository,
}

/// Creates the account under an id of its own.
async fn create(
    accounts: &CapitalAccountRepository,
    user: UserId,
    new: NewAccount,
    at: OffsetDateTime,
) -> Result<Account, CapitalError> {
    let made = accounts.create(user, account_attempt(new), at).await;
    made.map(Made::into_record)
}

impl Stored {
    async fn start() -> Self {
        let container = PostgresContainer::start().await;
        let url = DatabaseUrl::parse(container.url()).unwrap();
        migrate(&url).await.unwrap();
        // Ten connections, so that ten creates at once each hold one and meet at the lock.
        let pools = Pools::new("barras-api", &url, &url, NonZeroU32::new(10).unwrap());
        Self {
            accounts: CapitalAccountRepository::new(&pools),
            container,
        }
    }

    async fn connect(&self) -> PgConnection {
        PgConnection::connect(self.container.url()).await.unwrap()
    }

    /// A person with nothing else: no identity, consent or session, whose rows would keep them
    /// from being deleted.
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

    /// `count` empty cash accounts of `user`, written by one statement that skips the repository.
    async fn accounts_of(&self, user: UserId, count: i32) {
        sqlx::query(
            "INSERT INTO barras.accounts \
                 (id, user_id, name, kind, currency, balance, created_at, updated_at) \
             SELECT uuidv7(), $1, 'Cuenta ' || n, 'cash', 'COP', 0, now(), now() \
             FROM generate_series(1, $2) AS n",
        )
        .bind(user.as_uuid())
        .bind(count)
        .execute(&mut self.connect().await)
        .await
        .unwrap();
    }

    /// How many accounts `user` has, archived ones included.
    async fn rows(&self, user: UserId) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM barras.accounts WHERE user_id = $1")
            .bind(user.as_uuid())
            .fetch_one(&mut self.connect().await)
            .await
            .unwrap()
    }

    /// When the account was archived, as stored.
    async fn archived_at(&self, id: AccountId) -> Option<OffsetDateTime> {
        sqlx::query_scalar("SELECT archived_at FROM barras.accounts WHERE id = $1")
            .bind(id.as_uuid())
            .fetch_one(&mut self.connect().await)
            .await
            .unwrap()
    }

    /// Leaves the account at `now` as its transactions would have, from `opening`.
    async fn hold(&self, id: AccountId, opening: Balance, now: Balance) {
        sqlx::query("UPDATE barras.accounts SET opening_balance = $2, balance = $3 WHERE id = $1")
            .bind(id.as_uuid())
            .bind(opening.amount())
            .bind(now.amount())
            .execute(&mut self.connect().await)
            .await
            .unwrap();
    }

    /// Sets a column of every account of `user` to an amount, skipping the repository; answers
    /// the constraint of its refusal, or `None` when it passed.
    async fn set(&self, user: UserId, column: &str, amount: &str) -> Option<(String, String)> {
        let update =
            format!("UPDATE barras.accounts SET {column} = '{amount}'::numeric WHERE user_id = $1");
        let written = sqlx::query(sqlx::AssertSqlSafe(update))
            .bind(user.as_uuid())
            .execute(&mut self.connect().await)
            .await;
        refusal(written.err()?)
    }

    /// Returns once `sessions` sessions of the database wait for a lock, polled from a connection
    /// of its own, which sees each poll afresh.
    async fn waiting_for_a_lock(&self, sessions: i64) {
        let mut watcher = self.connect().await;
        let mut waiting = 0;
        for _ in 0..500 {
            waiting = sqlx::query_scalar(
                "SELECT count(*) FROM pg_stat_activity \
                 WHERE datname = current_database() AND wait_event_type = 'Lock'",
            )
            .fetch_one(&mut watcher)
            .await
            .unwrap();
            if waiting == sessions {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(waiting, sessions, "the sessions waiting for a lock");
    }

    /// Lists `gbp`, a code no currency has, in `barras.currencies`, which takes it only once the
    /// CHECK that keeps a code to `Currency::new`'s shape is gone: so that an account can hold a
    /// currency its type refuses.
    async fn list_a_code_no_currency_has(&self) {
        let mut connection = self.connect().await;
        sqlx::query("ALTER TABLE barras.currencies DROP CONSTRAINT currencies_code_check")
            .execute(&mut connection)
            .await
            .unwrap();
        sqlx::query("INSERT INTO barras.currencies (code, position) VALUES ('gbp', 5)")
            .execute(&mut connection)
            .await
            .unwrap();
    }

    /// Writes an account of `user` with `columns`, skipping the repository; answers the SQLSTATE
    /// and the constraint of its refusal, or `None` when it passed.
    async fn insert(&self, user: UserId, columns: Columns) -> Option<(String, String)> {
        let written = sqlx::query(
            "INSERT INTO barras.accounts \
                 (id, user_id, name, kind, institution, currency, balance, created_at, updated_at) \
             VALUES (uuidv7(), $1, $2, $3, $4, $5, $6, now(), now())",
        )
        .bind(user.as_uuid())
        .bind(columns.name)
        .bind(columns.kind)
        .bind(columns.institution)
        .bind(columns.currency)
        .bind(columns.balance)
        .execute(&mut self.connect().await)
        .await;
        refusal(written.err()?)
    }

    /// Asserts that a write passed and that the person's accounts still read, as every row the
    /// table takes must: a row its mapper refuses would answer 503 to that person for good.
    async fn passed(&self, written: Option<(String, String)>, user: UserId, what: &str) {
        assert_eq!(written, None, "{what}");
        self.accounts.list(user).await.unwrap();
    }
}

/// An account's columns as a write that skips the repository gives them: an empty bank account
/// unless a test changes one.
struct Columns {
    name: String,
    kind: &'static str,
    institution: Option<&'static str>,
    currency: String,
    balance: Decimal,
}

impl Default for Columns {
    fn default() -> Self {
        Self {
            name: "Ahorros".to_owned(),
            kind: "bank",
            institution: Some("bancolombia"),
            currency: "COP".to_owned(),
            balance: Decimal::ZERO,
        }
    }
}

/// The SQLSTATE and the constraint of a statement's refusal.
fn refusal(refused: sqlx::Error) -> Option<(String, String)> {
    let refusal = refused.as_database_error().unwrap();
    Some((
        refusal.code().unwrap().into_owned(),
        refusal.constraint().unwrap().to_owned(),
    ))
}

/// A time `minutes` after a fixed one, in whole seconds, which Postgres keeps exactly.
fn at(minutes: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap() + Duration::minutes(minutes)
}

fn refused_by(constraint: &str) -> Option<(String, String)> {
    Some(("23514".to_owned(), constraint.to_owned()))
}

fn name(text: &str) -> Name {
    Name::parse(text).unwrap()
}

fn balance(cents: i64) -> Balance {
    Balance::new(Decimal::new(cents, 2)).unwrap()
}

/// A new account of `kind` at `institution`, empty, in pesos.
fn opening(kind: AccountKind, institution: Option<Institution>) -> NewAccount {
    NewAccount {
        id: AccountId::generate(),
        name: name("Ahorros"),
        kind,
        institution,
        currency: Currency::COP,
        balance: balance(0),
    }
}

fn bank() -> NewAccount {
    opening(AccountKind::Bank, Some(Institution::Bancolombia))
}

fn cash() -> NewAccount {
    opening(AccountKind::Cash, None)
}

/// The change that leaves `account` as it is.
fn unchanged(account: &Account) -> AccountChange {
    AccountChange {
        name: account.name.clone(),
        institution: account.institution,
        balance: None,
    }
}

#[tokio::test]
async fn the_list_holds_the_person_s_active_accounts_oldest_first_then_by_id() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let other = stored.user(2).await;
    assert_eq!(stored.accounts.list(user).await.unwrap(), []);
    let with_id = |id: u128, new: NewAccount| NewAccount {
        id: AccountId::from_uuid(Uuid::from_u128(id)),
        ..new
    };

    let newest = create(&stored.accounts, user, with_id(1, cash()), at(9))
        .await
        .unwrap();
    let second = create(&stored.accounts, user, with_id(3, bank()), at(0))
        .await
        .unwrap();
    let first = create(&stored.accounts, user, with_id(2, bank()), at(0))
        .await
        .unwrap();
    let archived = create(&stored.accounts, user, cash(), at(1)).await.unwrap();
    stored
        .accounts
        .archive(user, archived.id, at(2))
        .await
        .unwrap();
    let theirs = create(&stored.accounts, other, cash(), at(0))
        .await
        .unwrap();

    assert_eq!(
        stored.accounts.list(user).await.unwrap(),
        [first, second, newest]
    );
    assert_eq!(stored.accounts.list(other).await.unwrap(), [theirs]);
}

#[tokio::test]
async fn a_create_answers_the_account_as_stored_at_the_time_given() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let new = NewAccount {
        name: name("Nómina"),
        currency: Currency::USD,
        balance: balance(1_250_050),
        ..opening(AccountKind::Broker, Some(Institution::Trii))
    };

    let created = create(&stored.accounts, user, new.clone(), at(3))
        .await
        .unwrap();

    assert_eq!(created, new.open(at(3)));
    assert_eq!(stored.accounts.list(user).await.unwrap(), [created]);
}

#[tokio::test]
async fn an_update_writes_the_name_the_institution_and_the_balance_and_moves_the_last_change() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let new = NewAccount {
        currency: Currency::EUR,
        balance: balance(10_000),
        ..opening(AccountKind::Exchange, Some(Institution::Binance))
    };
    let created = create(&stored.accounts, user, new, at(0)).await.unwrap();
    let change = AccountChange {
        name: name("Cripto"),
        institution: Some(Institution::Bitso),
        balance: Some(balance(50)),
    };

    let updated = stored
        .accounts
        .update(user, created.id, change, at(5))
        .await
        .unwrap();

    let expected = Account {
        name: name("Cripto"),
        institution: Some(Institution::Bitso),
        balance: balance(50),
        updated_at: at(5),
        ..created
    };
    assert_eq!(updated, expected);
    assert_eq!(stored.accounts.list(user).await.unwrap(), [expected]);
}

#[tokio::test]
async fn a_correction_moves_the_opening_balance_and_a_change_without_one_moves_neither() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let created = create(&stored.accounts, user, bank(), at(0)).await.unwrap();
    assert_eq!(created.opening_balance, None);
    stored.hold(created.id, balance(1_000), balance(-500)).await;
    let overdrawn = Account {
        balance: balance(-500),
        opening_balance: Some(balance(1_000)),
        ..created
    };
    assert_eq!(
        stored.accounts.list(user).await.unwrap(),
        std::slice::from_ref(&overdrawn)
    );

    let renamed = stored
        .accounts
        .update(user, overdrawn.id, unchanged(&overdrawn), at(1))
        .await
        .unwrap();
    let correction = AccountChange {
        balance: Some(balance(250)),
        ..unchanged(&overdrawn)
    };
    let corrected = stored
        .accounts
        .update(user, overdrawn.id, correction, at(2))
        .await
        .unwrap();

    assert_eq!(
        renamed,
        Account {
            updated_at: at(1),
            ..overdrawn.clone()
        }
    );
    let expected = Account {
        balance: balance(250),
        opening_balance: Some(balance(1_750)),
        updated_at: at(2),
        ..overdrawn
    };
    assert_eq!(corrected, expected);
    assert_eq!(stored.accounts.list(user).await.unwrap(), [expected]);
}

#[tokio::test]
async fn a_correction_past_the_bound_is_refused_and_nothing_is_written() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let created = create(&stored.accounts, user, bank(), at(0)).await.unwrap();
    let most = Balance::new("999999999999999999.99".parse().unwrap()).unwrap();
    stored.hold(created.id, most, balance(-1)).await;
    let before = stored.accounts.list(user).await.unwrap();

    let correction = AccountChange {
        balance: Some(balance(0)),
        ..unchanged(&created)
    };
    let refused = stored
        .accounts
        .update(user, created.id, correction, at(1))
        .await;

    assert_eq!(refused.unwrap_err().code(), "BALANCE_OUT_OF_RANGE");
    assert_eq!(stored.accounts.list(user).await.unwrap(), before);
}

#[tokio::test]
async fn an_institution_the_stored_kind_does_not_take_is_refused_and_nothing_is_written() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let wallet = create(&stored.accounts, user, cash(), at(0)).await.unwrap();
    let savings = create(&stored.accounts, user, bank(), at(1)).await.unwrap();
    let refused = [(wallet.id, Some(Institution::Nequi)), (savings.id, None)];

    for (id, institution) in refused {
        let change = AccountChange {
            name: name("Otro"),
            institution,
            balance: Some(balance(100)),
        };
        let error = stored
            .accounts
            .update(user, id, change, at(5))
            .await
            .unwrap_err();
        assert_eq!(error.code(), "INSTITUTION_NOT_ALLOWED");
    }

    assert_eq!(stored.accounts.list(user).await.unwrap(), [wallet, savings]);
}

#[tokio::test]
async fn a_debt_is_stored_in_a_card_and_refused_in_a_bank_with_nothing_written() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let owed = NewAccount {
        balance: balance(-1_200_050),
        ..opening(AccountKind::CreditCard, Some(Institution::Nu))
    };
    let card = create(&stored.accounts, user, owed, at(0)).await.unwrap();
    let savings = create(&stored.accounts, user, bank(), at(1)).await.unwrap();
    let debt = AccountChange {
        name: name("Otro"),
        institution: Some(Institution::Nu),
        balance: Some(balance(-100)),
    };

    let corrected = stored.accounts.update(user, card.id, debt.clone(), at(5));
    let corrected = corrected.await.unwrap();
    let refused = stored.accounts.update(user, savings.id, debt, at(5)).await;

    assert_eq!(card.balance, balance(-1_200_050));
    assert_eq!(corrected.balance, balance(-100));
    assert_eq!(refused.unwrap_err().code(), "BALANCE_NOT_ALLOWED");
    let kept = stored.accounts.list(user).await.unwrap();
    assert_eq!(kept, [corrected, savings]);
}

#[tokio::test]
async fn the_accounts_among_some_ids_are_the_person_s_the_archived_ones_too() {
    let stored = Stored::start().await;
    let (user, another) = (stored.user(1).await, stored.user(2).await);
    let mut made = vec![];
    for (owner, new) in [
        (user, bank()),
        (user, cash()),
        (user, cash()),
        (another, cash()),
    ] {
        let id = new.id;
        create(&stored.accounts, owner, new, at(0)).await.unwrap();
        made.push(id);
    }
    let [active, archived, not_asked, theirs] = made[..] else {
        panic!("four were made")
    };
    let listed = stored.accounts.list(user).await.unwrap();
    stored
        .accounts
        .archive(user, archived, at(1))
        .await
        .unwrap();

    let asked = [active, archived, theirs, AccountId::generate()];
    let mut found = stored.accounts.among(user, &asked).await.unwrap();

    found.sort_by_key(|kept| kept.is_archived);
    let ids: Vec<_> = found.iter().map(|kept| kept.record.id).collect();
    assert_eq!(ids, [active, archived]);
    assert!(!ids.contains(&not_asked));
    let record = listed.into_iter().find(|account| account.id == active);
    let expected = Kept {
        record: record.unwrap(),
        is_archived: false,
    };
    assert_eq!(found[0], expected);
    assert!(found[1].is_archived);
}

#[tokio::test]
async fn an_archived_account_leaves_the_list_at_the_time_given_and_is_found_no_more() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let kept = create(&stored.accounts, user, bank(), at(0)).await.unwrap();
    let archived = create(&stored.accounts, user, cash(), at(1)).await.unwrap();

    stored
        .accounts
        .archive(user, archived.id, at(7))
        .await
        .unwrap();

    assert_eq!(stored.accounts.list(user).await.unwrap(), [kept]);
    assert_eq!(stored.archived_at(archived.id).await, Some(at(7)));
    let update = stored
        .accounts
        .update(user, archived.id, unchanged(&archived), at(8))
        .await
        .unwrap_err();
    let archive = stored
        .accounts
        .archive(user, archived.id, at(8))
        .await
        .unwrap_err();
    assert_eq!([update.code(), archive.code()], ["ACCOUNT_NOT_FOUND"; 2]);
    assert_eq!(stored.archived_at(archived.id).await, Some(at(7)));
}

#[tokio::test]
async fn an_account_that_holds_money_is_not_archived() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let new = NewAccount {
        balance: balance(1),
        ..bank()
    };
    let created = create(&stored.accounts, user, new, at(0)).await.unwrap();

    let error = stored
        .accounts
        .archive(user, created.id, at(5))
        .await
        .unwrap_err();

    assert_eq!(error.code(), "ACCOUNT_NOT_EMPTY");
    assert_eq!(stored.archived_at(created.id).await, None);
    assert_eq!(
        stored.accounts.list(user).await.unwrap(),
        std::slice::from_ref(&created)
    );

    stored.hold(created.id, balance(0), balance(-1)).await;
    let overdrawn = stored.accounts.archive(user, created.id, at(5)).await;
    assert_eq!(overdrawn.unwrap_err().code(), "ACCOUNT_NOT_EMPTY");
}

#[tokio::test]
async fn an_archive_waits_for_a_write_under_way_and_judges_the_balance_it_left() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let created = create(&stored.accounts, user, bank(), at(0)).await.unwrap();

    // The test puts money in the account and holds its row, so that the archive waits for it: an
    // archive that read the account without locking it would read the balance before, zero, and
    // archive an account that holds money. It lets go once the archive waits.
    let mut holder = stored.connect().await;
    let mut held = holder.begin().await.unwrap();
    sqlx::query("UPDATE barras.accounts SET balance = 0.01 WHERE id = $1")
        .bind(created.id.as_uuid())
        .execute(&mut *held)
        .await
        .unwrap();
    let release = async {
        stored.waiting_for_a_lock(1).await;
        held.commit().await.unwrap();
    };

    let (archive, ()) = tokio::join!(stored.accounts.archive(user, created.id, at(5)), release);

    assert_eq!(archive.unwrap_err().code(), "ACCOUNT_NOT_EMPTY");
    assert_eq!(stored.archived_at(created.id).await, None);
}

#[tokio::test]
async fn another_person_s_account_and_an_unknown_one_are_not_found_by_either_write() {
    let stored = Stored::start().await;
    let owner = stored.user(1).await;
    let other = stored.user(2).await;
    let theirs = create(&stored.accounts, owner, cash(), at(0))
        .await
        .unwrap();
    let unknown = AccountId::generate();

    let mut codes = Vec::new();
    for (user, id) in [(other, theirs.id), (owner, unknown)] {
        let change = AccountChange {
            name: name("Mío"),
            ..unchanged(&theirs)
        };
        let update = stored.accounts.update(user, id, change, at(5)).await;
        let archive = stored.accounts.archive(user, id, at(5)).await;
        codes.push(update.unwrap_err().code());
        codes.push(archive.unwrap_err().code());
    }

    assert_eq!(codes, ["ACCOUNT_NOT_FOUND"; 4]);
    assert_eq!(stored.archived_at(theirs.id).await, None);
    assert_eq!(stored.accounts.list(owner).await.unwrap(), [theirs]);
    assert_eq!(stored.accounts.list(other).await.unwrap(), []);
}

#[tokio::test]
async fn a_person_at_the_limit_is_refused_and_an_archive_makes_room() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let other = stored.user(2).await;
    stored.accounts_of(other, 50).await;
    stored.accounts_of(user, 49).await;
    let fiftieth = create(&stored.accounts, user, cash(), at(0)).await.unwrap();

    let refused = create(&stored.accounts, user, cash(), at(1))
        .await
        .unwrap_err();
    stored
        .accounts
        .archive(user, fiftieth.id, at(2))
        .await
        .unwrap();
    let after_the_archive = create(&stored.accounts, user, cash(), at(3)).await;

    assert_eq!(refused.code(), "ACCOUNT_LIMIT_REACHED");
    after_the_archive.unwrap();
    assert_eq!(stored.accounts.list(user).await.unwrap().len(), 50);
    assert_eq!(stored.rows(user).await, 51);
}

#[tokio::test]
async fn a_person_with_200_accounts_in_all_is_refused_though_one_alone_is_active() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    stored.accounts_of(user, 199).await;
    sqlx::query("UPDATE barras.accounts SET archived_at = now()")
        .execute(&mut stored.connect().await)
        .await
        .unwrap();

    create(&stored.accounts, user, cash(), at(0)).await.unwrap();
    let refused = create(&stored.accounts, user, cash(), at(1)).await;

    assert_eq!(refused.unwrap_err().code(), "ACCOUNT_LIMIT_REACHED");
    assert_eq!(stored.rows(user).await, 200);
}

#[tokio::test]
async fn ten_creates_at_once_from_45_accounts_leave_the_person_with_50() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    stored.accounts_of(user, 45).await;

    let mut creates = JoinSet::new();
    for minute in 0..10 {
        let accounts = stored.accounts.clone();
        creates.spawn(async move { create(&accounts, user, cash(), at(minute)).await });
    }
    let answers = creates.join_all().await;

    let created = answers.iter().filter(|answer| answer.is_ok()).count();
    let refused: Vec<_> = answers
        .iter()
        .filter_map(|answer| answer.as_ref().err().map(AppError::code))
        .collect();
    assert_eq!(created, 5);
    assert_eq!(refused, ["ACCOUNT_LIMIT_REACHED"; 5]);
    assert_eq!(stored.rows(user).await, 50);
}

#[tokio::test]
async fn every_kind_passes_its_check_and_one_outside_it_is_refused() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;

    for kind in AccountKind::ALL {
        let institution = (*kind != AccountKind::Cash).then_some("bancolombia");
        let columns = Columns {
            kind: kind.code(),
            institution,
            ..Columns::default()
        };
        stored
            .passed(stored.insert(user, columns).await, user, kind.code())
            .await;
    }
    for outside in ["savings", "Bank", "card", ""] {
        let columns = Columns {
            kind: outside,
            ..Columns::default()
        };
        assert_eq!(
            stored.insert(user, columns).await,
            refused_by("accounts_kind_check"),
            "{outside}"
        );
    }
}

#[tokio::test]
async fn every_institution_passes_its_check_and_one_outside_it_is_refused() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;

    for institution in Institution::ALL {
        let columns = Columns {
            institution: Some(institution.code()),
            ..Columns::default()
        };
        stored
            .passed(stored.insert(user, columns).await, user, institution.code())
            .await;
    }
    for outside in ["nubank", "Nu", ""] {
        let columns = Columns {
            institution: Some(outside),
            ..Columns::default()
        };
        assert_eq!(
            stored.insert(user, columns).await,
            refused_by("accounts_institution_check"),
            "{outside}"
        );
    }
}

#[tokio::test]
async fn cash_names_no_institution_and_every_other_kind_names_one() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let unfit = [
        ("cash", Some("nequi")),
        ("bank", None),
        ("exchange", None),
        ("broker", None),
        ("credit_card", None),
    ];

    for (kind, institution) in unfit {
        let columns = Columns {
            kind,
            institution,
            ..Columns::default()
        };
        assert_eq!(
            stored.insert(user, columns).await,
            refused_by("accounts_institution_fits_kind_check"),
            "{kind}"
        );
    }
}

// 10^18 itself never reaches the CHECK: the column's own type refuses it.
#[tokio::test]
async fn both_balances_pass_up_to_a_cent_from_10_to_the_18_either_side_and_no_further() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    stored.accounts_of(user, 1).await;

    let most = "999999999999999999.99";
    let columns = [
        ("balance", "accounts_balance_bounds_check"),
        ("opening_balance", "accounts_opening_balance_bounds_check"),
    ];
    for (column, constraint) in columns {
        for amount in ["0", "0.01", "-0.01", most, &format!("-{most}")] {
            let written = stored.set(user, column, amount).await;
            stored.passed(written, user, amount).await;
        }
        assert_eq!(
            stored.set(user, column, "NaN").await,
            refused_by(constraint)
        );
    }
}

// What a transaction's reference to its account needs, so that it can carry the person too.
#[tokio::test]
async fn an_account_and_its_person_are_a_key_a_reference_can_name() {
    let stored = Stored::start().await;
    let mut connection = stored.connect().await;
    sqlx::query(
        "CREATE TABLE barras.referring (account_id uuid, user_id uuid, \
             FOREIGN KEY (account_id, user_id) REFERENCES barras.accounts (id, user_id))",
    )
    .execute(&mut connection)
    .await
    .unwrap();
}

#[tokio::test]
async fn a_name_passes_its_check_only_by_the_rule_of_name() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;

    let names = [
        "ñ".repeat(64),
        "A".to_owned(),
        "Cuenta de ahorros 2".to_owned(),
        // The zero-width joiner stays: emoji and some scripts need it.
        "Ahorros \u{1F468}\u{200D}\u{1F469}".to_owned(),
    ];
    for name in names {
        let what = name.clone();
        let columns = Columns {
            name,
            ..Columns::default()
        };
        stored
            .passed(stored.insert(user, columns).await, user, &what)
            .await;
    }
    let refused = [
        "ñ".repeat(65),
        String::new(),
        "   ".to_owned(),
        " Ahorros".to_owned(),
        "Ahorros\u{3000}".to_owned(),
        "Ahorros\tUSD".to_owned(),
        "Ahorros\nUSD".to_owned(),
        "Ahorros\u{2028}USD".to_owned(),
        "Ahorros\u{202E}USD".to_owned(),
        "Ahorros\u{2066}USD".to_owned(),
    ];
    for name in refused {
        let what = name.escape_debug().to_string();
        let columns = Columns {
            name,
            ..Columns::default()
        };
        assert_eq!(
            stored.insert(user, columns).await,
            refused_by("accounts_name_check"),
            "{what}"
        );
    }
}

#[tokio::test]
async fn every_currency_of_the_list_passes_and_one_off_it_fails_its_reference() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;

    for currency in CURRENCIES {
        let columns = Columns {
            currency: currency.as_str().to_owned(),
            ..Columns::default()
        };
        stored
            .passed(stored.insert(user, columns).await, user, currency.as_str())
            .await;
    }
    let columns = Columns {
        currency: "GBP".to_owned(),
        ..Columns::default()
    };
    assert_eq!(
        stored.insert(user, columns).await,
        Some(("23503".to_owned(), "accounts_currency_fkey".to_owned()))
    );
}

#[tokio::test]
async fn deleting_the_person_deletes_their_accounts() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let other = stored.user(2).await;
    stored.accounts_of(user, 3).await;
    stored.accounts_of(other, 1).await;

    sqlx::query("DELETE FROM barras.users WHERE id = $1")
        .bind(user.as_uuid())
        .execute(&mut stored.connect().await)
        .await
        .unwrap();

    assert_eq!(stored.rows(user).await, 0);
    assert_eq!(stored.rows(other).await, 1);
}

#[tokio::test]
async fn a_row_its_types_refuse_answers_an_outage_that_names_its_table() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    stored.list_a_code_no_currency_has().await;
    let columns = Columns {
        currency: "gbp".to_owned(),
        ..Columns::default()
    };
    assert_eq!(stored.insert(user, columns).await, None);
    let id: Uuid = sqlx::query_scalar("SELECT id FROM barras.accounts WHERE user_id = $1")
        .bind(user.as_uuid())
        .fetch_one(&mut stored.connect().await)
        .await
        .unwrap();
    let id = AccountId::from_uuid(id);
    let change = AccountChange {
        name: name("Otro"),
        institution: Some(Institution::Nu),
        balance: Some(balance(0)),
    };

    let list = stored.accounts.list(user).await.unwrap_err();
    let update = stored
        .accounts
        .update(user, id, change, at(0))
        .await
        .unwrap_err();
    let archive = stored.accounts.archive(user, id, at(0)).await.unwrap_err();

    for error in [list, update, archive] {
        assert_eq!(error.code(), "CAPITAL_UNAVAILABLE");
        let cause = std::error::Error::source(&error).map(ToString::to_string);
        assert_eq!(
            cause.as_deref(),
            Some("a row of barras.accounts cannot be read")
        );
    }
    assert_eq!(stored.archived_at(id).await, None);
}

#[tokio::test]
async fn a_database_out_of_reach_is_an_outage_for_every_method() {
    let url = format!(
        "postgres://barras:secret@127.0.0.1:{}/barras",
        closed_port()
    );
    let pools = Pools::new(
        "barras-api",
        &DatabaseUrl::parse(&url).unwrap(),
        &DatabaseUrl::parse(&url).unwrap(),
        NonZeroU32::new(4).unwrap(),
    );
    let accounts = CapitalAccountRepository::new(&pools);
    let user = UserId::from_uuid(Uuid::from_u128(1));
    let id = AccountId::generate();
    let change = AccountChange {
        name: name("Otro"),
        institution: None,
        balance: Some(balance(0)),
    };

    let (list, create, update, archive) = tokio::join!(
        accounts.list(user),
        create(&accounts, user, cash(), at(0)),
        accounts.update(user, id, change, at(0)),
        accounts.archive(user, id, at(0)),
    );

    let among = accounts.among(user, &[id]).await;
    let codes = [
        list.unwrap_err().code(),
        among.unwrap_err().code(),
        create.unwrap_err().code(),
        update.unwrap_err().code(),
        archive.unwrap_err().code(),
    ];
    assert_eq!(codes, ["CAPITAL_UNAVAILABLE"; 5]);
}
