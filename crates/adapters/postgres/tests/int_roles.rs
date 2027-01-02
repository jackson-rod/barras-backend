//! The rights of the database's roles, from the real `infra/staging/sql/roles.sql` (BAR-112 plan
//! S16): run once before the migrations, which run as `barras_owner`, as the deploy's `migrate`
//! runs them, and once after them, as `infra/staging/deploy.sh` does. Then `barras_ingest` reads
//! and writes none of the refresh tokens' digests, the passkeys, the favourites, the lists of
//! instruments, the categories people made, their transfers, the movements of their investments, their budgets and their goals
//! with the contributions to them, which no job needs, and still reads the sessions; it records what
//! repeats every month, and of the transactions and the claims reads only what counts a person's, and
//! changes and deletes none; it moves a repetition's next day and an account's balance on, and
//! neither makes nor deletes one of either (BAR-115 plan R10); it reads the price alerts and marks one
//! as fired, and changes nothing else of one (BAR-57 plan R9), and the tickets of the notifications sent are its
//! alone (R11); a purge as
//! `barras_ingest` deletes a person whole, since Postgres runs a cascade with the rights of the
//! table's owner; the snapshots' `record`, whose `FOR KEY SHARE` asks for
//! `UPDATE` on `barras.users`, still writes; and neither `barras_api` nor `barras_ingest` writes
//! the instrument catalog, which only the migrations write, while both still read it (BAR-33 plan);
//! and `barras_ingest` alone writes the latest quotes and the bars (BAR-34 plan S1), and the
//! headlines and their tags (BAR-37 plan, task 3), all of which `barras_api` still reads. Of billing,
//! `barras_ingest` takes what its jobs and the purge need, and `barras_api` nothing of the ids left
//! to delete at RevenueCat (BAR-54 plan R11).
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

use std::fs;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::Duration;

use barras_adapter_postgres::{
    CapitalDraftRepository, CapitalRepetitionRepository, CapitalSnapshotRepository, DatabaseUrl,
    DeletionRepository, DeviceTokenRepository, MarketsReachedAlertRepository, NoticeRepository,
    Pools, PushTicketRepository, RemovalRepository, SubscriptionRepository, migrate,
};
use barras_billing::application::{
    CustomerReader, PruneNotices, RemoveCustomers, RemoveCustomersInput, RenewSubscriptions,
    RenewSubscriptionsInput,
};
use barras_billing::domain::customer::Customer;
use barras_billing::domain::reading::{CustomerAnswer, NewReading, Prompt};
use barras_billing::ports::{Kept, NoticeStore, RemovalStore, SubscriptionStore};
use barras_billing::testing::{Fakes, at_hour, customer_id, subscription};
use barras_capital::application::{RecordRepetitions, RecordedRepetitions};
use barras_capital::ports::{DraftStore, SnapshotStore};
use barras_identity::domain::session::SessionLifetimes;
use barras_identity::ports::{Purge, PurgeStore};
use barras_kernel::{FixedClock, UserId};
use barras_markets::ports::ReachedAlertStore;
use barras_settings::ports::{DeviceTokenStore, PushTicketStore};
use barras_testkit::{PostgresContainer, repository_file};
use sqlx::{Connection, PgConnection};
use time::OffsetDateTime;
use time::macros::date;
use uuid::Uuid;

/// The password of each role, by the variable through which `roles.env` hands it to
/// `roles.sql`: letters and digits, as `infra/staging/secrets.sh` draws them.
const PASSWORDS: [(&str, &str, &str); 3] = [
    ("barras_owner", "BARRAS_OWNER_PASSWORD", "ownerpassword1"),
    ("barras_api", "BARRAS_API_PASSWORD", "apipassword1"),
    ("barras_ingest", "BARRAS_INGEST_PASSWORD", "ingestpassword1"),
];

/// The person every test stores.
const ANA: &str = "01900000-0000-7000-8000-0000000000a1";

/// SQLSTATE `insufficient_privilege`.
const REFUSED: &str = "42501";

/// A write of each kind on each of the catalog's two tables, every one of which would succeed with
/// the right to make it: a share, Bitcoin renamed as it is, and Global Dollar, which no alias names,
/// deleted; Bitcoin's alias `btc` added again under another name, kept as it is, and deleted. And one
/// of each kind on the list of the official figures.
const CATALOG_WRITES: [&str; 9] = [
    "INSERT INTO barras.instruments (id, symbol, name, class, currency, listed_at) \
         VALUES (uuidv7(), 'NEW', 'New', 'stocks', 'COP', now())",
    "UPDATE barras.instruments SET name = 'Bitcoin' \
         WHERE id = '01a295e5-e000-7000-8000-0000000a0001'",
    "DELETE FROM barras.instruments WHERE id = '01a295e5-e000-7000-8000-0000000a0007'",
    "INSERT INTO barras.instrument_aliases (instrument_id, alias) \
         VALUES ('01a295e5-e000-7000-8000-0000000a0001', 'xbt')",
    "UPDATE barras.instrument_aliases SET alias = 'btc' \
         WHERE instrument_id = '01a295e5-e000-7000-8000-0000000a0001' AND alias = 'btc'",
    "DELETE FROM barras.instrument_aliases \
         WHERE instrument_id = '01a295e5-e000-7000-8000-0000000a0001' AND alias = 'btc'",
    "INSERT INTO barras.indicator_series (code, unit, source) VALUES ('gdp', 'percent', 'oecd')",
    "UPDATE barras.indicator_series SET unit = 'percent'",
    "DELETE FROM barras.indicator_series",
];

