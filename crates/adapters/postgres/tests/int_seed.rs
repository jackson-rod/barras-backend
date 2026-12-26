//! `seed` against a real Postgres, in a container of each test's own: the order of the files,
//! one transaction for the run, a failing file, a second run, the ways a file can end the
//! transaction, a file that leaves the connection waiting, the server that answers, and folders
//! with nothing to apply; and the repository's own seeds, read back through the repositories:
//! the demo user's name, phone number, settings, completed onboarding and accounts, given too to
//! a demo user seeded before BAR-19, and a second run that changes nothing; its investments, whose
//! stored figures are those their movements give, and the listed instruments two of them follow,
//! a link the person changed kept; its snapshots and their rates, of the days before the one
//! the seeds run on; its income and expenses of two months and its transfer, which add up to the
//! balances with the movement that names an account; what repeats of them, once more in the month after; its budgets; its goals,
//! whose money is where it says; the headlines, dated back from the run and tagged by the job's rule; the
//! quotes, their bars and the trends, ranked as the domain ranks them; and the official figures and
//! the banks' rates, a figure a job stored kept.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

mod ledger;

use std::fs;
use std::io;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use barras_adapter_postgres::{
    AccountRepository, AppliedSeed, BankRateRepository, BudgetRepository, CapitalAccountRepository,
    CapitalCategoryRepository, CapitalDraftRepository, CapitalInvestmentRepository,
    CapitalRepetitionRepository, CapitalSnapshotRepository, CapitalTransactionRepository,
    CapitalTransferRepository, DatabaseUnavailable, DatabaseUrl, ErrorPosition, GoalRepository,
    HeadlineRepository, MarketsInstrumentRepository, MarketsTrendRepository, NotLocal,
    ObservationRepository, OnboardingRepository, Pools, SeedError, SeedFailure, SettingsRepository,
    migrate, seed,
};
use barras_budgets::domain::budget::BudgetCategory;
use barras_budgets::domain::period::Period as BudgetPeriod;
use barras_budgets::ports::BudgetStore as _;
use barras_capital::domain::account::{Account as CapitalAccount, AccountId};
use barras_capital::domain::account_kind::AccountKind;
use barras_capital::domain::asset_class::AssetClass;
use barras_capital::domain::balance::Balance;
use barras_capital::domain::category_choice::CategoryChoice;
use barras_capital::domain::holding::{Figures, replay};
use barras_capital::domain::investment::Investment;
use barras_capital::domain::movement::Movement;
use barras_capital::domain::movement_kind::MovementKind;
use barras_capital::domain::name::Name;
use barras_capital::domain::repetition::RepetitionState;
use barras_capital::domain::transaction::{Transaction, TransactionFilter};
use barras_capital::domain::transaction_kind::TransactionKind;
use barras_capital::domain::transfer::Transfer;
use barras_capital::ports::{
    AccountStore as _, CategoryStore as _, DraftStore as _, InvestmentStore as _,
    RepetitionStore as _, SnapshotStore as _, TransactionStore as _, TransferStore as _,
};
use barras_goals::domain::goal::GoalState;
use barras_goals::domain::place::PlaceId;
use barras_goals::ports::GoalStore as _;
use barras_identity::domain::account::Account;
use barras_identity::ports::AccountStore;
use barras_indicators::domain::bank_rate::{BankProduct, CDT_TERMS, by_institution, oldest_shown};
use barras_indicators::domain::period::Period;
use barras_indicators::domain::series::Series;
use barras_indicators::ports::{BankRateStore as _, ObservationStore as _};
use barras_kernel::fixed_code::FixedCode as _;
use barras_kernel::{
    Currency, Institution, InstrumentId, Month, PageLimit, PersonName, PhoneNumber, UserId,
    bogota_date,
};
use barras_markets::domain::trend::{self, TrendReason, TrendSignals};
use barras_markets::ports::{InstrumentStore as _, TrendStore as _};
use barras_news::domain::tagging::{InstrumentAlias, instruments_in};
use barras_news::ports::HeadlineStore as _;
use barras_settings::domain::budget_plan::BudgetPlan;
use barras_settings::domain::crypto::Crypto;
use barras_settings::domain::expense_kind::ExpenseKind;
use barras_settings::domain::fixed_expenses::FixedExpenses;
use barras_settings::domain::goal::Goal;
use barras_settings::domain::income::Income;
use barras_settings::domain::notifications::Notifications;
use barras_settings::domain::onboarding::Onboarding;
use barras_settings::domain::picks::{Goals, Picks};
use barras_settings::domain::plan_choice::PlanChoice;
use barras_settings::domain::progress::Progress;
use barras_settings::domain::settings::Settings;
use barras_settings::domain::step::Preferences;
use barras_settings::domain::stock_interest::StockInterest;
use barras_settings::ports::{OnboardingStore, SettingsStore};
use barras_testkit::{LoopbackRelay, PostgresContainer, SeedFolder, closed_port};
use ledger::assert_adds_up;
use rust_decimal::Decimal;
use sqlx::{Connection, PgConnection};
use time::macros::date;
use time::{Date, OffsetDateTime};
use uuid::Uuid;

/// What a test keeps secret; no error may show it.
const PASSWORD: &str = "hunter2-secret";

/// A folder of seed files that the test `test` writes in the target folder.
fn seed_folder(test: &str) -> SeedFolder {
    SeedFolder::new(env!("CARGO_TARGET_TMPDIR"), &format!("int_seed-{test}"))
}

fn url_of(container: &PostgresContainer) -> DatabaseUrl {
    DatabaseUrl::parse(container.url()).unwrap()
}

async fn connect(container: &PostgresContainer) -> PgConnection {
    PgConnection::connect(container.url()).await.unwrap()
}

async fn execute(container: &PostgresContainer, sql: &'static str) {
    sqlx::raw_sql(sql)
        .execute(&mut connect(container).await)
        .await
        .unwrap();
}

async fn table_exists(container: &PostgresContainer, table: &str) -> bool {
    sqlx::query_scalar("SELECT to_regclass($1) IS NOT NULL")
        .bind(format!("public.{table}"))
        .fetch_one(&mut connect(container).await)
        .await
        .unwrap()
}

async fn count(container: &PostgresContainer, sql: &'static str) -> i64 {
    sqlx::query_scalar(sql)
        .fetch_one(&mut connect(container).await)
        .await
        .unwrap()
}

fn files(applied: &[AppliedSeed]) -> Vec<&str> {
    applied.iter().map(AppliedSeed::file).collect()
}

#[tokio::test]
async fn every_sql_file_of_the_folder_applies_in_name_order_and_other_files_are_ignored() {
    let container = PostgresContainer::start().await;
    // Written out of order, as a folder lists its files in no order of its own.
    let folder = seed_folder("order")
        .with(
            "20261116000003_third.sql",
            "INSERT INTO public.ran (file) VALUES ('third');",
        )
        .with(
            "20261116000001_first.sql",
            "CREATE TABLE public.ran (step serial PRIMARY KEY, file text NOT NULL);\n\
             INSERT INTO public.ran (file) VALUES ('first');",
        )
        .with(
            "20261116000002_second.sql",
            "INSERT INTO public.ran (file) VALUES ('second');",
        )
        // Nothing to run in it, as in a seed whose statements are all commented out.
        .with("20261116000004_empty.sql", "")
        .with(
            "README.md",
            "INSERT INTO public.ran (file) VALUES ('readme');",
        )
        .with(
            "20261116000005_backup.sql.bak",
            "INSERT INTO public.ran (file) VALUES ('backup');",
        );
    fs::create_dir(folder.path().join("20261116000006_folder.sql")).unwrap();

    let applied = seed(&url_of(&container), folder.path()).await.unwrap();

    assert_eq!(
        files(&applied),
        [
            "20261116000001_first.sql",
            "20261116000002_second.sql",
            "20261116000003_third.sql",
            "20261116000004_empty.sql",
        ]
    );
    let ran: Vec<String> = sqlx::query_scalar("SELECT file FROM public.ran ORDER BY step")
        .fetch_all(&mut connect(&container).await)
        .await
        .unwrap();
    assert_eq!(ran, ["first", "second", "third"]);
}

#[tokio::test]
async fn a_failing_file_leaves_nothing_of_the_files_before_it_and_is_named_with_its_line() {
    let container = PostgresContainer::start().await;
    let folder = seed_folder("failing")
        .with(
            "20261116000001_first.sql",
            "CREATE TABLE public.first (id int PRIMARY KEY);\nINSERT INTO public.first VALUES (1);",
        )
        .with(
            "20261116000002_second.sql",
            "INSERT INTO public.first VALUES (2);\n\nINSERT INTO public.nowhere VALUES (3);",
        )
        .with(
            "20261116000003_third.sql",
            "CREATE TABLE public.third (id int);",
        );

    let error = seed(&url_of(&container), folder.path()).await.unwrap_err();

    assert_eq!(
        error,
        SeedError::Failed {
            file: "20261116000002_second.sql".to_owned(),
            failure: SeedFailure::Server {
                sqlstate: Some("42P01".to_owned()),
                message: "relation \"public.nowhere\" does not exist".to_owned(),
                position: Some(ErrorPosition {
                    line: 3,
                    column: 13
                }),
            },
        }
    );
    // Not sqlx's text, whose "at line N" is a line of the server's C source.
    assert_eq!(
        error.to_string(),
        "seed 20261116000002_second.sql failed with SQLSTATE 42P01 at line 3, column 13: \
         relation \"public.nowhere\" does not exist; nothing was applied"
    );
    assert!(!table_exists(&container, "first").await);
    assert!(!table_exists(&container, "third").await);
}

