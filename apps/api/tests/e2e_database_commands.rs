//! The database commands of the real `barras-api` binary (BAR-4 spec §3.2, §4.2), each against a
//! container of its test's own: `migrate` applies every migration the binary carries, then has
//! nothing to apply, and names a migration that fails with its SQLSTATE; `seed` loads the SQL
//! files of a folder in name order; `reset` rebuilds the database with only the migrations and the
//! seeds. Each reads only its variables and names every one missing or not valid at once; `seed`
//! and `reset` refuse, before any connection, outside `local` and for a database on another
//! machine, and take an option where their folder goes for a request for the usage; and no
//! output shows a password. `retained-consents` prints what is kept under the address on its
//! standard input, and refuses a line that is no address without quoting it (BAR-112 plan S10).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // integration test crate: every item is test code

use std::fs;
use std::io;
use std::net::{Ipv4Addr, TcpListener};
use std::path::Path;
use std::process::Output;
use std::time::{Duration, Instant};

use barras_adapter_crypto::testing::TestKeys;
use barras_adapter_crypto::{HmacKey, RetentionDigests};
use barras_api::{ApiConfig, LocalDatabaseConfig, MigrateConfig};
use barras_identity::domain::email_address::EmailAddress;
use barras_identity::ports::RetentionDigester;
use barras_testkit::process::{BinaryCommand, describe, text};
use barras_testkit::{PostgresContainer, SeedFolder, repository_file};

const BINARY: &str = env!("CARGO_BIN_EXE_barras-api");

/// How long a command may take before the test fails: far longer than any takes, for an
/// instrumented build on a busy machine.
const PATIENCE: Duration = Duration::from_secs(30);

/// How long a refusal may take. It comes before any connection, while a connection to an address
/// that never answers waits for the system's TCP timeout, more than a minute.
const AT_ONCE: Duration = Duration::from_secs(10);

/// The password of every database URL a test gives the binary, which no output may show.
const PASSWORD: &str = "hunter2-secret";

/// What a database URL must look like, as the problem line of either variable says it.
const URL_EXPECTED: &str = "expected a postgres:// URL that names its user, password, host, \
                            port and database, without an IPv6 address in brackets or several \
                            hosts, and without a query string but sslmode=verify-full and \
                            sslrootcert=<absolute path> together, and with PGHOSTADDR unset";

/// Runs `barras-api` with `args` to its end, with `variables` as its whole environment; the last
/// value given for a name wins.
fn run(args: &[&str], variables: &[(&str, &str)]) -> Output {
    let command = args
        .iter()
        .fold(BinaryCommand::new(BINARY), |command, arg| command.arg(arg));
    variables
        .iter()
        .fold(command, |command, (name, value)| command.env(name, value))
        .run_within(PATIENCE)
}

/// Every variable the server reads, each set to a value none of them accepts, then `variables`
/// over them: a command that read one it does not use would stop on it.
fn not_valid_but(variables: &[(&'static str, &'static str)]) -> Vec<(&'static str, &'static str)> {
    ApiConfig::VARIABLES
        .iter()
        .map(|&name| (name, "not-valid"))
        .chain(variables.iter().copied())
        .collect()
}