/// Each write of the two tables of the quotes and the bars, in an order in which every one succeeds
/// with the right to make it, on Bitcoin's.
const MARKET_WRITES: [&str; 6] = [
    "INSERT INTO barras.quotes_latest \
         (instrument_id, price, change_24h, high_24h, low_24h, volume_24h, quote_volume_24h, at) \
         VALUES ('01a295e5-e000-7000-8000-0000000a0001', 1, 0, 1, 1, 1, 1, now())",
    "UPDATE barras.quotes_latest SET price = 2",
    "DELETE FROM barras.quotes_latest",
    "INSERT INTO barras.market_bars \
         (instrument_id, interval, starts_at, open, high, low, close, volume) \
         VALUES ('01a295e5-e000-7000-8000-0000000a0001', '1m', now(), 1, 1, 1, 1, 1)",
    "UPDATE barras.market_bars SET volume = 2",
    "DELETE FROM barras.market_bars",
];

/// Each write of the two tables of the headlines, in an order in which every one succeeds with the
/// right to make it.
const NEWS_WRITES: [&str; 6] = [
    "INSERT INTO barras.headlines (id, source, title, link, published_at, fetched_at) \
         VALUES ('01900000-0000-7000-8000-0000000000b1', 'el_espectador', 'El dólar baja', \
                 'https://www.elespectador.com/economia/el-dolar-baja/', now(), now())",
    "UPDATE barras.headlines SET section = 'economia'",
    "INSERT INTO barras.headline_instruments (headline_id, instrument_id) \
         VALUES ('01900000-0000-7000-8000-0000000000b1', '01a295e5-e000-7000-8000-0000000a0001')",
    "UPDATE barras.headline_instruments \
         SET instrument_id = '01a295e5-e000-7000-8000-0000000a0003'",
    "DELETE FROM barras.headline_instruments",
    "DELETE FROM barras.headlines",
];

/// Each write of the two tables of the trends, in an order in which every one succeeds with the
/// right to make it, on Bitcoin's.
const TREND_WRITES: [&str; 6] = [
    "INSERT INTO barras.trends (instrument_id, score, rank, reasons, computed_at) \
         VALUES ('01a295e5-e000-7000-8000-0000000a0001', 50, 1, '{}', now())",
    "UPDATE barras.trends SET score = 51",
    "DELETE FROM barras.trends",
    "INSERT INTO barras.trend_history (instrument_id, hour, score, rank) \
         VALUES ('01a295e5-e000-7000-8000-0000000a0001', '2026-12-23 20:00:00+00', 50, 1)",
    "UPDATE barras.trend_history SET score = 51",
    "DELETE FROM barras.trend_history",
];

/// Each write of the two tables of the official figures and the banks' rates, in an order in which
/// every one succeeds with the right to make it.
const INDICATOR_WRITES: [&str; 6] = [
    "INSERT INTO barras.indicator_observations (series_code, period, value, fetched_at) \
         VALUES ('inflation', '2026-11-01', 6.62, now())",
    "UPDATE barras.indicator_observations SET value = 6.3",
    "DELETE FROM barras.indicator_observations",
    "INSERT INTO barras.bank_rates (institution, product, min_days, rate, cut_date) \
         VALUES ('nu', 'savings', 0, 9, '2026-12-21')",
    "UPDATE barras.bank_rates SET rate = 8.5",
    "DELETE FROM barras.bank_rates",
];

/// A database set up as staging's: the roles, every migration as `barras_owner`, the roles again.
struct Staged {
    container: PostgresContainer,
}

impl Staged {
    async fn start() -> Self {
        let staged = Self {
            container: PostgresContainer::start().await,
        };
        staged.roles();
        migrate(&DatabaseUrl::parse(&staged.url_of("barras_owner")).unwrap())
            .await
            .unwrap();
        staged.roles();
        staged
    }

    /// `roles.sql` as a deploy runs it, by the container's superuser.
    fn roles(&self) {
        let script = fs::read_to_string(repository_file("infra/staging/sql/roles.sql")).unwrap();
        let env: Vec<(&str, &str)> = PASSWORDS
            .iter()
            .map(|&(_, variable, password)| (variable, password))
            .collect();
        self.container.psql_script(&script, &env);
    }

    /// The database's URL as `role`, with its password.
    fn url_of(&self, role: &str) -> String {
        let (_, _, password) = PASSWORDS.iter().find(|(name, ..)| *name == role).unwrap();
        self.container
            .url()
            .replacen("barras:barras@", &format!("{role}:{password}@"), 1)
    }