#[tokio::test]
async fn a_second_run_on_a_seeded_database_fails_and_changes_nothing() {
    let container = PostgresContainer::start().await;
    let url = url_of(&container);
    // The tables a migration would have created: seeds assume a database just migrated.
    execute(
        &container,
        "CREATE TABLE public.visits (id serial PRIMARY KEY);
         CREATE TABLE public.demo (id int PRIMARY KEY, name text NOT NULL);",
    )
    .await;
    // The first file succeeds on every run; the second conflicts with what the first run left.
    let folder = seed_folder("twice")
        .with(
            "20261116000001_visit.sql",
            "INSERT INTO public.visits DEFAULT VALUES;",
        )
        .with(
            "20261116000002_demo.sql",
            "INSERT INTO public.demo VALUES (1, 'demo');",
        );
    seed(&url, folder.path()).await.unwrap();

    let error = seed(&url, folder.path()).await.unwrap_err();

    let SeedError::Failed { file, failure } = error else {
        panic!("{error:?}");
    };
    assert_eq!(file, "20261116000002_demo.sql");
    let SeedFailure::Server { sqlstate, .. } = failure else {
        panic!("{failure:?}");
    };
    assert_eq!(sqlstate.as_deref(), Some("23505"));
    assert_eq!(
        count(&container, "SELECT count(*) FROM public.visits").await,
        1
    );
    assert_eq!(
        count(&container, "SELECT count(*) FROM public.demo").await,
        1
    );
}

#[tokio::test]
async fn a_server_that_is_not_the_local_one_is_refused_behind_a_loopback_relay_or_on_its_own_port()
{
    let elsewhere = PostgresContainer::start_as_another_server().await;
    let relay = LoopbackRelay::start(&elsewhere).await;
    let folder = seed_folder("elsewhere").with(
        "20261116000001_demo.sql",
        "CREATE TABLE public.demo (id int);",
    );

    for url in [relay.url(), elsewhere.url()] {
        let refused = seed(&DatabaseUrl::parse(url).unwrap(), folder.path()).await;

        assert_eq!(refused, Err(SeedError::NotLocal(NotLocal::OtherServer)));
    }
    assert!(!table_exists(&elsewhere, "demo").await);
}

#[tokio::test]
async fn a_relay_to_the_local_server_is_allowed() {
    // The guard judges the server that answers, not the way to it.
    let container = PostgresContainer::start().await;
    let relay = LoopbackRelay::start(&container).await;
    let folder = seed_folder("relayed").with(
        "20261116000001_demo.sql",
        "CREATE TABLE public.demo (id int);",
    );

    let applied = seed(&DatabaseUrl::parse(relay.url()).unwrap(), folder.path())
        .await
        .unwrap();

    assert_eq!(files(&applied), ["20261116000001_demo.sql"]);
    assert!(table_exists(&container, "demo").await);
}

#[tokio::test]
async fn through_localhost_the_seeds_reach_the_server_at_an_address_it_resolves_to() {
    // The container listens on 127.0.0.1 alone, and `localhost` may resolve to `::1` first: the
    // run tries the addresses the guard judged in turn, as a connection to the name would.
    let container = PostgresContainer::start().await;
    let through_localhost = container.url().replace("@127.0.0.1:", "@localhost:");
    let folder = seed_folder("localhost").with(
        "20261116000001_demo.sql",
        "CREATE TABLE public.demo (id int);",
    );

    let applied = seed(
        &DatabaseUrl::parse(&through_localhost).unwrap(),
        folder.path(),
    )
    .await
    .unwrap();

    assert_eq!(files(&applied), ["20261116000001_demo.sql"]);
    assert!(table_exists(&container, "demo").await);
}

#[tokio::test]
async fn a_missing_folder_or_one_without_seed_files_applies_nothing_and_connects_to_nothing() {
    // Nothing listens at this port: with nothing to apply, the run never connects.
    let url = DatabaseUrl::parse(&format!(
        "postgres://barras:{PASSWORD}@127.0.0.1:{}/barras",
        closed_port()
    ))
    .unwrap();
    let without_seeds = seed_folder("empty").with("README.md", "The seeds come with BAR-15.");
    let missing = without_seeds.path().join("missing");

    assert_eq!(seed(&url, &missing).await, Ok(Vec::new()));
    assert_eq!(seed(&url, without_seeds.path()).await, Ok(Vec::new()));
}

#[tokio::test]
async fn a_file_that_commits_is_named_and_the_run_says_to_reset() {
    let container = PostgresContainer::start().await;
    let folder = seed_folder("commit")
        .with(
            "20261116000001_first.sql",
            "CREATE TABLE public.first (id int);",
        )
        .with(
            "20261116000002_commits.sql",
            "INSERT INTO public.first VALUES (1);\nCOMMIT;",
        )
        .with(
            "20261116000003_third.sql",
            "CREATE TABLE public.third (id int);",
        );

    let error = seed(&url_of(&container), folder.path()).await.unwrap_err();

    assert_eq!(
        error,
        SeedError::EndedTransaction {
            file: "20261116000002_commits.sql".to_owned()
        }
    );
    assert!(error.to_string().ends_with("run just db-reset"), "{error}");
    // What ran up to the COMMIT stayed, which is why the run has to start again.
    assert!(table_exists(&container, "first").await);
    assert!(!table_exists(&container, "third").await);
}

#[tokio::test]
async fn a_file_that_commits_and_then_fails_is_named_for_ending_the_transaction() {
    let container = PostgresContainer::start().await;
    let folder = seed_folder("commit-then-fail")
        .with(
            "20261116000001_first.sql",
            "CREATE TABLE public.first (id int);",
        )
        .with(
            "20261116000002_commits.sql",
            "COMMIT;\nINSERT INTO public.nowhere VALUES (1);",
        );

    let error = seed(&url_of(&container), folder.path()).await.unwrap_err();

    // Its failure rolled back nothing that ran before the COMMIT.
    assert_eq!(
        error,
        SeedError::EndedTransaction {
            file: "20261116000002_commits.sql".to_owned()
        }
    );
    assert!(table_exists(&container, "first").await);
}

#[tokio::test]
async fn a_file_that_ends_the_transaction_in_any_other_way_is_named_too() {
    let container = PostgresContainer::start().await;
    for (number, ending) in [
        (1, "ROLLBACK;"),
        // A transaction open again is not the run's.
        (2, "COMMIT;\nBEGIN;"),
    ] {
        let folder = seed_folder(&format!("ending-{number}"))
            .with("20261116000001_ends.sql", format!("SELECT 1;\n{ending}"));

        let error = seed(&url_of(&container), folder.path()).await.unwrap_err();

        assert_eq!(
            error,
            SeedError::EndedTransaction {
                file: "20261116000001_ends.sql".to_owned()
            },
            "{ending}"
        );
    }
}

/// Seeds a folder whose first file creates `public.first`, whose second inserts a row there and
/// ends the run's transaction as `second` does, and whose third fails, as it does when it runs.
/// The run must name the second for ending the transaction, and never say that nothing was
/// applied, since the row it committed stays.
async fn assert_named_for_ending_the_transaction(test: &str, second: &str) {
    let container = PostgresContainer::start().await;
    let folder = seed_folder(test)
        .with(
            "20261116000001_first.sql",
            "CREATE TABLE public.first (id int);",
        )
        .with("20261116000002_ends.sql", second)
        .with(
            "20261116000003_fails.sql",
            "INSERT INTO public.nowhere VALUES (3);",
        );

    let error = seed(&url_of(&container), folder.path()).await.unwrap_err();

    assert_eq!(
        error,
        SeedError::EndedTransaction {
            file: "20261116000002_ends.sql".to_owned()
        },
        "{second}"
    );
    assert!(
        !error.to_string().contains("nothing was applied"),
        "{error}"
    );
    assert_eq!(
        count(&container, "SELECT count(*) FROM public.first").await,
        1,
        "{second}"
    );
}

#[tokio::test]
async fn a_file_that_commits_then_fails_in_a_transaction_of_its_own_is_named_for_ending_the_run_s()
{
    assert_named_for_ending_the_transaction(
        "commit-begin-fail",
        "BEGIN;\nINSERT INTO public.first VALUES (1);\nCOMMIT;\nBEGIN;\n\
         INSERT INTO public.nowhere VALUES (2);",
    )
    .await;
}

#[tokio::test]
async fn a_file_that_commits_and_chains_then_fails_is_named_for_ending_the_transaction() {
    assert_named_for_ending_the_transaction(
        "commit-and-chain",
        "INSERT INTO public.first VALUES (1);\nCOMMIT AND CHAIN;\n\
         INSERT INTO public.nowhere VALUES (2);",
    )
    .await;
}

#[tokio::test]
async fn a_file_that_sets_in_a_transaction_of_its_own_what_marked_the_run_s_is_named_for_it() {
    // The run once marked its transaction with this setting, which a file can set again.
    assert_named_for_ending_the_transaction(
        "forged-local-marker",
        "INSERT INTO public.first VALUES (1);\nCOMMIT;\nBEGIN;\n\
         SELECT set_config('barras.seed_run', 'on', true);",
    )
    .await;
}

#[tokio::test]
async fn a_file_that_sets_for_the_session_what_marked_the_run_s_transaction_is_named_for_it() {
    // Set for the session, the old marker outlived the transaction that the file committed.
    assert_named_for_ending_the_transaction(
        "forged-session-marker",
        "INSERT INTO public.first VALUES (1);\nSET barras.seed_run = 'on';\nCOMMIT;",
    )
    .await;
}

