//! The categories a person made, against a real Postgres in a container of each test's own: listed
//! oldest first and then by id, the archived ones marked; a name taken by an active one of the
//! kind, in any case, and freed by an archive; the limit of 30 held under the person's lock, by ten
//! creates at once too; another person's category and an archived one found by no write; an archive
//! that waits for whoever holds the row; the CHECKs, equal to the catalog in code and to the rule
//! of `Name`; the categories gone with their person; and every failure the one code of an outage.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

use std::num::NonZeroU32;

use barras_adapter_postgres::{CapitalCategoryRepository, DatabaseUrl, Pools, migrate};
use barras_capital::domain::category::{Category, CategoryId, NewCategory};
use barras_capital::domain::errors::CapitalError;
use barras_capital::domain::name::Name;
use barras_capital::domain::transaction_kind::TransactionKind::{self, Expense, Income};
use barras_capital::ports::CategoryStore;
use barras_kernel::fixed_code::FixedCode;
use barras_kernel::{AppError, UserId};
use barras_testkit::{PostgresContainer, closed_port};
use sqlx::{Connection, PgConnection};
use time::{Duration, OffsetDateTime};
use tokio::task::JoinSet;
use uuid::Uuid;

struct Stored {
    container: PostgresContainer,
    categories: CapitalCategoryRepository,
}

impl Stored {
    async fn start() -> Self {
        let container = PostgresContainer::start().await;
        let url = DatabaseUrl::parse(container.url()).unwrap();
        migrate(&url).await.unwrap();
        // Ten connections, so that ten creates at once each hold one and meet at the lock.
        let pools = Pools::new("barras-api", &url, &url, NonZeroU32::new(10).unwrap());
        Self {
            categories: CapitalCategoryRepository::new(&pools),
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

    /// `count` active expense categories of `user`, `Categoría 1` on, written by one statement.
    async fn fill(&self, user: UserId, count: i32) {
        sqlx::query(
            "INSERT INTO barras.categories (id, user_id, kind, name, created_at, updated_at) \
             SELECT uuidv7(), $1, 'expense', 'Categoría ' || n, now(), now() \
             FROM generate_series(1, $2) AS n",
        )
        .bind(user.as_uuid())
        .bind(count)
        .execute(&mut self.connect().await)
        .await
        .unwrap();
    }

    /// What Postgres has logged so far.
    fn log(&self) -> String {
        let logs = std::process::Command::new("docker")
            .args(["logs", self.container.id()])
            .output()
            .unwrap();
        assert!(logs.status.success());
        String::from_utf8([logs.stdout, logs.stderr].concat()).unwrap()
    }

    /// Writes a category of `user`, skipping the repository; answers the SQLSTATE and the
    /// constraint of its refusal, or `None` when it passed.
    async fn insert(&self, user: UserId, kind: &str, name: &str) -> Option<(String, String)> {
        let written = sqlx::query(
            "INSERT INTO barras.categories (id, user_id, kind, name, created_at, updated_at) \
             VALUES (uuidv7(), $1, $2, $3, now(), now())",
        )
        .bind(user.as_uuid())
        .bind(kind)
        .bind(name)
        .execute(&mut self.connect().await)
        .await;
        let refused = written.err()?;
        let refusal = refused.as_database_error().unwrap();
        Some((
            refusal.code().unwrap().into_owned(),
            refusal.constraint().unwrap().to_owned(),
        ))
    }

    /// Creates a category, as a use case would have the store do at `at(minutes)`.
    async fn add(&self, user: UserId, kind: TransactionKind, text: &str, minutes: i64) -> Category {
        let created = self.categories.create(user, new(kind, text), at(minutes));
        created.await.unwrap()
    }

    /// The code of a create's refusal, or `None` when it passed.
    async fn create(
        &self,
        user: UserId,
        kind: TransactionKind,
        text: &str,
    ) -> Option<&'static str> {
        code(&self.categories.create(user, new(kind, text), at(9)).await)
    }

    async fn list(&self, user: UserId) -> Vec<Category> {
        self.categories.list(user).await.unwrap()
    }

    /// Returns once a session of the database waits for a lock.
    async fn waiting_for_a_lock(&self) {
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
            if waiting == 1 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(waiting, 1, "the sessions waiting for a lock");
    }
}

fn code<T>(answer: &Result<T, CapitalError>) -> Option<&'static str> {
    answer.as_ref().err().map(AppError::code)
}

/// A time `minutes` after a fixed one, in whole seconds, which Postgres keeps exactly.
fn at(minutes: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap() + Duration::minutes(minutes)
}