    async fn connect_as(&self, role: &str) -> PgConnection {
        PgConnection::connect(&self.url_of(role)).await.unwrap()
    }

    fn pools_as(&self, role: &str) -> Pools {
        let url = DatabaseUrl::parse(&self.url_of(role)).unwrap();
        Pools::new("int_roles", &url, &url, NonZeroU32::new(2).unwrap())
    }

    /// Ana, stored by the superuser in every table a deletion reaches through its cascade that
    /// `barras_ingest` may not read: a session with a refresh token, a push token and a notification sent, a passkey, a favourite, a
    /// category of her own, her consents, a bank account of 1,000 pesos and an income in it, a draft
    /// read 31 days ago, a transfer
    /// to another, a repetition under her own category whose day was yesterday, an archived investment with the movement that emptied it, a goal with a contribution in the bank account, and the claim of the income; her
    /// deletion, warned two days ago, was due yesterday.
    fn ana(&self) {
        self.container.psql(&format!(
            "INSERT INTO barras.users (id, email, role, created_at) \
                 VALUES ('{ANA}', 'ana@example.com', 'trader', now() - interval '1 year'); \
             INSERT INTO barras.user_consents (user_id, consent_version_id, accepted_at) \
                 SELECT '{ANA}', id, now() - interval '1 year' FROM barras.consent_versions; \
             INSERT INTO barras.sessions (id, user_id, created_at, last_used_at) \
                 VALUES (uuidv7(), '{ANA}', now(), now()); \
             INSERT INTO barras.device_tokens (session_id, user_id, token, updated_at) \
                 SELECT id, '{ANA}', 'ExponentPushToken[ana]', now() FROM barras.sessions; \
             INSERT INTO barras.push_tickets (id, session_id, sent_at) \
                 SELECT 'ana-ticket', id, now() FROM barras.sessions; \
             INSERT INTO barras.refresh_tokens (sha256, session_id, created_at) \
                 SELECT sha256('ana token'::bytea), id, now() FROM barras.sessions; \
             INSERT INTO barras.passkeys (id, user_id, credential_id, record, created_at) \
                 VALUES (uuidv7(), '{ANA}', sha256('ana passkey'::bytea), '{{}}', now()); \
             INSERT INTO barras.favorites (user_id, instrument_id, created_at) \
                 VALUES ('{ANA}', '01a295e5-e000-7000-8000-0000000a0001', now()); \
             INSERT INTO barras.watchlists (id, user_id, name, created_at, updated_at) \
                 VALUES (uuidv7(), '{ANA}', 'Cripto', now(), now()); \
             INSERT INTO barras.watchlist_items (watchlist_id, position, instrument_id) \
                 SELECT id, 1, '01a295e5-e000-7000-8000-0000000a0001' FROM barras.watchlists; \
             INSERT INTO barras.price_alerts \
                 (id, user_id, instrument_id, price, direction, state, turned_on_at, created_at, \
                  updated_at) \
                 VALUES (uuidv7(), '{ANA}', '01a295e5-e000-7000-8000-0000000a0001', 90000, \
                         'above', 'waiting', now(), now(), now()); \
             INSERT INTO barras.categories (id, user_id, kind, name, created_at, updated_at) \
                 VALUES (uuidv7(), '{ANA}', 'expense', 'Mascotas', now(), now()); \
             INSERT INTO barras.budgets \
                 (id, user_id, category_id, period, amount, currency, created_at, updated_at) \
                 SELECT uuidv7(), user_id, id, 'month', 10, 'COP', now(), now() \
                 FROM barras.categories; \
             INSERT INTO barras.accounts \
                 (id, user_id, name, kind, currency, balance, created_at, updated_at) \
                 VALUES (uuidv7(), '{ANA}', 'Cuenta', 'cash', 'COP', 1000, now(), now()); \
             INSERT INTO barras.transactions \
                 (id, user_id, account_id, kind, amount, category_code, occurred_at, created_at, \
                  updated_at) \
                 SELECT uuidv7(), user_id, id, 'income', 1000, 'salary', now(), now(), now() \
                 FROM barras.accounts; \
             INSERT INTO barras.repetitions \
                 (id, user_id, account_id, kind, amount, category_id, note, day, next_on, \
                  created_at, updated_at) \
                 SELECT uuidv7(), a.user_id, a.id, 'expense', 300, c.id, 'Veterinario', \
                        extract(day FROM now() - interval '1 day'), \
                        (now() - interval '1 day')::date, now(), now() \
                 FROM barras.accounts AS a JOIN barras.categories AS c USING (user_id); \
             INSERT INTO barras.transaction_drafts \
                 (id, user_id, source, state, fingerprint, account_id, merchant, created_at) \
                 SELECT uuidv7(), user_id, 'receipt', 'ready', sha256('ana receipt'::bytea), id, \
                        'Tienda', now() - interval '31 days' \
                 FROM barras.accounts; \
             INSERT INTO barras.accounts \
                 (id, user_id, name, kind, currency, balance, created_at, updated_at) \
                 VALUES (uuidv7(), '{ANA}', 'Billetera', 'cash', 'COP', 0, now(), now()); \
             INSERT INTO barras.transfers \
                 (id, user_id, from_account_id, to_account_id, sent, received, occurred_at, \
                  created_at) \
                 SELECT uuidv7(), one.user_id, one.id, other.id, 10, 10, now(), now() \
                 FROM barras.accounts AS one JOIN barras.accounts AS other ON one.id < other.id; \
             INSERT INTO barras.investments \
                 (id, user_id, name, class, institution, currency, quantity, value, archived_at, \
                  created_at, updated_at) \
                 VALUES (uuidv7(), '{ANA}', 'CDT', 'bank', 'nu', 'COP', 0, 0, now(), now(), now()); \
             INSERT INTO barras.investment_movements \
                 (id, investment_id, user_id, kind, occurred_at, amount, account_id, \
                  account_amount, created_at) \
                 SELECT uuidv7(), i.id, i.user_id, 'withdrawal', now(), 10, a.id, 10, now() \
                 FROM barras.investments AS i JOIN barras.accounts AS a USING (user_id) \
                 WHERE a.name = 'Cuenta'; \
             INSERT INTO barras.goals \
                 (id, user_id, name, target, currency, achieved_by_hand, created_at, updated_at) \
                 VALUES (uuidv7(), '{ANA}', 'Viaje', 100, 'COP', false, now(), now()); \
             INSERT INTO barras.goal_contributions \
                 (id, user_id, goal_id, kind, amount, account_id, occurred_at, created_at) \
                 SELECT uuidv7(), g.user_id, g.id, 'add', 10, a.id, now(), now() \
                 FROM barras.goals AS g JOIN barras.accounts AS a USING (user_id) \
                 WHERE a.name = 'Cuenta'; \
             INSERT INTO barras.record_claims (id, user_id, kind, digest) \
                 SELECT id, user_id, 'transaction', sha256('ana salary'::bytea) \
                 FROM barras.transactions; \
             INSERT INTO barras.account_deletions \
                 (id, user_id, address_digest, requested_at, due_at, warned_at) \
                 VALUES (uuidv7(), '{ANA}', sha256('ana'::bytea), now() - interval '40 days', \
                         now() - interval '1 day', now() - interval '2 days')"
        ));
    }