#[tokio::test]
async fn a_file_that_fails_under_a_savepoint_named_as_the_run_s_in_its_own_transaction_is_named() {
    // Rolling back to the savepoint works in the file's transaction too: its id tells them apart.
    assert_named_for_ending_the_transaction(
        "forged-savepoint",
        "INSERT INTO public.first VALUES (1);\nCOMMIT;\nBEGIN;\nSAVEPOINT barras_seed_file;\n\
         INSERT INTO public.nowhere VALUES (2);",
    )
    .await;
}

#[tokio::test]
async fn a_file_may_roll_back_to_savepoints_of_its_own() {
    let container = PostgresContainer::start().await;
    let folder = seed_folder("own-savepoints")
        .with(
            "20261116000001_first.sql",
            "CREATE TABLE public.first (id int);\nSAVEPOINT mine;\n\
             INSERT INTO public.first VALUES (1);\nROLLBACK TO SAVEPOINT mine;\n\
             INSERT INTO public.first VALUES (2);",
        )
        .with(
            "20261116000002_second.sql",
            "INSERT INTO public.first VALUES (3);",
        );

    let applied = seed(&url_of(&container), folder.path()).await.unwrap();

    assert_eq!(
        files(&applied),
        ["20261116000001_first.sql", "20261116000002_second.sql"]
    );
    let ids: Vec<i32> = sqlx::query_scalar("SELECT id FROM public.first ORDER BY id")
        .fetch_all(&mut connect(&container).await)
        .await
        .unwrap();
    assert_eq!(ids, [2, 3]);
}

#[tokio::test]
async fn a_file_that_leaves_the_connection_waiting_for_copy_data_fails_at_once() {
    // `COPY … FROM stdin` waits for data that the run never sends, and so would any question the
    // run asked after it.
    let container = PostgresContainer::start().await;
    let file = "CREATE TABLE public.copied (id int);\nCOPY public.copied FROM stdin;";
    let folder = seed_folder("copy").with("20261116000001_copy.sql", file);

    let error = tokio::time::timeout(
        Duration::from_secs(5),
        seed(&url_of(&container), folder.path()),
    )
    .await
    .expect("the run waited on its connection")
    .unwrap_err();

    assert_eq!(
        error,
        SeedError::Failed {
            file: "20261116000001_copy.sql".to_owned(),
            failure: SeedFailure::Unavailable(DatabaseUnavailable::ProtocolViolated),
        }
    );
    // The run cannot tell whether the file ended its transaction before the COPY.
    assert!(
        !error.to_string().contains("nothing was applied"),
        "{error}"
    );
    // Closed: the session that ran the file ends, and its transaction with it.
    let deadline = Instant::now() + Duration::from_secs(5);
    while count_sessions_running(&container, file).await != 0 {
        assert!(
            Instant::now() < deadline,
            "the session of the run outlived it"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(!table_exists(&container, "copied").await);
}

#[tokio::test]
async fn a_file_that_ends_its_own_session_after_a_commit_is_never_said_to_have_applied_nothing() {
    let container = PostgresContainer::start().await;
    let folder = seed_folder("terminate")
        .with(
            "20261116000001_first.sql",
            "CREATE TABLE public.first (id int);",
        )
        .with(
            "20261116000002_ends.sql",
            "INSERT INTO public.first VALUES (1);\nCOMMIT;\n\
             SELECT pg_terminate_backend(pg_backend_pid());",
        );

    let error = seed(&url_of(&container), folder.path()).await.unwrap_err();

    // The session is gone, and the run cannot ask what became of its transaction.
    let SeedError::Failed {
        file,
        failure: SeedFailure::Unavailable(_),
    } = &error
    else {
        panic!("{error:?}");
    };
    assert_eq!(file, "20261116000002_ends.sql");
    assert!(
        !error.to_string().contains("nothing was applied"),
        "{error}"
    );
    assert_eq!(
        count(&container, "SELECT count(*) FROM public.first").await,
        1
    );
}

/// The sessions whose last statement is `sql`, as Postgres counts them.
async fn count_sessions_running(container: &PostgresContainer, sql: &str) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM pg_stat_activity WHERE query = $1")
        .bind(sql)
        .fetch_one(&mut connect(container).await)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_position_after_characters_of_several_bytes_counts_characters() {
    let container = PostgresContainer::start().await;
    // `🦀` takes four bytes and `ñ` two; the server counts each as one character.
    let folder = seed_folder("multibyte").with(
        "20261116000001_crabs.sql",
        "SELECT '🦀🦀ñ' AS text; SELEC 1;",
    );

    let error = seed(&url_of(&container), folder.path()).await.unwrap_err();

    let SeedError::Failed {
        failure: SeedFailure::Server {
            sqlstate, position, ..
        },
        ..
    } = error
    else {
        panic!("{error:?}");
    };
    assert_eq!(sqlstate.as_deref(), Some("42601"));
    assert_eq!(
        position,
        Some(ErrorPosition {
            line: 1,
            column: 23
        })
    );
}

#[tokio::test]
async fn a_constraint_checked_at_commit_fails_the_run_and_leaves_nothing() {
    let container = PostgresContainer::start().await;
    let folder = seed_folder("deferred").with(
        "20261116000001_orphan.sql",
        "CREATE TABLE public.parent (id int PRIMARY KEY);
         CREATE TABLE public.child (
             parent int REFERENCES public.parent DEFERRABLE INITIALLY DEFERRED
         );
         INSERT INTO public.child VALUES (1);",
    );

    let error = seed(&url_of(&container), folder.path()).await.unwrap_err();

    let SeedError::Commit(SeedFailure::Server {
        sqlstate, position, ..
    }) = error
    else {
        panic!("{error:?}");
    };
    assert_eq!(sqlstate.as_deref(), Some("23503"));
    assert_eq!(position, None);
    assert!(!table_exists(&container, "parent").await);
}

#[tokio::test]
async fn a_file_that_cannot_be_read_stops_the_run_before_it_connects() {
    // Nothing listens at this port: a run that connected would fail with another error.
    let url = DatabaseUrl::parse(&format!(
        "postgres://barras:{PASSWORD}@127.0.0.1:{}/barras",
        closed_port()
    ))
    .unwrap();
    let folder = seed_folder("latin1")
        .with("20261116000001_first.sql", "SELECT 1;")
        // `é` in Latin-1, which is not UTF-8.
        .with("20261116000002_latin1.sql", b"SELECT '\xe9';");

    let error = seed(&url, folder.path()).await.unwrap_err();

    assert_eq!(
        error,
        SeedError::File {
            file: "20261116000002_latin1.sql".to_owned(),
            kind: io::ErrorKind::InvalidData,
        }
    );
}

#[tokio::test]
async fn a_database_that_does_not_answer_is_named_in_a_fixed_sentence() {
    let url = DatabaseUrl::parse(&format!(
        "postgres://barras:{PASSWORD}@127.0.0.1:{}/barras",
        closed_port()
    ))
    .unwrap();
    let folder = seed_folder("unreachable").with("20261116000001_first.sql", "SELECT 1;");

    let error = seed(&url, folder.path()).await.unwrap_err();

    assert_eq!(
        error,
        SeedError::Unavailable(DatabaseUnavailable::ConnectionFailed(
            io::ErrorKind::ConnectionRefused
        ))
    );
    assert_eq!(
        error.to_string(),
        "cannot seed the database: the connection failed: connection refused"
    );
}

#[tokio::test]
async fn a_refused_password_is_named_by_its_sqlstate_alone() {
    let container = PostgresContainer::start().await;
    let wrong = container
        .url()
        .replace("barras:barras@", &format!("barras:{PASSWORD}@"));
    let folder = seed_folder("password").with("20261116000001_first.sql", "SELECT 1;");

    let error = seed(&DatabaseUrl::parse(&wrong).unwrap(), folder.path())
        .await
        .unwrap_err();

    assert_eq!(
        error.to_string(),
        "cannot seed the database: the server refused it with SQLSTATE 28P01"
    );
    assert!(!format!("{error:?}").contains(PASSWORD));
}

/// The demo user's id, which the seed of `seeds/` writes.
const DEMO: &str = "01a26cb3-0000-7000-8000-00000000de30";

/// The seeds of the repository, which `just db-seed` applies.
fn repository_seeds() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../seeds")
}

/// What the demo user's account, settings, onboarding, money accounts and investments hold, read
/// through the repositories.
struct Demo {
    accounts: AccountRepository,
    settings: SettingsRepository,
    onboarding: OnboardingRepository,
    capital: CapitalAccountRepository,
    categories: CapitalCategoryRepository,
    transactions: CapitalTransactionRepository,
    repetitions: CapitalRepetitionRepository,
    transfers: CapitalTransferRepository,
    drafts: CapitalDraftRepository,
    investments: CapitalInvestmentRepository,
    budgets: BudgetRepository,
    goals: GoalRepository,
}

impl Demo {
    async fn migrated(container: &PostgresContainer) -> Self {
        let url = url_of(container);
        migrate(&url).await.unwrap();
        let pools = Pools::new("barras-api", &url, &url, NonZeroU32::new(2).unwrap());
        Self {
            accounts: AccountRepository::new(&pools),
            settings: SettingsRepository::new(&pools),
            onboarding: OnboardingRepository::new(&pools),
            capital: CapitalAccountRepository::new(&pools),
            categories: CapitalCategoryRepository::new(&pools),
            transactions: CapitalTransactionRepository::new(&pools),
            repetitions: CapitalRepetitionRepository::new(&pools),
            transfers: CapitalTransferRepository::new(&pools),
            drafts: CapitalDraftRepository::new(&pools),
            investments: CapitalInvestmentRepository::new(&pools),
            budgets: BudgetRepository::new(&pools),
            goals: GoalRepository::new(&pools),
        }
    }

    fn user() -> UserId {
        UserId::from_uuid(Uuid::parse_str(DEMO).unwrap())
    }

    async fn read(&self) -> (Account, Settings, Onboarding, Vec<CapitalAccount>) {
        (
            self.accounts.me(Self::user()).await.unwrap(),
            self.settings.read(Self::user()).await.unwrap(),
            self.onboarding.read(Self::user()).await.unwrap(),
            self.capital.list(Self::user()).await.unwrap(),
        )
    }

    /// Every income and expense, oldest first.
    async fn transactions(&self) -> Vec<Transaction> {
        let limit = PageLimit::new(PageLimit::MAX).unwrap();
        let every = TransactionFilter::default();
        let page = self.transactions.list(Self::user(), every, limit, None);
        let page = page.await.unwrap();
        assert_eq!(page.next, None);
        page.items.into_iter().rev().collect()
    }

    async fn transfers(&self) -> Vec<Transfer> {
        let limit = PageLimit::new(PageLimit::MAX).unwrap();
        let page = self.transfers.list(Self::user(), None, limit, None);
        page.await.unwrap().items
    }

    /// Each investment, in the order the list gives, with all its movements, newest first.
    async fn investments(&self) -> Vec<(Investment, Vec<Movement>)> {
        let limit = PageLimit::new(PageLimit::MAX).unwrap();
        let mut read = Vec::new();
        for investment in self.investments.list(Self::user()).await.unwrap() {
            let page = self
                .investments
                .movements(Self::user(), investment.id, limit, None)
                .await
                .unwrap();
            assert_eq!(page.next, None, "{}", investment.name.as_str());
            read.push((investment, page.items));
        }
        read
    }
}

/// The seeds' fixed time, 2026-12-16 12:00 UTC: when the demo user completed the onboarding,
/// opened its accounts and recorded its investments.
fn seeded_at() -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_797_422_400).unwrap()
}