fn name(text: &str) -> Name {
    Name::parse(text).unwrap()
}

fn new(kind: TransactionKind, text: &str) -> NewCategory {
    NewCategory {
        id: CategoryId::generate(),
        kind,
        name: name(text),
    }
}

#[tokio::test]
async fn the_list_holds_all_the_person_s_own_oldest_first_then_by_id_the_archived_marked() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let other = stored.user(2).await;
    assert_eq!(stored.list(user).await, []);
    let with_id = |id: u128, text: &str| NewCategory {
        id: CategoryId::from_uuid(Uuid::from_u128(id)),
        ..new(Expense, text)
    };

    let newest = stored.add(user, Income, "Arriendos", 9).await;
    let second = with_id(3, "Mascotas");
    let second = stored.categories.create(user, second, at(0)).await.unwrap();
    let first = with_id(2, "Regalos");
    let first = stored.categories.create(user, first, at(0)).await.unwrap();
    let theirs = stored.add(other, Expense, "Mascotas", 0).await;
    let archive = stored.categories.archive(user, second.id, at(5));
    archive.await.unwrap();

    let archived = Category {
        archived_at: Some(at(5)),
        ..second
    };
    assert_eq!(stored.list(user).await, [first, archived, newest]);
    assert_eq!(stored.list(other).await, [theirs]);
}

#[tokio::test]
async fn a_create_answers_the_category_as_stored_at_the_time_given() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let new = new(Income, "Propinas");

    let created = stored.categories.create(user, new.clone(), at(3)).await;

    let created = created.unwrap();
    assert_eq!(created, new.open(at(3)));
    assert_eq!(stored.list(user).await, [created]);
}

#[tokio::test]
async fn a_rename_writes_the_name_and_moves_the_last_change_alone() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let created = stored.add(user, Expense, "mascotas", 0).await;

    // Its own name in another case is not taken.
    let renamed = stored
        .categories
        .rename(user, created.id, name("Mascotas"), at(5))
        .await
        .unwrap();

    let expected = Category {
        name: name("Mascotas"),
        updated_at: at(5),
        ..created
    };
    assert_eq!(renamed, expected);
    assert_eq!(stored.list(user).await, [expected]);
}

// The case is folded by Unicode's rules, whatever the locale of the database: accents, and the
// letters whose lower case is two characters or depends on the place, as the module's fake folds.
#[tokio::test]
async fn a_name_an_active_one_of_the_kind_has_in_any_case_is_taken_by_a_create_and_a_rename() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let other = stored.user(2).await;
    let renamed = stored.add(user, Expense, "Otra", 0).await;

    for (held, taken) in [
        ("Mascotas", "MASCOTAS"),
        ("Café y Ñame", "CAFÉ Y ÑAME"),
        ("İstanbul", "i\u{307}stanbul"),
        ("ΟΔΟΣ", "οδος"),
    ] {
        assert_eq!(held.to_lowercase(), taken.to_lowercase());
        stored.add(user, Expense, held, 1).await;
        let refused = stored.create(user, Expense, taken).await;
        assert_eq!(refused, Some("CATEGORY_NAME_TAKEN"), "{taken}");
        let refused = stored
            .categories
            .rename(user, renamed.id, name(taken), at(2))
            .await;
        assert_eq!(code(&refused), Some("CATEGORY_NAME_TAKEN"), "{taken}");
        // The other kind and another person have names of their own.
        assert_eq!(stored.create(user, Income, taken).await, None, "{taken}");
        assert_eq!(stored.create(other, Expense, taken).await, None, "{taken}");
    }

    assert_eq!(stored.list(user).await[0], renamed);
    assert_eq!(stored.list(user).await.len(), 9);
}

#[tokio::test]
async fn an_archive_frees_the_name_and_the_archived_one_is_found_no_more() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let created = stored.add(user, Expense, "Mascotas", 0).await;
    let categories = &stored.categories;
    categories.archive(user, created.id, at(1)).await.unwrap();

    let again = stored.add(user, Expense, "mascotas", 2).await;
    let rename = categories.rename(user, created.id, name("Otra"), at(3));
    let rename = rename.await;
    let archive = categories.archive(user, created.id, at(3)).await;

    assert_eq!(code(&rename), Some("CATEGORY_NOT_FOUND"));
    assert_eq!(code(&archive), Some("CATEGORY_NOT_FOUND"));
    let archived = Category {
        archived_at: Some(at(1)),
        ..created
    };
    assert_eq!(stored.list(user).await, [archived, again]);
}