    /// The columns of `table` that `barras_ingest` may update, in order of name.
    fn changed_by_ingest(&self, table: &str) -> String {
        self.container.psql(&format!(
            "SELECT string_agg(attname, ',' ORDER BY attname::text COLLATE \"C\") \
             FROM pg_attribute \
             WHERE attrelid = 'barras.{table}'::regclass AND attnum > 0 AND NOT attisdropped \
               AND has_column_privilege('barras_ingest', attrelid, attnum, 'UPDATE')"
        ))
    }

    /// How many rows `table` holds, as the superuser counts them.
    fn count(&self, table: &str) -> String {
        self.container
            .psql(&format!("SELECT count(*) FROM barras.{table}"))
    }
}

/// The SQLSTATE of reading `table` on `connection`, or none when it is read.
async fn reading(connection: &mut PgConnection, table: &str) -> Option<String> {
    running(connection, &format!("SELECT count(*) FROM barras.{table}")).await
}

/// The SQLSTATE of running `statement` on `connection`, or none when it runs; a failure outside
/// the database answers its own text, which no SQLSTATE matches.
async fn running(connection: &mut PgConnection, statement: &str) -> Option<String> {
    sqlx::query(sqlx::AssertSqlSafe(statement.to_owned()))
        .execute(connection)
        .await
        .err()
        .map(|error| {
            error
                .as_database_error()
                .and_then(|error| error.code())
                .map_or_else(|| error.to_string(), |code| code.into_owned())
        })
}

#[tokio::test]
async fn barras_ingest_neither_reads_nor_writes_what_no_job_needs_and_still_reads_the_sessions() {
    let staged = Staged::start().await;
    staged.ana();
    let mut ingest = staged.connect_as("barras_ingest").await;
    let mut api = staged.connect_as("barras_api").await;

    let refused = [
        "refresh_tokens",
        "passkeys",
        "favorites",
        "watchlists",
        "watchlist_items",
        "categories",
        "transfers",
        "investment_movements",
        "budgets",
        "goals",
        "goal_contributions",
    ];
    for table in refused {
        let read = reading(&mut ingest, table).await;
        assert_eq!(read.as_deref(), Some(REFUSED), "{table}");
        let emptied = running(&mut ingest, &format!("DELETE FROM barras.{table}")).await;
        assert_eq!(emptied.as_deref(), Some(REFUSED), "{table}");
    }
    assert_eq!(reading(&mut ingest, "sessions").await, None);
    assert_eq!(reading(&mut ingest, "users").await, None);
    // The revokes are barras_ingest's alone.
    for table in refused {
        assert_eq!(reading(&mut api, table).await, None, "{table}");
    }
}