fn demo_settings() -> Settings {
    Settings {
        display_currency: Some(Currency::COP),
        language: None,
        home_period: None,
        time_zone: None,
        tours_seen: vec![],
        progress: Progress::new(7, Some(seeded_at())).unwrap(),
        notifications: Notifications::default(),
    }
}

fn demo_onboarding() -> Onboarding {
    Onboarding {
        progress: Progress::new(7, Some(seeded_at())).unwrap(),
        preferences: Preferences {
            display_currency: Some(Currency::COP),
            cryptos: Some(Picks::new(vec![Crypto::Btc, Crypto::Eth]).unwrap()),
            stock_interest: Some(StockInterest::Interested),
        },
        institutions: Some(
            Picks::new(vec![
                Institution::Bancolombia,
                Institution::Nequi,
                Institution::Binance,
            ])
            .unwrap(),
        ),
        income: Some(
            Income::new(
                Currency::COP,
                Decimal::new(450_000_000, 2),
                Some(Decimal::new(520_000_000, 2)),
            )
            .unwrap(),
        ),
        fixed_expenses: Some(
            FixedExpenses::new(
                Picks::new(vec![
                    ExpenseKind::Housing,
                    ExpenseKind::Utilities,
                    ExpenseKind::Transport,
                ])
                .unwrap(),
                Currency::COP,
                Decimal::new(210_000_000, 2),
            )
            .unwrap(),
        ),
        budget_plan: Some(PlanChoice::new(BudgetPlan::Balanced, None, None, None).unwrap()),
        goals: Some(Goals::new(vec![Goal::SaveForGoal, Goal::GrowMoney]).unwrap()),
    }
}

/// The demo user's accounts, in the order the list gives: their one time, then their ids.
fn demo_accounts() -> Vec<CapitalAccount> {
    let account = |id: &str,
                   name: &str,
                   kind: AccountKind,
                   institution: Option<Institution>,
                   currency: Currency,
                   balance: Decimal,
                   opening_balance: Option<Decimal>| CapitalAccount {
        id: AccountId::from_uuid(Uuid::parse_str(id).unwrap()),
        name: Name::parse(name).unwrap(),
        kind,
        institution,
        currency,
        balance: Balance::new(balance).unwrap(),
        opening_balance: opening_balance.map(|opening| Balance::new(opening).unwrap()),
        created_at: seeded_at(),
        updated_at: seeded_at(),
    };
    vec![
        account(
            "01a26cb3-0000-7000-8000-0000000ac001",
            "Savings",
            AccountKind::Bank,
            Some(Institution::Bancolombia),
            Currency::COP,
            Decimal::new(325_000_000, 2),
            Some(Decimal::new(46_705_050, 2)),
        ),
        account(
            "01a26cb3-0000-7000-8000-0000000ac002",
            "Trading",
            AccountKind::Exchange,
            Some(Institution::Binance),
            Currency::USD,
            Decimal::new(120_050, 2),
            None,
        ),
        account(
            "01a26cb3-0000-7000-8000-0000000ac003",
            "Wallet",
            AccountKind::Cash,
            None,
            Currency::COP,
            Decimal::new(18_000_000, 2),
            Some(Decimal::new(35_700_000, 2)),
        ),
        account(
            "01a26cb3-0000-7000-8000-0000000ac004",
            "Credit card",
            AccountKind::CreditCard,
            Some(Institution::Bancolombia),
            Currency::COP,
            Decimal::new(-12_430_000, 2),
            Some(Decimal::new(-13_440_000, 2)),
        ),
    ]
}

/// The figures that the database keeps for each investment are those its movements give.
fn assert_replayed(investments: &[(Investment, Vec<Movement>)]) {
    for (investment, movements) in investments {
        let stored = Figures {
            quantity: investment.quantity,
            last_price: investment.last_price,
            value: investment.value,
        };
        let replayed = replay(investment.class, movements).unwrap();
        assert_eq!(
            plain(stored),
            plain(replayed),
            "{}: stored, then replayed",
            investment.name.as_str()
        );
    }
}

/// The quantity, the last price and the value as numbers, since the `Debug` of their types hides
/// them and a wrong figure in a seed must be told: the demo user's are made up.
fn plain(figures: Figures) -> (Decimal, Option<Decimal>, Decimal) {
    (
        figures.quantity.decimal(),
        figures.last_price.map(|price| price.decimal()),
        figures.value.amount(),
    )
}

fn assert_named(account: &Account) {
    assert_eq!(account.name, Some(PersonName::parse("Demo").unwrap()));
    assert_eq!(
        account.phone,
        Some(PhoneNumber::parse("+12025550143").unwrap())
    );
}

/// Every row the seed writes or changes, as text, to tell that a run changed none.
async fn demo_rows(container: &PostgresContainer) -> String {
    sqlx::query_scalar(
        "SELECT concat_ws(' | ',
             (SELECT json_agg(u)::text FROM barras.users u),
             (SELECT json_agg(i)::text FROM barras.user_identities i),
             (SELECT json_agg(c)::text FROM barras.user_consents c),
             (SELECT json_agg(s)::text FROM barras.user_settings s),
             (SELECT json_agg(f)::text FROM barras.financial_profiles f),
             (SELECT json_agg(a)::text FROM barras.accounts a),
             (SELECT json_agg(v)::text FROM barras.investments v),
             (SELECT json_agg(m)::text FROM barras.investment_movements m),
             (SELECT json_agg(c)::text FROM barras.categories c),
             (SELECT json_agg(t)::text FROM barras.transactions t),
             (SELECT json_agg(r)::text FROM barras.repetitions r),
             (SELECT json_agg(t)::text FROM barras.transfers t),
             (SELECT json_agg(b)::text FROM barras.budgets b),
             (SELECT json_agg(g)::text FROM barras.goals g),
             (SELECT json_agg(c)::text FROM barras.goal_contributions c),
             (SELECT json_agg(d)::text FROM barras.transaction_drafts d))",
    )
    .fetch_one(&mut connect(container).await)
    .await
    .unwrap()
}

#[tokio::test]
async fn the_seeds_give_the_demo_user_a_name_a_phone_number_settings_an_onboarding_and_accounts() {
    let container = PostgresContainer::start().await;
    let demo = Demo::migrated(&container).await;

    seed(&url_of(&container), &repository_seeds())
        .await
        .unwrap();

    let (account, settings, onboarding, accounts) = demo.read().await;
    assert_named(&account);
    assert_eq!(settings, demo_settings());
    assert_eq!(onboarding, demo_onboarding());
    assert_eq!(accounts, demo_accounts());
}

#[tokio::test]
async fn a_demo_user_seeded_before_bar_19_gets_its_name_and_a_second_run_changes_nothing() {
    let container = PostgresContainer::start().await;
    let demo = Demo::migrated(&container).await;
    // The row the seed wrote before BAR-19 gave users a name and a phone number.
    execute(
        &container,
        "INSERT INTO barras.users (id, email, role, created_at)
         VALUES ('01a26cb3-0000-7000-8000-00000000de30', 'demo@barras.test', 'trader', now())",
    )
    .await;

    seed(&url_of(&container), &repository_seeds())
        .await
        .unwrap();
    let rows = demo_rows(&container).await;
    seed(&url_of(&container), &repository_seeds())
        .await
        .unwrap();

    let (account, settings, onboarding, accounts) = demo.read().await;
    assert_named(&account);
    assert_eq!(settings, demo_settings());
    assert_eq!(onboarding, demo_onboarding());
    assert_eq!(accounts, demo_accounts());
    assert_eq!(demo_rows(&container).await, rows);
}