#[tokio::test]
async fn another_person_s_category_and_an_unknown_one_are_not_found_by_either_write() {
    let stored = Stored::start().await;
    let owner = stored.user(1).await;
    let other = stored.user(2).await;
    let theirs = stored.add(owner, Expense, "Mascotas", 0).await;

    for (user, id) in [(other, theirs.id), (owner, CategoryId::generate())] {
        let rename = stored.categories.rename(user, id, name("Mía"), at(5)).await;
        let archive = stored.categories.archive(user, id, at(5)).await;
        assert_eq!(code(&rename), Some("CATEGORY_NOT_FOUND"));
        assert_eq!(code(&archive), Some("CATEGORY_NOT_FOUND"));
    }

    assert_eq!(stored.list(owner).await, [theirs]);
}

#[tokio::test]
async fn a_person_at_the_limit_is_refused_whatever_the_name_and_an_archive_makes_room() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let other = stored.user(2).await;
    stored.fill(other, 30).await;
    stored.fill(user, 29).await;
    let thirtieth = stored.add(user, Income, "Propinas", 0).await;

    for taken_or_not in ["Otra", "Categoría 1"] {
        let refused = stored.create(user, Expense, taken_or_not).await;
        assert_eq!(refused, Some("CATEGORY_LIMIT_REACHED"), "{taken_or_not}");
    }
    let archive = stored.categories.archive(user, thirtieth.id, at(1));
    archive.await.unwrap();

    assert_eq!(stored.create(user, Expense, "Otra").await, None);
    assert_eq!(stored.list(user).await.len(), 31);
}

#[tokio::test]
async fn a_person_with_200_categories_in_all_is_refused_though_one_alone_is_active() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    stored.fill(user, 199).await;
    sqlx::query("UPDATE barras.categories SET archived_at = now()")
        .execute(&mut stored.connect().await)
        .await
        .unwrap();

    assert_eq!(stored.create(user, Expense, "La 200").await, None);
    let refused = stored.create(user, Expense, "La 201").await;

    assert_eq!(refused, Some("CATEGORY_LIMIT_REACHED"));
    assert_eq!(stored.list(user).await.len(), 200);
}

#[tokio::test]
async fn ten_creates_at_once_from_29_categories_leave_the_person_with_30() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    stored.fill(user, 29).await;

    let mut creates = JoinSet::new();
    for n in 0..10 {
        let categories = stored.categories.clone();
        let new = new(Expense, &format!("Otra {n}"));
        creates.spawn(async move { categories.create(user, new, at(0)).await });
    }
    let answers = creates.join_all().await;

    let refused: Vec<_> = answers.iter().filter_map(code).collect();
    assert_eq!(refused, ["CATEGORY_LIMIT_REACHED"; 9]);
    assert_eq!(stored.list(user).await.len(), 30);
}

// Postgres writes a refusal of the unique index to its own log, and with it, in the DETAIL, the name.
// The last write skips the repository, to show that the log read here is the one it reaches.
#[tokio::test]
async fn a_name_that_is_taken_never_reaches_the_log_of_postgres() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let renamed = stored.add(user, Expense, "Otra", 0).await;
    stored.add(user, Expense, "Mascotas", 1).await;

    let created = stored.create(user, Expense, "Mascotas").await;
    let taken = name("Mascotas");
    let rename = stored.categories.rename(user, renamed.id, taken, at(2));
    let rename = rename.await;

    assert_eq!(created, Some("CATEGORY_NAME_TAKEN"));
    assert_eq!(code(&rename), Some("CATEGORY_NAME_TAKEN"));
    let log = stored.log();
    assert!(!log.contains("categories_active_name_key"), "{log}");
    assert!(!log.to_lowercase().contains("mascotas"), "{log}");
    stored.insert(user, "expense", "Mascotas").await.unwrap();
    assert!(stored.log().contains("mascotas"));
}

// A rename holds the person's lock as a create does, so that the second of them sees the first's
// name, and the index has nothing to refuse.
#[tokio::test]
async fn a_create_and_a_rename_to_one_name_at_once_leave_one_holder() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let renamed = stored.add(user, Expense, "Otra", 0).await;
    let categories = &stored.categories;

    let (create, rename) = tokio::join!(
        categories.create(user, new(Expense, "Mascotas"), at(1)),
        categories.rename(user, renamed.id, name("MASCOTAS"), at(1)),
    );

    let mut codes = [code(&create), code(&rename)];
    codes.sort_unstable();
    assert_eq!(codes, [None, Some("CATEGORY_NAME_TAKEN")]);
    let log = stored.log();
    assert!(!log.contains("categories_active_name_key"), "{log}");
}