#[tokio::test]
async fn both_roles_read_what_the_migrations_alone_write_and_neither_writes_it() {
    let staged = Staged::start().await;

    for role in ["barras_api", "barras_ingest"] {
        let mut connection = staged.connect_as(role).await;
        for table in ["instruments", "instrument_aliases", "indicator_series"] {
            assert_eq!(
                reading(&mut connection, table).await,
                None,
                "{role} {table}"
            );
        }
        for write in CATALOG_WRITES {
            assert_eq!(
                running(&mut connection, write).await.as_deref(),
                Some(REFUSED),
                "{role} {write}"
            );
        }
    }
}

#[tokio::test]
async fn both_roles_read_what_barras_ingest_alone_writes() {
    let staged = Staged::start().await;

    for (role, refusal) in [("barras_api", Some(REFUSED)), ("barras_ingest", None)] {
        let mut connection = staged.connect_as(role).await;
        for table in [
            "quotes_latest",
            "market_bars",
            "headlines",
            "headline_instruments",
            "trends",
            "trend_history",
            "indicator_observations",
            "bank_rates",
        ] {
            let read = reading(&mut connection, table).await;
            assert_eq!(read, None, "{role} {table}");
        }
        let writes = MARKET_WRITES.into_iter().chain(NEWS_WRITES);
        for write in writes.chain(TREND_WRITES).chain(INDICATOR_WRITES) {
            let written = running(&mut connection, write).await;
            assert_eq!(written.as_deref(), refusal, "{role} {write}");
        }
    }
}

#[tokio::test]
async fn a_purge_as_barras_ingest_deletes_a_person_with_passkeys_and_refresh_tokens_whole() {
    let staged = Staged::start().await;
    staged.ana();
    let deletions = DeletionRepository::new(&staged.pools_as("barras_ingest"));
    let ana = UserId::from_uuid(Uuid::parse_str(ANA).unwrap());

    let purge = deletions
        .purge(ana, OffsetDateTime::now_utc())
        .await
        .unwrap();

    assert!(
        matches!(purge, Purge::Deleted { warned: true, .. }),
        "{purge:?}"
    );
    for table in [
        "users",
        "sessions",
        "refresh_tokens",
        "passkeys",
        "device_tokens",
        "push_tickets",
        "favorites",
        "watchlists",
        "watchlist_items",
        "price_alerts",
        "categories",
        "user_consents",
        "accounts",
        "transactions",
        "transfers",
        "investment_movements",
        "budgets",
        "goals",
        "goal_contributions",
        "record_claims",
        "repetitions",
        "transaction_drafts",
    ] {
        assert_eq!(staged.count(table), "0", "{table}");
    }
    assert_ne!(staged.count("retained_consents"), "0");
    assert_eq!(
        staged.count("account_deletions WHERE completed_at IS NOT NULL"),
        "1"
    );
}

#[tokio::test]
async fn the_snapshots_record_as_barras_ingest_still_takes_its_people_and_writes() {
    let staged = Staged::start().await;
    staged.ana();
    let snapshots = CapitalSnapshotRepository::new(&staged.pools_as("barras_ingest"));

    snapshots
        .record(date!(2026 - 12 - 18), &[], None)
        .await
        .unwrap();

    assert_eq!(
        staged.container.psql(
            "SELECT day || ' ' || class || ' ' || currency || ' ' || amount \
             FROM barras.capital_snapshots"
        ),
        "2026-12-18 bank COP 1000.00"
    );
}

#[tokio::test]
async fn barras_ingest_expires_the_drafts_without_reading_what_they_hold() {
    let staged = Staged::start().await;
    staged.ana();
    let mut ingest = staged.connect_as("barras_ingest").await;
    let mut api = staged.connect_as("barras_api").await;

    for column in [
        "user_id",
        "source",
        "fingerprint",
        "account_id",
        "kind",
        "amount",
        "currency",
        "occurred_at",
        "merchant",
        "category_code",
        "category_id",
        "transaction_id",
        "closed_at",
    ] {
        let read = format!("SELECT {column} FROM barras.transaction_drafts");
        assert_eq!(
            running(&mut ingest, &read).await.as_deref(),
            Some(REFUSED),
            "{column}"
        );
        assert_eq!(running(&mut api, &read).await, None, "{column}");
    }
    for write in [
        "INSERT INTO barras.transaction_drafts DEFAULT VALUES",
        "DELETE FROM barras.transaction_drafts",
        "UPDATE barras.transaction_drafts SET fingerprint = NULL",
        "UPDATE barras.transaction_drafts SET created_at = now()",
        "UPDATE barras.transaction_drafts SET transaction_id = NULL",
    ] {
        let written = running(&mut ingest, write).await;
        assert_eq!(written.as_deref(), Some(REFUSED), "{write}");
    }

    let drafts = CapitalDraftRepository::new(&staged.pools_as("barras_ingest"));
    let now = OffsetDateTime::now_utc();
    let expired = drafts.expire(now - time::Duration::days(30), now).await;

    assert_eq!(expired.unwrap(), 1);
    let erased = "transaction_drafts WHERE state = 'expired' AND merchant IS NULL";
    assert_eq!(staged.count(erased), "1");
}