#[tokio::test]
async fn each_seeded_investment_stores_the_figures_its_movements_give() {
    let container = PostgresContainer::start().await;
    let demo = Demo::migrated(&container).await;

    seed(&url_of(&container), &repository_seeds())
        .await
        .unwrap();

    let investments = demo.investments().await;
    let described: Vec<_> = investments
        .iter()
        .map(|(investment, movements)| {
            let oldest_first: Vec<_> = movements.iter().rev().map(Movement::kind).collect();
            (
                investment.class,
                investment.institution,
                investment.currency,
                investment.instrument,
                oldest_first,
            )
        })
        .collect();
    assert_eq!(
        described,
        [
            (
                AssetClass::Crypto,
                Institution::Binance,
                Currency::USD,
                Some(instrument(BTC_USD)),
                vec![
                    MovementKind::Buy,
                    MovementKind::Buy,
                    MovementKind::Sell,
                    MovementKind::PriceUpdate,
                ],
            ),
            (
                AssetClass::Stocks,
                Institution::Trii,
                Currency::COP,
                Some(instrument(ECOPETROL)),
                vec![MovementKind::Buy, MovementKind::Buy, MovementKind::Dividend],
            ),
            (
                AssetClass::Bank,
                Institution::Bancolombia,
                Currency::COP,
                None,
                vec![MovementKind::Deposit, MovementKind::Interest],
            ),
            (
                AssetClass::Stocks,
                Institution::Trii,
                Currency::COP,
                None,
                vec![MovementKind::Buy],
            ),
        ]
    );
    assert_replayed(&investments);

    // The ids sort as the dates do, and no movement is of a time to come, which the use case would
    // refuse.
    let mut dated: Vec<_> = investments
        .iter()
        .flat_map(|(_, movements)| movements)
        .map(|movement| (movement.occurred_at(), movement.id()))
        .collect();
    dated.sort_unstable();
    assert!(
        dated.is_sorted_by(|one, next| one.0 < next.0 && one.1 < next.1),
        "{dated:?}"
    );
    let now = OffsetDateTime::now_utc();
    assert!(dated.iter().all(|(at, _)| *at <= now), "{dated:?}");
}

// Each is one that the transaction of this month would have started, so the month after is its next.
#[tokio::test]
async fn each_seeded_repetition_is_one_of_the_month_s_transactions_and_records_next_in_the_month_after()
 {
    let container = PostgresContainer::start().await;
    let demo = Demo::migrated(&container).await;

    seed(&url_of(&container), &repository_seeds())
        .await
        .unwrap();

    let repetitions = demo.repetitions.list(Demo::user()).await.unwrap();
    let days: Vec<_> = repetitions
        .iter()
        .map(|one| one.details.day.get())
        .collect();
    assert_eq!(days, [1, 5]);
    let transactions = demo.transactions().await;
    let this_month = Month::of(bogota_date(OffsetDateTime::now_utc()));
    let next_month = Month::of(this_month.last_day().next_day().unwrap());
    for repetition in repetitions {
        let details = &repetition.details;
        assert_eq!(repetition.state, RepetitionState::Active);
        assert_eq!(Month::of(repetition.next_on), next_month);
        assert_eq!(repetition.next_on.day(), details.day.get());
        assert!(transactions.iter().any(|one| {
            let first = &one.details;
            Month::of(bogota_date(first.occurred_at)) == this_month
                && (first.account, first.amount, first.category, &first.note)
                    == (
                        details.account,
                        details.amount,
                        details.category,
                        &details.note,
                    )
        }));
    }
}

/// The listed instruments the demo's Bitcoin and Ecopetrol follow, of the migrations that list
/// Bitstamp's cryptos and the COLCAP's shares (BAR-33 plan, Task 6).
const BTC_USD: &str = "01a295e5-e000-7000-8000-0000000a0001";
const ETH_USD: &str = "01a295e5-e000-7000-8000-0000000a0003";
const ECOPETROL: &str = "01a295e5-e000-7000-8000-0000000a0106";

fn instrument(id: &str) -> InstrumentId {
    InstrumentId::parse(id).unwrap()
}

/// The seed links an investment that follows nothing alone, so a link the person changed since
/// stays theirs.
#[tokio::test]
async fn a_link_the_person_changed_since_stays_on_a_second_run() {
    let container = PostgresContainer::start().await;
    let demo = Demo::migrated(&container).await;
    seed(&url_of(&container), &repository_seeds())
        .await
        .unwrap();
    execute(
        &container,
        "UPDATE barras.investments SET instrument_id = '01a295e5-e000-7000-8000-0000000a0003'
         WHERE id = '01a26cb3-0000-7000-8000-0000000b0001'",
    )
    .await;

    seed(&url_of(&container), &repository_seeds())
        .await
        .unwrap();

    let followed: Vec<_> = demo
        .investments()
        .await
        .into_iter()
        .map(|(investment, _)| investment.instrument)
        .collect();
    assert_eq!(
        followed,
        [
            Some(instrument(ETH_USD)),
            Some(instrument(ECOPETROL)),
            None,
            None
        ]
    );
}

/// A person who deletes a seeded movement keeps it deleted: were it added back alone, the
/// investment's stored figures would no longer be those of its movements.
#[tokio::test]
async fn a_seeded_movement_deleted_since_stays_deleted_on_a_second_run() {
    let container = PostgresContainer::start().await;
    let demo = Demo::migrated(&container).await;
    seed(&url_of(&container), &repository_seeds())
        .await
        .unwrap();
    for (investment, movements) in demo.investments().await {
        demo.investments
            .delete(Demo::user(), investment.id, movements[0].id(), seeded_at())
            .await
            .unwrap();
    }
    let rows = demo_rows(&container).await;

    seed(&url_of(&container), &repository_seeds())
        .await
        .unwrap();

    assert_eq!(demo_rows(&container).await, rows);
    assert_replayed(&demo.investments().await);
    assert_adds_up(&mut connect(&container).await).await;
}

/// How many days before its own a run of the seeds gives the snapshots and the rates (BAR-25 plan
/// S7).
const SEEDED_DAYS: i64 = 35;

/// The day before the machine's, in Bogotá: the last that the seeds write.
fn yesterday() -> Date {
    bogota_date(OffsetDateTime::now_utc())
        .previous_day()
        .unwrap()
}

/// The days of `barras.capital_snapshots`, the latest first.
async fn snapshot_days(container: &PostgresContainer) -> Vec<Date> {
    sqlx::query_scalar("SELECT DISTINCT day FROM barras.capital_snapshots ORDER BY day DESC")
        .fetch_all(&mut connect(container).await)
        .await
        .unwrap()
}

/// The classes and currencies of `barras.capital_snapshots` on each of the days from `first` to
/// `last`: how many days each has a row, and how many figures.
async fn snapshot_classes(
    container: &PostgresContainer,
    first: Date,
    last: Date,
) -> Vec<(String, String, i64, i64)> {
    sqlx::query_as(
        "SELECT class, currency, count(*), count(DISTINCT amount) FROM barras.capital_snapshots
         WHERE day BETWEEN $1 AND $2 GROUP BY class, currency ORDER BY class, currency",
    )
    .bind(first)
    .bind(last)
    .fetch_all(&mut connect(container).await)
    .await
    .unwrap()
}

/// The snapshots and the rates up to `last`, as text, to tell that a later run changed none.
async fn dated_rows(container: &PostgresContainer, last: Date) -> String {
    sqlx::query_scalar(
        "SELECT concat_ws(' | ',
             (SELECT json_agg(s ORDER BY s.day, s.class, s.currency)::text
              FROM barras.capital_snapshots s WHERE s.day <= $1),
             (SELECT json_agg(r ORDER BY r.valid_on, r.currency)::text
              FROM barras.fx_rates r WHERE r.valid_on <= $1))",
    )
    .bind(last)
    .fetch_one(&mut connect(container).await)
    .await
    .unwrap()
}

#[tokio::test]
async fn the_seeds_give_the_demo_user_the_days_before_today_in_the_classes_they_hold() {
    let container = PostgresContainer::start().await;
    migrate(&url_of(&container)).await.unwrap();

    let before = yesterday();
    seed(&url_of(&container), &repository_seeds())
        .await
        .unwrap();
    let after = yesterday();

    let days = snapshot_days(&container).await;
    let last = days[0];
    assert!((before..=after).contains(&last), "the last day is {last}");
    let first = last - time::Duration::days(SEEDED_DAYS - 1);
    let in_a_row: Vec<Date> = (0..SEEDED_DAYS)
        .map(|back| last - time::Duration::days(back))
        .collect();
    assert_eq!(days, in_a_row);

    // What the job itself writes of the demo user's holdings, on a day the seeds left alone.
    let today = last + time::Duration::days(1);
    let url = url_of(&container);
    let pools = Pools::new("barras-ingest", &url, &url, NonZeroU32::new(2).unwrap());
    let written = CapitalSnapshotRepository::new(&pools)
        .record(today, &[], None)
        .await
        .unwrap();
    assert_eq!(written.rows, 4);
    // Each figure moves every day, so that no change in development is 0.
    let seeded: Vec<(String, String, i64, i64)> = snapshot_classes(&container, today, today)
        .await
        .into_iter()
        .map(|(class, currency, _, _)| (class, currency, SEEDED_DAYS, SEEDED_DAYS))
        .collect();
    assert_eq!(snapshot_classes(&container, first, last).await, seeded);
}