/// The files of the repository's `migrations/` folder, in name order: every migration the binary
/// carries, since it embeds them when it is built.
fn migration_files() -> Vec<String> {
    let mut files: Vec<String> = fs::read_dir(repository_file("migrations"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| !name.starts_with('.'))
        .collect();
    files.sort();
    files
}

/// One line of standard output per migration the binary carries.
fn every_migration_applied() -> Vec<String> {
    migration_files()
        .iter()
        .map(|file| format!("applied migration {file}"))
        .collect()
}

/// A folder of seed files that the test `test` writes in the target folder.
fn seed_folder(test: &str) -> SeedFolder {
    SeedFolder::new(
        env!("CARGO_TARGET_TMPDIR"),
        &format!("e2e_database_commands-{test}"),
    )
}

/// `path` as an argument of the command line; the target folder's path is UTF-8.
fn arg(path: &Path) -> &str {
    path.to_str().unwrap()
}

/// A folder holding one seed file. With none to apply, `seed` connects to nothing even where it
/// may run, so a refusal of it would prove nothing about connecting.
fn one_seed(test: &str) -> SeedFolder {
    seed_folder(test).with(
        "20261116000001_demo.sql",
        "CREATE TABLE barras.demo (id int);",
    )
}

#[tokio::test]
async fn migrate_applies_every_migration_the_binary_carries_then_has_nothing_to_apply() {
    let container = PostgresContainer::start().await;
    let mut variables = not_valid_but(&[]);
    variables.push(("API_DATABASE_URL", container.url()));

    let first = run(&["migrate"], &variables);
    let second = run(&["migrate"], &variables);

    assert_eq!(first.status.code(), Some(0), "{}", describe(&first));
    let lines: Vec<&str> = text(&first.stdout).lines().collect();
    assert_eq!(lines, every_migration_applied());
    assert_eq!(text(&first.stderr), "");
    assert_eq!(second.status.code(), Some(0), "{}", describe(&second));
    assert_eq!(text(&second.stdout), "no migration to apply\n");
    assert_eq!(text(&second.stderr), "");
    let schema = "SELECT count(*) FROM pg_namespace WHERE nspname = 'barras'";
    assert_eq!(container.psql(schema), "1");
}

#[tokio::test]
async fn a_migration_that_fails_is_named_on_standard_error_with_its_sqlstate() {
    let container = PostgresContainer::start().await;
    // What the first migration creates, made by hand, so that the migration fails.
    container.psql("CREATE SCHEMA barras");
    // The tests' password, which the failure must not show.
    container.psql(&format!("ALTER USER barras PASSWORD '{PASSWORD}'"));
    let url = container
        .url()
        .replace(":barras@", &format!(":{PASSWORD}@"));

    let output = run(&["migrate"], &[("API_DATABASE_URL", &url)]);

    assert_eq!(output.status.code(), Some(1), "{}", describe(&output));
    let first = &migration_files()[0];
    assert_eq!(
        text(&output.stderr),
        format!("migration {first} failed with SQLSTATE 42P06: schema \"barras\" already exists\n")
    );
    // It was the first, so no line tells of a migration applied before it.
    assert_eq!(text(&output.stdout), "");
    assert!(!text(&output.stderr).contains(PASSWORD));
}

#[tokio::test]
async fn seed_loads_the_sql_files_of_the_folder_in_name_order() {
    let container = PostgresContainer::start().await;
    let migrated = run(&["migrate"], &[("API_DATABASE_URL", container.url())]);
    assert_eq!(migrated.status.code(), Some(0), "{}", describe(&migrated));
    let seeds = seed_folder("seed")
        .with(
            "20261116000002_rows.sql",
            "INSERT INTO barras.demo (id, name) VALUES (1, 'first'), (2, 'second');",
        )
        .with(
            "20261116000001_table.sql",
            "CREATE TABLE barras.demo (id int PRIMARY KEY, name text NOT NULL);",
        )
        .with("README.md", "Not a seed: only the .sql files are.");
    let missing = seed_folder("seed-missing");
    let missing = missing.path().join("no-such-folder");
    let mut variables = not_valid_but(&[("APP_ENV", "local")]);
    variables.push(("API_DATABASE_URL", container.url()));

    let none = run(&["seed", arg(&missing)], &variables);
    let seeded = run(&["seed", arg(seeds.path())], &variables);
    let again = run(&["seed", arg(seeds.path())], &variables);

    assert_eq!(none.status.code(), Some(0), "{}", describe(&none));
    assert_eq!(text(&none.stdout), "no seed to apply\n");
    assert_eq!(seeded.status.code(), Some(0), "{}", describe(&seeded));
    assert_eq!(
        text(&seeded.stdout),
        "applied seed 20261116000001_table.sql\napplied seed 20261116000002_rows.sql\n"
    );
    assert_eq!(text(&seeded.stderr), "");
    let names = "SELECT string_agg(name, ',' ORDER BY id) FROM barras.demo";
    assert_eq!(container.psql(names), "first,second");
    // A seed assumes a database just migrated: run again, its first file fails, and the run says
    // so on standard error, with the file and the SQLSTATE, and applies nothing.
    assert_eq!(again.status.code(), Some(1), "{}", describe(&again));
    let failure = text(&again.stderr);
    assert!(
        failure.starts_with("seed 20261116000001_table.sql failed with SQLSTATE 42P07"),
        "{failure}"
    );
    assert!(failure.ends_with("; nothing was applied\n"), "{failure}");
    assert_eq!(text(&again.stdout), "");
    assert_eq!(container.psql(names), "first,second");
}

#[tokio::test]
async fn reset_rebuilds_the_database_with_only_the_migrations_and_the_seeds() {
    let container = PostgresContainer::start().await;
    let migrated = run(&["migrate"], &[("API_DATABASE_URL", container.url())]);
    assert_eq!(migrated.status.code(), Some(0), "{}", describe(&migrated));
    container.psql("CREATE TABLE public.left_over (id int)");
    let seeds = seed_folder("reset").with(
        "20261116000001_demo.sql",
        "CREATE TABLE barras.demo (id int PRIMARY KEY);\nINSERT INTO barras.demo VALUES (1), (2);",
    );
    let mut variables = not_valid_but(&[("APP_ENV", "local")]);
    variables.push(("API_DATABASE_URL", container.url()));
    // The same server, naming a database it does not have yet.
    let (server, _) = container.url().rsplit_once('/').unwrap();
    let fresh = format!("{server}/fresh");

    let output = run(&["reset", arg(seeds.path())], &variables);
    let created = run(
        &["reset", arg(seeds.path())],
        &[("APP_ENV", "local"), ("API_DATABASE_URL", &fresh)],
    );

    assert_eq!(output.status.code(), Some(0), "{}", describe(&output));
    let mut steps = vec![
        "dropped the database barras".to_owned(),
        "created the database barras".to_owned(),
    ];
    steps.extend(every_migration_applied());
    steps.push("applied seed 20261116000001_demo.sql".to_owned());
    let lines: Vec<&str> = text(&output.stdout).lines().collect();
    assert_eq!(lines, steps);
    assert_eq!(text(&output.stderr), "");
    assert_eq!(created.status.code(), Some(0), "{}", describe(&created));
    let lines: Vec<&str> = text(&created.stdout).lines().collect();
    assert_eq!(
        lines[..2],
        [
            "found no database fresh to drop",
            "created the database fresh"
        ]
    );
    let tables = "SELECT string_agg(table_schema || '.' || table_name, ',' \
                  ORDER BY table_schema, table_name) FROM information_schema.tables \
                  WHERE table_schema NOT IN ('pg_catalog', 'information_schema')";
    // The seed's table, and the migrations', sqlx's history among them.
    assert_eq!(
        container.psql(tables),
        "barras.account_deletions,barras.accounts,barras.bank_rates,barras.billing_customers,\
         barras.billing_removals,barras.budgets,\
         barras.capital_snapshots,\
         barras.categories,barras.consent_versions,barras.currencies,barras.demo,barras.device_tokens,\
         barras.favorites,barras.financial_profiles,barras.fx_rates,\
         barras.goal_contributions,barras.goals,\
         barras.headline_instruments,barras.headlines,barras.indicator_observations,\
         barras.indicator_series,barras.ingest_runs,barras.instrument_aliases,\
         barras.instruments,barras.investment_movements,barras.investments,barras.market_bars,\
         barras.notification_preferences,barras.passkeys,barras.permissions,barras.price_alerts,\
         barras.push_tickets,barras.quotes_latest,\
         barras.record_claims,barras.refresh_tokens,barras.repetitions,barras.retained_consents,\
         barras.role_permissions,barras.roles,\
         barras.sessions,barras.subscription_events,barras.subscriptions,\
         barras.transaction_drafts,barras.transactions,barras.transfers,barras.trend_history,barras.trends,\
         barras.user_consents,\
         barras.user_identities,barras.user_settings,\
         barras.users,barras.watchlist_items,barras.watchlists,public._sqlx_migrations"
    );
    assert_eq!(container.psql("SELECT count(*) FROM barras.demo"), "2");
}

#[tokio::test]
async fn an_option_where_the_folder_goes_prints_the_usage_and_changes_nothing() {
    let container = PostgresContainer::start().await;
    container.psql("CREATE TABLE public.left_over (id int)");
    // Everything a reset needs, so that only the command line stops one.
    let variables = [("APP_ENV", "local"), ("API_DATABASE_URL", container.url())];

    let outputs: Vec<_> = [["reset", "--help"], ["reset", "-h"], ["seed", "-h"]]
        .into_iter()
        .map(|args| (args, run(&args, &variables)))
        .collect();

    // Read as a folder, `--help` would have had the database dropped, the table with it.
    let tables = "SELECT string_agg(table_schema || '.' || table_name, ',' \
                  ORDER BY table_schema, table_name) FROM information_schema.tables \
                  WHERE table_schema NOT IN ('pg_catalog', 'information_schema')";
    assert_eq!(container.psql(tables), "public.left_over");
    for (args, output) in outputs {
        assert_eq!(
            output.status.code(),
            Some(2),
            "{args:?}: {}",
            describe(&output)
        );
        let stderr = text(&output.stderr);
        assert!(
            stderr.starts_with("usage: barras-api"),
            "{args:?}: {stderr}"
        );
        assert_eq!(text(&output.stdout), "", "{args:?}");
    }
}

#[test]
fn migrate_names_its_one_variable_when_it_is_missing() {
    let output = run(&["migrate"], &[]);

    assert_eq!(output.status.code(), Some(1), "{}", describe(&output));
    let lines: Vec<String> = MigrateConfig::VARIABLES
        .iter()
        .map(|name| format!("{name} is missing: {URL_EXPECTED}\n"))
        .collect();
    assert_eq!(text(&output.stderr), lines.concat());
    assert_eq!(text(&output.stdout), "");
}

#[test]
fn seed_and_reset_name_both_their_variables_at_once() {
    for command in ["seed", "reset"] {
        let output = run(&[command, "seeds"], &[]);

        assert_eq!(output.status.code(), Some(1), "{}", describe(&output));
        let lines: Vec<&str> = text(&output.stderr).lines().collect();
        assert_eq!(
            lines.len(),
            LocalDatabaseConfig::VARIABLES.len(),
            "{lines:?}"
        );
        for (line, name) in lines.iter().zip(LocalDatabaseConfig::VARIABLES) {
            assert!(
                line.starts_with(&format!("{name} is missing: expected ")),
                "{line}"
            );
        }
        assert_eq!(text(&output.stdout), "");
    }
}

#[test]
fn a_database_url_that_is_not_valid_is_named_and_never_shown() {
    let no_port = format!("postgres://barras:{PASSWORD}@127.0.0.1/barras");

    let migrating = run(&["migrate"], &[("API_DATABASE_URL", &no_port)]);
    let seeding = run(
        &["seed", "seeds"],
        &[("APP_ENV", "local"), ("API_DATABASE_URL", &no_port)],
    );

    for output in [migrating, seeding] {
        assert_eq!(output.status.code(), Some(1), "{}", describe(&output));
        assert_eq!(
            text(&output.stderr),
            format!("API_DATABASE_URL is not valid: {URL_EXPECTED}\n")
        );
        assert_eq!(text(&output.stdout), "");
    }
}

#[test]
fn seed_and_reset_refuse_outside_local_before_any_connection() {
    // Where the database would be: a listener of the test's own, which keeps whatever connects.
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!(
        "postgres://barras:{PASSWORD}@{}/barras",
        listener.local_addr().unwrap()
    );
    let seeds = one_seed("refused-outside-local");

    for (command, refused) in [
        ("seed", "seeding refused: APP_ENV is not local\n"),
        ("reset", "reset refused: APP_ENV is not local\n"),
    ] {
        for app_env in ["staging", "production"] {
            let started = Instant::now();
            let output = run(
                &[command, arg(seeds.path())],
                &[("APP_ENV", app_env), ("API_DATABASE_URL", &url)],
            );

            assert!(started.elapsed() < AT_ONCE, "{command} with {app_env}");
            assert_eq!(output.status.code(), Some(1), "{}", describe(&output));
            assert_eq!(text(&output.stderr), refused);
            assert_eq!(text(&output.stdout), "");
        }
    }
    let connected = listener.accept().err().map(|error| error.kind());
    assert_eq!(
        connected,
        Some(io::ErrorKind::WouldBlock),
        "a command connected"
    );
}

#[test]
fn every_command_refuses_a_database_address_in_the_environment_before_any_connection() {
    // Where the driver would connect, whatever host the URL names.
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let url = format!("postgres://barras:{PASSWORD}@localhost:{port}/barras");
    let seeds = one_seed("refused-address");
    let keys = TestKeys::generate();

    for args in [
        &["migrate"][..],
        &["seed", arg(seeds.path())],
        &["reset", arg(seeds.path())],
        &["retained-consents"],
    ] {
        let started = Instant::now();
        let output = run(
            args,
            &[
                ("APP_ENV", "local"),
                ("API_DATABASE_URL", &url),
                ("API_RETENTION_KEY", &keys.retention_key),
                ("API_DRAFT_KEY", &keys.draft_key),
                ("PGHOSTADDR", "127.0.0.1"),
            ],
        );

        assert!(started.elapsed() < AT_ONCE, "{args:?}");
        assert_eq!(output.status.code(), Some(1), "{}", describe(&output));
        assert_eq!(
            text(&output.stderr),
            format!("API_DATABASE_URL is not valid: {URL_EXPECTED}\n")
        );
        assert_eq!(text(&output.stdout), "");
    }
    let connected = listener.accept().err().map(|error| error.kind());
    assert_eq!(
        connected,
        Some(io::ErrorKind::WouldBlock),
        "a command connected"
    );
}

#[test]
fn seed_and_reset_refuse_a_database_on_another_machine_before_any_connection() {
    // TEST-NET-1 (RFC 5737), where no machine answers.
    let url = format!("postgres://barras:{PASSWORD}@192.0.2.10:5432/barras");
    let seeds = one_seed("refused-elsewhere");

    for (command, refused) in [("seed", "seeding refused"), ("reset", "reset refused")] {
        let started = Instant::now();
        let output = run(
            &[command, arg(seeds.path())],
            &[("APP_ENV", "local"), ("API_DATABASE_URL", &url)],
        );

        assert!(started.elapsed() < AT_ONCE, "{command}");
        assert_eq!(output.status.code(), Some(1), "{}", describe(&output));
        let stderr = text(&output.stderr);
        let reason = format!("{refused}: the database may be on another machine: ");
        assert!(stderr.starts_with(&reason), "{stderr}");
        assert!(!stderr.contains("192.0.2.10"), "{stderr}");
        assert!(!stderr.contains(PASSWORD), "{stderr}");
        assert_eq!(text(&output.stdout), "");
    }
}

/// Runs `barras-api retained-consents` to its end, with `variables` as its whole environment
/// and `input` on its standard input.
fn retained_consents(variables: &[(&str, &str)], input: &str) -> Output {
    variables
        .iter()
        .fold(
            BinaryCommand::new(BINARY).arg("retained-consents"),
            |command, (name, value)| command.env(name, value),
        )
        .stdin(input)
        .run_within(PATIENCE)
}

/// SQL that records an account of `address` deleted at `deleted_at`, under the digest that
/// `retention_key` gives the address, and keeps its acceptance of `draft-1` at `accepted_at`, as
/// the job leaves them. Under a user id of its own: the user is gone, so no row names it.
fn deleted_account(
    retention_key: &str,
    address: &str,
    deleted_at: &str,
    accepted_at: &str,
) -> String {
    let digests = RetentionDigests::new(HmacKey::parse(retention_key).unwrap());
    let digest = digests.address(&EmailAddress::parse(address).unwrap());
    let hex: String = digest
        .as_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!(
        "WITH deleted AS ( \
             INSERT INTO barras.account_deletions \
                 (id, user_id, address_digest, requested_at, due_at, warned_at, completed_at) \
             VALUES (uuidv7(), uuidv7(), decode('{hex}', 'hex'), \
                 timestamptz '{deleted_at}' - interval '31 days', \
                 timestamptz '{deleted_at}' - interval '1 day', \
                 timestamptz '{deleted_at}' - interval '30 days', \
                 timestamptz '{deleted_at}') \
             RETURNING user_id) \
         INSERT INTO barras.retained_consents (user_id, consent_version_id, accepted_at) \
         SELECT deleted.user_id, version.id, timestamptz '{accepted_at}' \
         FROM deleted, barras.consent_versions version WHERE version.name = 'draft-1'"
    )
}

#[tokio::test]
async fn retained_consents_prints_what_is_kept_under_the_address_on_standard_input() {
    let container = PostgresContainer::start().await;
    let migrated = run(&["migrate"], &[("API_DATABASE_URL", container.url())]);
    assert_eq!(migrated.status.code(), Some(0), "{}", describe(&migrated));
    let keys = TestKeys::generate();
    for (deleted_at, accepted_at) in [
        ("2026-11-01 10:00:00+00", "2026-01-02 03:04:05+00"),
        ("2026-03-01 08:30:00+00", "2025-12-24 18:00:00+00"),
    ] {
        let sql = deleted_account(
            &keys.retention_key,
            "ana@barras.test",
            deleted_at,
            accepted_at,
        );
        container.psql(&sql);
    }
    // Where the binary is deployed, so that its key is not `.env.example`'s; every other variable
    // of the server is not valid, so that a command that read one would stop on it.
    let mut variables = not_valid_but(&[("APP_ENV", "production")]);
    variables.extend([
        ("API_DATABASE_URL", container.url()),
        ("API_RETENTION_KEY", keys.retention_key.as_str()),
    ]);

    // As an operator pastes it, case and spaces aside, and with a line after it, never read.
    let kept = retained_consents(&variables, "  Ana@Barras.test \nluis@barras.test\n");
    let none = retained_consents(&variables, "luis@barras.test\n");

    assert_eq!(kept.status.code(), Some(0), "{}", describe(&kept));
    assert_eq!(
        text(&kept.stdout),
        "deleted 2026-03-01T08:30:00Z\n  draft-1 accepted 2025-12-24T18:00:00Z\n\
         deleted 2026-11-01T10:00:00Z\n  draft-1 accepted 2026-01-02T03:04:05Z\n"
    );
    assert_eq!(text(&kept.stderr), "");
    assert_eq!(none.status.code(), Some(0), "{}", describe(&none));
    assert_eq!(text(&none.stdout), "nothing is kept for this address\n");
    assert_eq!(text(&none.stderr), "");
}

#[test]
fn retained_consents_refuses_a_line_that_is_no_address_without_quoting_it_before_any_connection() {
    // Where the database would be: a listener of the test's own, which keeps whatever connects.
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!(
        "postgres://barras:{PASSWORD}@{}/barras",
        listener.local_addr().unwrap()
    );
    let keys = TestKeys::generate();
    let variables = [
        ("APP_ENV", "staging"),
        ("API_DATABASE_URL", url.as_str()),
        ("API_RETENTION_KEY", keys.retention_key.as_str()),
    ];

    for line in ["ana.lopez-at-barras.test\n", "ana lopez@barras.test\n", ""] {
        let started = Instant::now();
        let output = retained_consents(&variables, line);

        assert!(started.elapsed() < AT_ONCE, "{line:?}");
        assert_eq!(output.status.code(), Some(1), "{}", describe(&output));
        assert_eq!(
            text(&output.stderr),
            "the line read from standard input is not a valid email address\n"
        );
        assert!(!text(&output.stderr).contains("lopez"), "{line:?}");
        assert_eq!(text(&output.stdout), "");
    }
    let connected = listener.accept().err().map(|error| error.kind());
    assert_eq!(
        connected,
        Some(io::ErrorKind::WouldBlock),
        "the command connected"
    );
}