/// Every column of the transactions but the two that count a person's.
const UNREAD_OF_A_TRANSACTION: [&str; 10] = [
    "account_id",
    "kind",
    "amount",
    "category_code",
    "category_id",
    "occurred_at",
    "note",
    "repeated",
    "created_at",
    "updated_at",
];

#[tokio::test]
async fn barras_ingest_records_what_repeats_and_neither_reads_nor_changes_a_transaction() {
    let staged = Staged::start().await;
    staged.ana();
    let mut ingest = staged.connect_as("barras_ingest").await;
    let mut api = staged.connect_as("barras_api").await;

    let claims = ["id", "kind", "digest"].map(|column| (column, "record_claims"));
    let unread = UNREAD_OF_A_TRANSACTION.map(|column| (column, "transactions"));
    for (column, table) in unread.into_iter().chain(claims) {
        let read = format!("SELECT {column} FROM barras.{table}");
        let refused = running(&mut ingest, &read).await;
        assert_eq!(refused.as_deref(), Some(REFUSED), "{read}");
        assert_eq!(running(&mut api, &read).await, None, "{read}");
    }
    for write in [
        "UPDATE barras.transactions SET amount = 1",
        "UPDATE barras.transactions SET note = NULL",
        "UPDATE barras.transactions SET repeated = true",
        "DELETE FROM barras.transactions",
        "SELECT id FROM barras.transactions FOR UPDATE",
        "INSERT INTO barras.record_claims DEFAULT VALUES",
        "UPDATE barras.record_claims SET deleted_at = NULL",
        "DELETE FROM barras.record_claims",
        "INSERT INTO barras.repetitions DEFAULT VALUES",
        "UPDATE barras.repetitions SET amount = 1",
        "UPDATE barras.repetitions SET account_id = account_id",
        "DELETE FROM barras.repetitions",
        "INSERT INTO barras.accounts DEFAULT VALUES",
        "UPDATE barras.accounts SET user_id = user_id",
        "UPDATE barras.accounts SET archived_at = now()",
        "DELETE FROM barras.accounts",
    ] {
        let written = running(&mut ingest, write).await;
        assert_eq!(written.as_deref(), Some(REFUSED), "{write}");
    }
    assert_eq!(
        staged.changed_by_ingest("repetitions"),
        "next_on,updated_at"
    );
    assert_eq!(
        staged.changed_by_ingest("accounts"),
        "balance,institution,name,opening_balance,updated_at"
    );

    let job = RecordRepetitions {
        repetitions: Arc::new(CapitalRepetitionRepository::new(
            &staged.pools_as("barras_ingest"),
        )),
        clock: Arc::new(FixedClock::new(OffsetDateTime::now_utc())),
    };
    // A deploy between two runs takes nothing from the job.
    staged.roles();
    let run = job.execute().await.unwrap();

    let expected = RecordedRepetitions {
        transactions: 1,
        passed_over: 0,
    };
    assert_eq!(run, expected);
    let repeated = "transactions WHERE repeated AND amount = 300 AND note = 'Veterinario'";
    assert_eq!(staged.count(repeated), "1");
    assert_eq!(staged.count("accounts WHERE balance = 700"), "1");
}

#[tokio::test]
async fn barras_ingest_marks_an_alert_as_fired_and_changes_nothing_else_of_one() {
    let staged = Staged::start().await;
    staged.ana();
    let mut ingest = staged.connect_as("barras_ingest").await;
    for write in [
        "INSERT INTO barras.price_alerts DEFAULT VALUES",
        "UPDATE barras.price_alerts SET price = 1",
        "UPDATE barras.price_alerts SET turned_on_at = now()",
        "DELETE FROM barras.price_alerts",
    ] {
        let written = running(&mut ingest, write).await;
        assert_eq!(written.as_deref(), Some(REFUSED), "{write}");
    }
    assert_eq!(staged.changed_by_ingest("price_alerts"), "fired_at,state");
    // A deploy between two runs takes nothing from the job.
    staged.roles();

    staged.container.psql(
        "INSERT INTO barras.market_bars \
             (instrument_id, interval, starts_at, open, high, low, close, volume) \
         SELECT instrument_id, '1m', date_trunc('minute', now()) + interval '1 minute', \
                90000, 90000, 90000, 90000, 1 \
         FROM barras.price_alerts",
    );
    let pools = staged.pools_as("barras_ingest");
    let alerts = MarketsReachedAlertRepository::new(&pools);
    let now = OffsetDateTime::now_utc() + Duration::from_secs(180);

    let reached = alerts.reached(now).await.unwrap();
    let plans = SubscriptionRepository::for_a_job(&pools);
    plans.readings(&[reached[0].user]).await.unwrap();
    assert_eq!(alerts.fire(&reached, now).await.unwrap().len(), 1);
    assert_eq!(alerts.put_back(&reached, now).await.unwrap(), 1);
    assert_eq!(alerts.fire(&reached, now).await.unwrap().len(), 1);
    assert_eq!(staged.count("price_alerts WHERE state = 'fired'"), "1");
}