#[tokio::test]
async fn the_seeds_give_a_rate_of_each_currency_for_every_day_of_the_snapshots() {
    let container = PostgresContainer::start().await;
    migrate(&url_of(&container)).await.unwrap();

    seed(&url_of(&container), &repository_seeds())
        .await
        .unwrap();

    let days = snapshot_days(&container).await;
    let rates: Vec<(String, i64, i64, Date, Date)> = sqlx::query_as(
        "SELECT currency, count(*), count(DISTINCT cop_per_unit), min(valid_on), max(valid_on)
         FROM barras.fx_rates GROUP BY currency ORDER BY currency",
    )
    .fetch_all(&mut connect(&container).await)
    .await
    .unwrap();
    let every_day = |currency: &str| {
        (
            currency.to_owned(),
            SEEDED_DAYS,
            SEEDED_DAYS,
            days[days.len() - 1],
            days[0],
        )
    };
    assert_eq!(
        rates,
        [every_day("EUR"), every_day("USD"), every_day("VES")]
    );
}

/// The last day with a snapshot, and the last with a rate.
async fn last_days(container: &PostgresContainer) -> (Date, Date) {
    sqlx::query_as(
        "SELECT (SELECT max(day) FROM barras.capital_snapshots),
                (SELECT max(valid_on) FROM barras.fx_rates)",
    )
    .fetch_one(&mut connect(container).await)
    .await
    .unwrap()
}

/// The repository's seeds, run as if it were `now`: Postgres's own clock cannot be set.
async fn seed_at(container: &PostgresContainer, now: &str) {
    let named: String = now.chars().filter(char::is_ascii_digit).collect();
    let mut folder = seed_folder(&format!("at-{named}"));
    for entry in fs::read_dir(repository_seeds()).unwrap() {
        let file = entry.unwrap();
        let sql = fs::read_to_string(file.path()).unwrap();
        let at = sql.replace("now()", &format!("'{now}'::timestamptz"));
        folder = folder.with(file.file_name().to_str().unwrap(), at);
    }
    seed(&url_of(container), folder.path()).await.unwrap();
}

#[tokio::test]
async fn the_seeds_turn_the_day_at_midnight_in_bogota_not_in_utc() {
    let container = PostgresContainer::start().await;
    migrate(&url_of(&container)).await.unwrap();

    seed_at(&container, "2026-12-19 04:59:59+00").await;
    let before = date!(2026 - 12 - 17);
    assert_eq!(last_days(&container).await, (before, before));

    seed_at(&container, "2026-12-19 05:00:00+00").await;
    let after = date!(2026 - 12 - 18);
    assert_eq!(last_days(&container).await, (after, after));
}

/// The seeds run in the middle of a month, at its first instant in Bogotá, which is the first of a
/// year too, and at its last.
#[tokio::test]
async fn the_seeds_give_two_months_and_a_card_payment_that_add_up_to_the_balances() {
    for (now, this, before) in [
        ("2026-12-24 15:00:00+00", "2026-12", "2026-11"),
        ("2027-01-01 05:00:00+00", "2027-01", "2026-12"),
        ("2027-03-01 04:59:59+00", "2027-02", "2027-01"),
    ] {
        let container = PostgresContainer::start().await;
        let demo = Demo::migrated(&container).await;
        seed_at(&container, now).await;

        let [own] = demo
            .categories
            .list(Demo::user())
            .await
            .unwrap()
            .try_into()
            .unwrap();
        assert_eq!(
            (own.kind, own.name.as_str(), own.archived_at),
            (TransactionKind::Expense, "Pets", None)
        );
        let transactions = demo.transactions().await;
        let told: Vec<(String, &str, String)> = transactions
            .iter()
            .map(|kept| {
                let month = Month::of(bogota_date(kept.details.occurred_at));
                let category = match kept.details.category {
                    CategoryChoice::Default(category) => category.code(),
                    CategoryChoice::Own { id, .. } if id == own.id => "Pets",
                    CategoryChoice::Own { .. } => "another",
                };
                let day = month.first_day().to_string();
                let amount = kept.details.amount.amount().to_string();
                (day[..7].to_owned(), category, amount)
            })
            .collect();
        let expected = [
            (before, "salary", "4500000.00"),
            (before, "housing", "1800000.00"),
            (before, "debt", "1650000.00"),
            (before, "Pets", "85000.00"),
            (this, "salary", "4500000.00"),
            (this, "housing", "1800000.00"),
            (this, "groceries", "642750.50"),
            (this, "Pets", "92000.00"),
            (this, "leisure", "189900.00"),
        ]
        .map(|(month, category, amount)| (month.to_owned(), category, amount.to_owned()));
        assert_eq!(told, expected, "{now}");

        let [paid] = demo.transfers().await.try_into().unwrap();
        assert_eq!(
            (
                paid.money.accounts.ids().map(|id| id.to_string()),
                paid.money.sent.amount(),
                Month::of(bogota_date(paid.occurred_at))
                    .first_day()
                    .to_string()
            ),
            (
                [
                    "01a26cb3-0000-7000-8000-0000000ac001".to_owned(),
                    "01a26cb3-0000-7000-8000-0000000ac004".to_owned()
                ],
                Decimal::from(200_000),
                format!("{this}-01")
            ),
            "{now}"
        );

        // None is of a time to come, which the use case would refuse.
        let late: bool = sqlx::query_scalar(
            "SELECT bool_or(occurred_at > $1::timestamptz) FROM (
                 SELECT occurred_at FROM barras.transactions
                 UNION ALL SELECT occurred_at FROM barras.transfers
                 UNION ALL SELECT occurred_at FROM barras.goal_contributions
                 UNION ALL SELECT occurred_at FROM barras.investment_movements) AS done",
        )
        .bind(now)
        .fetch_one(&mut connect(&container).await)
        .await
        .unwrap();
        assert!(!late, "{now}");
        assert_adds_up(&mut connect(&container).await).await;
    }
}

#[tokio::test]
async fn the_seeds_give_a_budget_of_each_kind_and_one_deleted_since_stays_deleted() {
    let container = PostgresContainer::start().await;
    let demo = Demo::migrated(&container).await;
    seed(&url_of(&container), &repository_seeds())
        .await
        .unwrap();

    let budgets = demo.budgets.list(Demo::user()).await.unwrap();
    let told: Vec<_> = budgets
        .iter()
        .map(|budget| {
            let category = budget.category.map(|category| match category {
                BudgetCategory::Default(category) => category.code(),
                BudgetCategory::Own(_) => "their own",
            });
            (category, budget.period, budget.limit.amount().to_string())
        })
        .collect();
    let expected = [
        (None, BudgetPeriod::Month, "3500000.00"),
        (Some("groceries"), BudgetPeriod::Month, "800000.00"),
        (Some("their own"), BudgetPeriod::Month, "90000.00"),
        (Some("dining"), BudgetPeriod::Week, "120000.00"),
    ]
    .map(|(category, period, limit)| (category, period, limit.to_owned()));
    assert_eq!(told, expected);

    let deleted = budgets[0].id;
    demo.budgets.delete(Demo::user(), deleted).await.unwrap();
    seed(&url_of(&container), &repository_seeds())
        .await
        .unwrap();
    let left = demo.budgets.list(Demo::user()).await.unwrap();
    assert_eq!(left, budgets[1..]);
}

#[tokio::test]
async fn the_seeds_give_a_goal_of_each_kind_with_money_there_and_one_closed_since_stays_closed() {
    let container = PostgresContainer::start().await;
    let demo = Demo::migrated(&container).await;
    seed(&url_of(&container), &repository_seeds())
        .await
        .unwrap();
    let user = Demo::user();
    let place = |id: &str| {
        let id = Uuid::parse_str(&format!("01a26cb3-0000-7000-8000-0000000{id}")).unwrap();
        if id.to_string().ends_with("b0001") {
            PlaceId::Investment(barras_goals::domain::place::InvestmentId::from_uuid(id))
        } else {
            PlaceId::Account(barras_goals::domain::place::AccountId::from_uuid(id))
        }
    };
    let (savings, wallet, coins) = (place("ac001"), place("ac003"), place("b0001"));

    let list = |state| demo.goals.list(user, state, PageLimit::DEFAULT, None);
    let active = list(GoalState::Active).await.unwrap().items;
    let achieved = list(GoalState::Achieved).await.unwrap().items;
    let told: Vec<_> = active
        .iter()
        .chain(&achieved)
        .map(|saved| {
            let mut held: Vec<_> = saved
                .held
                .iter()
                .map(|held| (held.place, held.in_place.amount().to_string()))
                .collect();
            held.sort_unstable();
            (
                saved.goal.name.as_str(),
                saved.goal.due_on.is_some(),
                saved.saved().amount().to_string(),
                held,
            )
        })
        .collect();
    let money = |held: &[(PlaceId, &str)]| {
        held.iter()
            .map(|(place, amount)| (*place, (*amount).to_owned()))
            .collect::<Vec<_>>()
    };
    let expected = [
        (
            "Emergency fund",
            false,
            "700000.00".to_owned(),
            money(&[(savings, "500000.00"), (coins, "50.00")]),
        ),
        (
            "Trip to Cartagena",
            true,
            "1000000.00".to_owned(),
            money(&[(savings, "950000.00"), (wallet, "50000.00")]),
        ),
        (
            "Headphones",
            false,
            "250000.00".to_owned(),
            money(&[(savings, "250000.00")]),
        ),
    ];
    assert_eq!(told, expected);
    assert_eq!(
        achieved[0].saved().amount(),
        achieved[0].goal.target.amount()
    );

    // No place has less than the goals say it keeps for them.
    let places = [savings, wallet, coins];
    let set_aside = demo.goals.set_aside(user, &places).await.unwrap();
    let accounts = demo.capital.list(user).await.unwrap();
    let investments = demo.investments.list(user).await.unwrap();
    for row in set_aside {
        let there = match row.place {
            PlaceId::Account(id) => accounts
                .iter()
                .find(|account| account.id.as_uuid() == id.as_uuid())
                .map(|account| account.balance.amount()),
            PlaceId::Investment(id) => investments
                .iter()
                .find(|investment| investment.id.as_uuid() == id.as_uuid())
                .map(|investment| investment.value.amount()),
        };
        assert!(there.unwrap() >= row.amount.amount(), "{row:?}");
    }

    let closed = active[0].goal.id;
    let now = OffsetDateTime::now_utc();
    demo.goals.close(user, closed, now).await.unwrap();
    seed(&url_of(&container), &repository_seeds())
        .await
        .unwrap();
    assert_eq!(list(GoalState::Active).await.unwrap().items, active[1..]);
    assert_eq!(list(GoalState::Closed).await.unwrap().items.len(), 1);
}