// A transaction that takes a category will hold its row `FOR SHARE` until it is recorded: the
// archive waits for it, so that no transaction takes a category that is archived already.
#[tokio::test]
async fn an_archive_waits_for_whoever_holds_the_category() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let created = stored.add(user, Expense, "Mascotas", 0).await;
    let mut holder = stored.connect().await;
    let mut held = holder.begin().await.unwrap();
    sqlx::query("SELECT FROM barras.categories WHERE id = $1 FOR SHARE")
        .bind(created.id.as_uuid())
        .execute(&mut *held)
        .await
        .unwrap();
    let release = async {
        stored.waiting_for_a_lock().await;
        assert!(!stored.list(user).await[0].is_archived());
        held.commit().await.unwrap();
    };

    let (archive, ()) = tokio::join!(stored.categories.archive(user, created.id, at(5)), release);

    archive.unwrap();
    assert_eq!(stored.list(user).await[0].archived_at, Some(at(5)));
}

#[tokio::test]
async fn every_kind_passes_its_check_and_one_outside_it_is_refused() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;

    for kind in TransactionKind::ALL {
        assert_eq!(stored.insert(user, kind.code(), "Otra").await, None);
    }
    for outside in ["transfer", "Income", ""] {
        assert_eq!(
            stored.insert(user, outside, "Otra").await,
            Some(("23514".to_owned(), "categories_kind_check".to_owned())),
            "{outside}"
        );
    }
    assert_eq!(stored.list(user).await.len(), 2);
}

#[tokio::test]
async fn a_name_passes_its_check_only_by_the_rule_of_name() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;

    let longest = "ñ".repeat(64);
    for text in [longest.as_str(), "A", "Familia \u{1F468}\u{200D}\u{1F469}"] {
        assert_eq!(stored.insert(user, "expense", text).await, None, "{text}");
    }
    let too_long = "ñ".repeat(65);
    for text in [
        too_long.as_str(),
        "",
        "   ",
        " Mascotas",
        "Mascotas\u{3000}",
        "Mas\tcotas",
        "Mas\u{2028}cotas",
        "Mas\u{202E}cotas",
        "Mas\u{2066}cotas",
    ] {
        assert_eq!(
            stored.insert(user, "expense", text).await,
            Some(("23514".to_owned(), "categories_name_check".to_owned())),
            "{}",
            text.escape_debug()
        );
    }
    // Every row the table takes reads.
    assert_eq!(stored.list(user).await.len(), 3);
}

// What a transaction's reference to its category needs, so that it can carry the person too.
#[tokio::test]
async fn a_category_and_its_person_are_a_key_a_reference_can_name() {
    let stored = Stored::start().await;
    sqlx::query(
        "CREATE TABLE barras.referring (category_id uuid, user_id uuid, \
             FOREIGN KEY (category_id, user_id) REFERENCES barras.categories (id, user_id))",
    )
    .execute(&mut stored.connect().await)
    .await
    .unwrap();
}

#[tokio::test]
async fn deleting_the_person_deletes_their_categories() {
    let stored = Stored::start().await;
    let user = stored.user(1).await;
    let other = stored.user(2).await;
    stored.fill(user, 3).await;
    stored.fill(other, 1).await;

    sqlx::query("DELETE FROM barras.users WHERE id = $1")
        .bind(user.as_uuid())
        .execute(&mut stored.connect().await)
        .await
        .unwrap();

    assert_eq!(stored.list(user).await, []);
    assert_eq!(stored.list(other).await.len(), 1);
}

#[tokio::test]
async fn a_database_out_of_reach_is_an_outage_for_every_method() {
    let url = format!(
        "postgres://barras:secret@127.0.0.1:{}/barras",
        closed_port()
    );
    let url = DatabaseUrl::parse(&url).unwrap();
    let pools = Pools::new("barras-api", &url, &url, NonZeroU32::new(4).unwrap());
    let categories = CapitalCategoryRepository::new(&pools);
    let user = UserId::from_uuid(Uuid::from_u128(1));
    let id = CategoryId::generate();

    let (list, create, rename, archive) = tokio::join!(
        categories.list(user),
        categories.create(user, new(Expense, "Otra"), at(0)),
        categories.rename(user, id, name("Otra"), at(0)),
        categories.archive(user, id, at(0)),
    );

    let codes = [code(&list), code(&create), code(&rename), code(&archive)];
    assert_eq!(codes, [Some("CAPITAL_UNAVAILABLE"); 4]);
}