#[tokio::test]
async fn the_tickets_of_the_notifications_are_barras_ingest_s_alone() {
    let staged = Staged::start().await;
    staged.ana();
    let mut api = staged.connect_as("barras_api").await;
    let read = reading(&mut api, "push_tickets").await;
    assert_eq!(read.as_deref(), Some(REFUSED));
    // The right that locking a row asks for; nothing writes it.
    assert_eq!(staged.changed_by_ingest("push_tickets"), "sent_at");

    let pools = staged.pools_as("barras_ingest");
    let tickets = PushTicketRepository::new(&pools);
    let tokens = DeviceTokenRepository::new(&pools, SessionLifetimes::STANDARD);
    let now = OffsetDateTime::now_utc() + Duration::from_secs(60);
    let anas = tickets.due(now, None, 9).await.unwrap();
    assert_eq!(tokens.forget_unchanged(&anas).await.unwrap(), 1);
    tickets.forget(&anas).await.unwrap();
    assert_eq!(staged.count("push_tickets"), "0");
    tickets.keep(&anas).await.unwrap();
    assert_eq!(staged.count("push_tickets"), "1");
    assert_eq!(tickets.prune(now).await.unwrap(), 1);
}

// The state a deploy finds before the migrations of BAR-115, and before the one that brought the
// opening balance: the tables without their columns, and no repetitions.
#[tokio::test]
async fn before_the_migration_the_roles_run_and_give_nothing_on_the_transactions() {
    let staged = Staged::start().await;
    staged.container.psql(
        "ALTER TABLE barras.transactions DROP COLUMN repeated; \
         DROP TABLE barras.repetitions; \
         ALTER TABLE barras.accounts DROP COLUMN opening_balance",
    );

    staged.roles();

    let mut ingest = staged.connect_as("barras_ingest").await;
    for read in [
        "SELECT id FROM barras.transactions",
        "SELECT user_id FROM barras.record_claims",
    ] {
        let read = running(&mut ingest, read).await;
        assert_eq!(read.as_deref(), Some(REFUSED));
    }
    // The snapshots read them at every stage.
    assert_eq!(reading(&mut ingest, "accounts").await, None);
}

/// Each step of the hourly job, of the two that delete and of the purge on the tables of billing, in
/// an order in which every one succeeds with the right to make it, on Ana's.
const BILLING_STEPS: [&str; 8] = [
    "SELECT customer_id FROM barras.billing_customers WHERE next_read_at <= now() FOR UPDATE",
    "INSERT INTO barras.subscriptions (user_id, subscription_id, gives_access, renews, state, \
         store, environment) \
         SELECT user_id, 'other', true, false, 'active', 'app_store', 'production' \
         FROM barras.billing_customers",
    "DELETE FROM barras.subscriptions WHERE subscription_id = 'other'",
    "UPDATE barras.billing_customers SET read_at = now(), next_read_at = now()",
    "DELETE FROM barras.subscription_events WHERE handled_at < now()",
    "INSERT INTO barras.billing_removals (customer_id) \
         SELECT customer_id FROM barras.billing_customers",
    "SELECT customer_id FROM barras.billing_removals",
    "DELETE FROM barras.billing_removals WHERE customer_id = gen_random_uuid()",
];

#[tokio::test]
async fn barras_ingest_reads_the_subscriptions_again_and_barras_api_no_id_of_who_is_gone() {
    let staged = Staged::start().await;
    staged.ana();
    staged.container.psql(&format!(
        "INSERT INTO barras.billing_customers \
             (user_id, customer_id, created_at, read_at, next_read_at) \
             VALUES ('{ANA}', gen_random_uuid(), now(), now(), now()); \
         INSERT INTO barras.subscription_events (notice_id, kind, handled_at) \
             VALUES ('n-1', 'RENEWAL', now() - interval '91 days')"
    ));
    let mut ingest = staged.connect_as("barras_ingest").await;
    let mut api = staged.connect_as("barras_api").await;

    for step in BILLING_STEPS {
        assert_eq!(running(&mut ingest, step).await, None, "{step}");
    }
    for refused in [
        "INSERT INTO barras.billing_customers DEFAULT VALUES",
        "UPDATE barras.billing_customers SET customer_id = gen_random_uuid()",
        "DELETE FROM barras.billing_customers",
        "UPDATE barras.subscriptions SET gives_access = true",
        "SELECT notice_id FROM barras.subscription_events",
        "SELECT kind FROM barras.subscription_events",
        "INSERT INTO barras.subscription_events DEFAULT VALUES",
        "UPDATE barras.billing_removals SET customer_id = gen_random_uuid()",
    ] {
        let refusal = running(&mut ingest, refused).await;
        assert_eq!(refusal.as_deref(), Some(REFUSED), "{refused}");
    }
    let changed = staged.changed_by_ingest("billing_customers");
    assert_eq!(changed, "next_read_at,read_at");

    for table in ["billing_customers", "subscriptions", "subscription_events"] {
        assert_eq!(reading(&mut api, table).await, None, "{table}");
    }
    let removals = reading(&mut api, "billing_removals").await;
    assert_eq!(removals.as_deref(), Some(REFUSED));
}