#[tokio::test]
async fn the_seeds_give_two_drafts_that_wait_and_one_discarded_since_stays_so() {
    let container = PostgresContainer::start().await;
    let demo = Demo::migrated(&container).await;
    seed(&url_of(&container), &repository_seeds())
        .await
        .unwrap();
    let waiting = async || {
        let page = demo.drafts.list(Demo::user(), PageLimit::DEFAULT, None);
        page.await.unwrap().items
    };

    let drafts = waiting().await;
    let told: Vec<_> = drafts
        .iter()
        .map(|draft| {
            let proposal = draft.proposal.as_ref().unwrap();
            (proposal.account.is_some(), proposal.parts.amount.is_some())
        })
        .collect();
    assert_eq!(told, [(true, true), (false, false)]);

    let now = OffsetDateTime::now_utc();
    let discarded = demo.drafts.discard(Demo::user(), drafts[0].id, now);
    discarded.await.unwrap();
    seed(&url_of(&container), &repository_seeds())
        .await
        .unwrap();
    assert_eq!(waiting().await, drafts[1..]);
}

/// Were a deleted one added back alone, the balance would no longer count it.
#[tokio::test]
async fn a_seeded_transaction_or_transfer_deleted_since_stays_deleted_on_a_second_run() {
    let container = PostgresContainer::start().await;
    let demo = Demo::migrated(&container).await;
    seed(&url_of(&container), &repository_seeds())
        .await
        .unwrap();
    let first = demo.transactions().await[0].id;
    demo.transactions
        .delete(Demo::user(), first, seeded_at())
        .await
        .unwrap();
    let paid = demo.transfers().await[0].id;
    demo.transfers
        .delete(Demo::user(), paid, seeded_at())
        .await
        .unwrap();
    let rows = demo_rows(&container).await;

    seed(&url_of(&container), &repository_seeds())
        .await
        .unwrap();

    assert_eq!(demo_rows(&container).await, rows);
    assert_adds_up(&mut connect(&container).await).await;
}

#[tokio::test]
async fn a_second_run_leaves_the_snapshots_and_the_rates_of_the_first() {
    let container = PostgresContainer::start().await;
    migrate(&url_of(&container)).await.unwrap();
    seed(&url_of(&container), &repository_seeds())
        .await
        .unwrap();
    let last = snapshot_days(&container).await[0];
    let rows = dated_rows(&container, last).await;

    seed(&url_of(&container), &repository_seeds())
        .await
        .unwrap();

    assert_eq!(dated_rows(&container, last).await, rows);
}

// The day is two before the last the seeds write, so that midnight may pass during the test.
#[tokio::test]
async fn a_day_the_job_wrote_and_a_rate_it_stored_are_left_as_they_are() {
    let container = PostgresContainer::start().await;
    migrate(&url_of(&container)).await.unwrap();
    let day = yesterday() - time::Duration::days(2);
    execute(
        &container,
        "INSERT INTO barras.users (id, email, role, created_at)
         VALUES ('01a26cb3-0000-7000-8000-00000000de30', 'demo@barras.test', 'trader', now())",
    )
    .await;
    sqlx::query(
        "INSERT INTO barras.capital_snapshots (user_id, day, class, currency, amount)
         SELECT id, $1, 'bank', 'COP', 7 FROM barras.users",
    )
    .bind(day)
    .execute(&mut connect(&container).await)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO barras.fx_rates (currency, valid_on, cop_per_unit, source, fetched_at)
         VALUES ('USD', $1, 4000, 'datos_gov_co', now())",
    )
    .bind(day)
    .execute(&mut connect(&container).await)
    .await
    .unwrap();

    seed(&url_of(&container), &repository_seeds())
        .await
        .unwrap();

    assert_eq!(snapshot_days(&container).await.len() as i64, SEEDED_DAYS);
    assert_eq!(
        snapshot_classes(&container, day, day).await,
        [("bank".to_owned(), "COP".to_owned(), 1, 1)]
    );
    let kept: (Decimal, Decimal) = sqlx::query_as(
        "SELECT amount, cop_per_unit
         FROM barras.capital_snapshots JOIN barras.fx_rates ON valid_on = day
         WHERE day = $1 AND fx_rates.currency = 'USD'",
    )
    .bind(day)
    .fetch_one(&mut connect(&container).await)
    .await
    .unwrap();
    assert_eq!(kept, (Decimal::from(7), Decimal::from(4000)));
}

/// Every headline kept, with its tags, as one text.
async fn headline_rows(container: &PostgresContainer) -> String {
    sqlx::query_scalar(
        "SELECT string_agg(kept::text || COALESCE(tag::text, ''), E'\\n'
                           ORDER BY kept.id, tag.instrument_id)
         FROM barras.headlines AS kept
         LEFT JOIN barras.headline_instruments AS tag ON tag.headline_id = kept.id",
    )
    .fetch_one(&mut connect(container).await)
    .await
    .unwrap()
}

#[tokio::test]
async fn the_seeds_give_headlines_tagged_as_the_job_would_and_a_second_run_changes_nothing() {
    let container = PostgresContainer::start().await;
    migrate(&url_of(&container)).await.unwrap();
    let started = OffsetDateTime::now_utc();

    seed(&url_of(&container), &repository_seeds())
        .await
        .unwrap();

    let url = url_of(&container);
    let pools = Pools::new("int_seed", &url, &url, NonZeroU32::new(2).unwrap());
    let aliases: Vec<InstrumentAlias> = MarketsInstrumentRepository::new(&pools)
        .aliases()
        .await
        .unwrap()
        .into_iter()
        .map(|named| InstrumentAlias {
            instrument: named.instrument,
            alias: named.alias.as_str().to_owned(),
        })
        .collect();
    let kept = HeadlineRepository::new(&pools)
        .newest(None, None, 50)
        .await
        .unwrap();
    assert_eq!(kept.len(), 12, "more than the 8 of Lite");
    assert!(started - kept[0].headline.published_at() < time::Duration::hours(1));
    for one in &kept {
        let title = one.headline.title();
        let mut named = instruments_in(title, &aliases);
        named.sort_by_key(InstrumentId::as_uuid);
        assert_eq!(one.instruments, named, "{title}");
        assert_eq!(one.headline.section(), Some("economia"), "{title}");
    }
    let tagged = kept.iter().filter(|one| !one.instruments.is_empty());
    assert_eq!(tagged.count(), 5);

    let rows = headline_rows(&container).await;
    seed(&url_of(&container), &repository_seeds())
        .await
        .unwrap();
    assert_eq!(headline_rows(&container).await, rows);
}

/// Every quote, bar and trend kept, as one text, and how many of each.
async fn market_rows(container: &PostgresContainer) -> (String, i64, i64, i64) {
    sqlx::query_as(
        "SELECT concat_ws(' | ',
             (SELECT json_agg(q ORDER BY q.instrument_id)::text FROM barras.quotes_latest q),
             (SELECT json_agg(b ORDER BY b.instrument_id, b.interval, b.starts_at)::text
              FROM barras.market_bars b),
             (SELECT json_agg(t ORDER BY t.rank)::text FROM barras.trends t)),
             (SELECT count(*) FROM barras.quotes_latest),
             (SELECT count(*) FROM barras.market_bars),
             (SELECT count(*) FROM barras.trends)",
    )
    .fetch_one(&mut connect(container).await)
    .await
    .unwrap()
}