// The real purge and the real job, with the rights of their role.
#[tokio::test]
async fn as_barras_ingest_a_reading_is_kept_and_a_purge_leaves_the_id_to_remove() {
    let staged = Staged::start().await;
    staged.ana();
    let user = UserId::from_uuid(Uuid::parse_str(ANA).unwrap());
    let ana = Customer {
        user,
        id: customer_id(1),
    };
    let api = SubscriptionRepository::new(&staged.pools_as("barras_api"));
    api.keep_customer(user, ana.id, at_hour(0)).await.unwrap();
    let pools = staged.pools_as("barras_ingest");
    let job = SubscriptionRepository::for_a_job(&pools);
    let removals = RemovalRepository::new(&pools);
    let reading = NewReading {
        started_at: at_hour(1),
        prompt: Prompt::Job,
        answer: CustomerAnswer::Known(vec![subscription("a")]),
    };

    let kept = job.keep(ana, reading).await.unwrap();
    let due = job.due(at_hour(999), None, 1).await.unwrap()[0];
    job.postpone(due, at_hour(1_000)).await.unwrap();
    let purge = DeletionRepository::new(&pools)
        .purge(user, OffsetDateTime::now_utc())
        .await
        .unwrap();

    assert!(matches!(kept, Kept::Replaced { .. }));
    assert!(matches!(purge, Purge::Deleted { .. }), "{purge:?}");
    assert_eq!(staged.count("billing_customers"), "0");
    assert_eq!(staged.count("subscriptions"), "0");
    assert_eq!(removals.pending(None, 9).await.unwrap(), [ana.id]);
    removals.forget(ana.id).await.unwrap();
    assert_eq!(staged.count("billing_removals"), "0");
    let pruned = NoticeRepository::new(&pools).prune(at_hour(0)).await;
    assert_eq!(pruned.unwrap(), 0);
}

// The three jobs of billing whole, on what a purge and a notice leave them.
#[tokio::test]
async fn the_jobs_of_billing_run_as_barras_ingest() {
    let staged = Staged::start().await;
    staged.ana();
    let user = UserId::from_uuid(Uuid::parse_str(ANA).unwrap());
    let api = staged.pools_as("barras_api");
    let subscriptions = SubscriptionRepository::new(&api);
    let id = subscriptions
        .keep_customer(user, customer_id(1), at_hour(0))
        .await
        .unwrap();
    let first = NewReading {
        started_at: at_hour(0),
        prompt: Prompt::Job,
        answer: CustomerAnswer::Known(vec![subscription("a")]),
    };
    subscriptions
        .keep(Customer { user, id }, first)
        .await
        .unwrap();
    staged.container.psql(
        "UPDATE barras.billing_customers SET next_read_at = read_at; \
         INSERT INTO barras.subscription_events (notice_id, kind, handled_at) \
         VALUES ('old', 'RENEWAL', '1969-01-01Z')",
    );
    let gone = customer_id(2);
    staged.container.psql(&format!(
        "INSERT INTO barras.billing_removals (customer_id) VALUES ('{}')",
        gone.expose()
    ));
    let fakes = Fakes::default();
    fakes.revenuecat.know(id, vec![]);
    let pools = staged.pools_as("barras_ingest");
    let store = Arc::new(SubscriptionRepository::for_a_job(&pools));

    let renewed = RenewSubscriptions {
        store: store.clone(),
        reader: CustomerReader {
            store,
            ..fakes.reader()
        },
        clock: fakes.clock.clone(),
    }
    .execute(RenewSubscriptionsInput { stopped: &|| false })
    .await
    .unwrap();
    let remove = RemoveCustomers {
        removals: Arc::new(RemovalRepository::new(&pools)),
        ..fakes.remove_customers()
    };
    let input = RemoveCustomersInput { stopped: &|| false };
    let asked = remove.execute(input).await.unwrap();
    let input = RemoveCustomersInput { stopped: &|| false };
    let removed = remove.execute(input).await.unwrap();
    let pruned = PruneNotices {
        notices: Arc::new(NoticeRepository::new(&pools)),
        clock: fakes.clock.clone(),
    }
    .execute()
    .await
    .unwrap();

    assert_eq!((renewed.read, renewed.failed), (1, 0), "{renewed:?}");
    assert_eq!((asked.asked, asked.failed), (1, 0), "{asked:?}");
    assert_eq!((removed.gone, removed.failed), (1, 0), "{removed:?}");
    assert_eq!(pruned, 1);
    assert_eq!(fakes.revenuecat.removed(), [gone]);
    assert_eq!(staged.count("subscriptions"), "0");
    assert_eq!(staged.count("billing_removals"), "0");
}