#[tokio::test]
async fn the_seeds_give_the_trends_the_domain_scores_for_their_quotes_and_headlines() {
    let container = PostgresContainer::start().await;
    migrate(&url_of(&container)).await.unwrap();
    let started = OffsetDateTime::now_utc();

    seed(&url_of(&container), &repository_seeds())
        .await
        .unwrap();

    let url = url_of(&container);
    let pools = Pools::new("int_seed", &url, &url, NonZeroU32::new(2).unwrap());
    let trends = MarketsTrendRepository::new(&pools);
    let listed = trends.list(50).await.unwrap();
    assert_eq!(listed.len(), 12, "more than the 8 of Lite");
    let at = listed[0].trend.computed_at;
    assert!(started - at < time::Duration::minutes(5), "{at}");

    // What a run of the job reads, at the time the seed gives its ranking.
    let activity = trends
        .activity(trend::current_after(at), trend::surge_days(at))
        .await
        .unwrap();
    let headlines = HeadlineRepository::new(&pools)
        .tagged_counts(trend::current_after(at))
        .await
        .unwrap();
    let signals = activity.into_iter().map(|activity| TrendSignals {
        headlines: headlines
            .get(&activity.instrument)
            .copied()
            .unwrap_or_default(),
        activity,
    });
    let scored = trend::score(signals.collect(), at);
    let expected: Vec<_> = scored
        .items
        .iter()
        .map(|one| {
            let symbol = one.symbol.as_str();
            (symbol, one.rank, one.score, one.reasons.as_slice(), at)
        })
        .collect();
    let seeded: Vec<_> = listed
        .iter()
        .map(|one| {
            let symbol = one.listing.market.instrument.symbol.as_str();
            let trend = &one.trend;
            let reasons = trend.reasons.as_slice();
            (symbol, trend.rank, trend.score, reasons, trend.computed_at)
        })
        .collect();
    assert_eq!(seeded, expected);
    for reason in [
        TrendReason::PriceUp,
        TrendReason::PriceDown,
        TrendReason::InTheNews,
    ] {
        let shown = listed.iter().any(|one| one.trend.reasons.contains(&reason));
        assert!(shown, "{reason:?}");
    }

    // Each quote says what its 24 bars do.
    for one in &listed {
        let quote = one.listing.market.quote.unwrap();
        let closes = &one.listing.sparkline;
        assert_eq!(closes.len(), 24);
        assert_eq!(closes[23].decimal(), quote.price.decimal());
        assert!(started - quote.at < time::Duration::minutes(5));
    }
}

#[tokio::test]
async fn a_second_run_hours_later_changes_no_quote_no_bar_and_no_trend() {
    let container = PostgresContainer::start().await;
    migrate(&url_of(&container)).await.unwrap();
    seed_at(&container, "2026-12-19 12:30:00+00").await;
    let rows = market_rows(&container).await;
    assert_eq!((rows.1, rows.2, rows.3), (12, 288, 12));

    seed_at(&container, "2026-12-19 15:30:00+00").await;

    assert_eq!(market_rows(&container).await, rows);
}

/// A feed that wrote a quote owns the market: an invented figure never lands among a source's.
#[tokio::test]
async fn the_seeds_add_nothing_to_a_market_that_has_a_quote() {
    let container = PostgresContainer::start().await;
    migrate(&url_of(&container)).await.unwrap();
    execute(
        &container,
        "INSERT INTO barras.quotes_latest
         VALUES ('01a295e5-e000-7000-8000-0000000a0003', 3000, 1, 3100, 2900, 5, 15000, now())",
    )
    .await;

    seed(&url_of(&container), &repository_seeds())
        .await
        .unwrap();

    let (_, quotes, bars, trends) = market_rows(&container).await;
    assert_eq!((quotes, bars, trends), (1, 0, 0));
}

/// The official figures and the banks' rates kept, as one text, and how many of each.
async fn figure_rows(container: &PostgresContainer) -> (String, i64, i64) {
    sqlx::query_as(
        "SELECT concat_ws(' | ',
             (SELECT json_agg(o ORDER BY o.series_code, o.period)::text
              FROM barras.indicator_observations o),
             (SELECT json_agg(b ORDER BY b.institution, b.product, b.cut_date, b.min_days)::text
              FROM barras.bank_rates b)),
             (SELECT count(*) FROM barras.indicator_observations),
             (SELECT count(*) FROM barras.bank_rates)",
    )
    .fetch_one(&mut connect(container).await)
    .await
    .unwrap()
}

#[tokio::test]
async fn the_seeds_give_two_years_of_each_official_figure_up_to_the_month_before() {
    let container = PostgresContainer::start().await;
    migrate(&url_of(&container)).await.unwrap();

    let before = Period::containing(bogota_date(OffsetDateTime::now_utc())).back(1);
    seed(&url_of(&container), &repository_seeds())
        .await
        .unwrap();
    let after = Period::containing(bogota_date(OffsetDateTime::now_utc())).back(1);

    let url = url_of(&container);
    let pools = Pools::new("int_seed", &url, &url, NonZeroU32::new(2).unwrap());
    let observations = ObservationRepository::new(&pools);
    for &series in Series::ALL {
        let months = observations.newest(series, None, 50).await.unwrap();
        let last = months[0].period;
        assert!([before, after].contains(&last), "{last}");
        let periods: Vec<_> = months.iter().map(|month| month.period).collect();
        // More than the 12 of Lite.
        let in_a_row: Vec<_> = (0..24).map(|back| last.back(back)).collect();
        assert_eq!(periods, in_a_row, "{series:?}");
    }
    let latest = observations.latest().await.unwrap();
    assert_eq!(latest.len(), Series::ALL.len());
    assert!(latest.iter().all(|figures| figures.previous.is_some()));
}

#[tokio::test]
async fn the_seeds_give_a_cut_of_each_bank_that_still_reports_and_any_the_job_reads_replaces() {
    let container = PostgresContainer::start().await;
    migrate(&url_of(&container)).await.unwrap();

    let before = bogota_date(OffsetDateTime::now_utc());
    seed(&url_of(&container), &repository_seeds())
        .await
        .unwrap();
    let after = bogota_date(OffsetDateTime::now_utc());

    let url = url_of(&container);
    let pools = Pools::new("int_seed", &url, &url, NonZeroU32::new(2).unwrap());
    let rates = BankRateRepository::new(&pools)
        .latest(oldest_shown(after))
        .await
        .unwrap();
    // One day before the 10 that `bank_rates` reads.
    let cut = rates[0].cut_date;
    let eleven = time::Duration::days(11);
    assert!([before - eleven, after - eleven].contains(&cut), "{cut}");
    assert!(rates.iter().all(|rate| rate.cut_date == cut));
    let banks: Vec<_> = by_institution(&rates)
        .into_iter()
        .map(|bank| (bank.institution, bank.savings.is_some(), bank.cdt.is_some()))
        .collect();
    assert_eq!(
        banks,
        [
            (Institution::Bancolombia, true, true),
            (Institution::Davivienda, true, true),
            (Institution::BancoDeBogota, true, true),
            (Institution::Bbva, true, true),
            (Institution::Nu, true, true),
            (Institution::Nequi, true, false),
            (Institution::LuloBank, true, true),
            (Institution::Rappipay, true, false),
        ]
    );

    // The repository reads a term by its shortest day alone, so the longest is compared here.
    let terms: Vec<(i16, Option<i16>)> = sqlx::query_as(
        "SELECT DISTINCT min_days, max_days FROM barras.bank_rates
         WHERE product = 'cdt' ORDER BY min_days",
    )
    .fetch_all(&mut connect(&container).await)
    .await
    .unwrap();
    let days = |days: u16| i16::try_from(days).unwrap();
    let expected = CDT_TERMS.map(|term| (days(term.min_days()), term.max_days().map(days)));
    assert_eq!(terms, expected);
}

#[tokio::test]
async fn a_second_run_a_month_later_changes_no_official_figure_and_no_bank_rate() {
    let container = PostgresContainer::start().await;
    migrate(&url_of(&container)).await.unwrap();
    // The last second of November in Bogotá: the months end with October.
    seed_at(&container, "2026-12-01 04:59:59+00").await;
    let rows = figure_rows(&container).await;
    assert_eq!(rows.1, 48);
    let last: Date = sqlx::query_scalar("SELECT max(period) FROM barras.indicator_observations")
        .fetch_one(&mut connect(&container).await)
        .await
        .unwrap();
    assert_eq!(last, date!(2026 - 10 - 01));

    seed_at(&container, "2027-01-02 12:00:00+00").await;

    assert_eq!(figure_rows(&container).await, rows);
}

/// A figure a job stored owns its series, and a rate it stored the banks'.
#[tokio::test]
async fn the_seeds_add_nothing_to_a_series_or_to_bank_rates_that_a_job_wrote() {
    let container = PostgresContainer::start().await;
    migrate(&url_of(&container)).await.unwrap();
    execute(
        &container,
        "INSERT INTO barras.indicator_observations (series_code, period, value, fetched_at)
         VALUES ('inflation', '2026-11-01', 6.62, now());
         INSERT INTO barras.bank_rates (institution, product, min_days, rate, cut_date)
         VALUES ('nu', 'savings', 0, 8.25, '2026-12-21')",
    )
    .await;

    seed(&url_of(&container), &repository_seeds())
        .await
        .unwrap();

    let url = url_of(&container);
    let pools = Pools::new("int_seed", &url, &url, NonZeroU32::new(2).unwrap());
    let observations = ObservationRepository::new(&pools);
    let kept = observations.newest(Series::Inflation, None, 50).await;
    let kept: Vec<_> = kept.unwrap().iter().map(|of| of.value.value()).collect();
    assert_eq!(kept, [Decimal::new(662, 2)]);
    let seeded = observations.newest(Series::Unemployment, None, 50).await;
    assert_eq!(seeded.unwrap().len(), 24);
    let rates = BankRateRepository::new(&pools)
        .latest(date!(2026 - 12 - 01))
        .await;
    let rates: Vec<_> = rates
        .unwrap()
        .iter()
        .map(|rate| (rate.institution, rate.product, rate.rate.value()))
        .collect();
    assert_eq!(
        rates,
        [(Institution::Nu, BankProduct::Savings, Decimal::new(825, 2))]
    );
}
