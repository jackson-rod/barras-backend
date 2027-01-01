//! The deletion of the largest person (BAR-112 plan S7): one person at every limit among 10,000
//! others, filled with SQL in a Postgres of the test's own, then `purge` timed on them.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

use std::num::NonZeroU32;
use std::time::{Duration, Instant};

use barras_adapter_postgres::{DatabaseUrl, DeletionRepository, Pools, migrate};
use barras_identity::domain::email_address::EmailAddress;
use barras_identity::ports::{Purge, PurgeStore};
use barras_kernel::UserId;
use barras_testkit::PostgresContainer;
use sqlx::{Connection, PgConnection};
use time::OffsetDateTime;

/// The largest person, `$1`, in every table of the deletion's path: the largest person of the load
/// test of Home (here with the 200 investments a person ever makes, not 50, and the 5,000 movements
/// each may hold, every one naming an account, 400 days of snapshots in three classes and four
/// currencies), three identities, the consent, settings and a financial profile, the four switches
/// of its notifications, 50 favourites, 10 lists of 50 instruments, 200 price alerts, the 200 accounts and the 200 categories a person ever
/// makes, the 428 budgets those allow (for the month and for the week, one on all expenses, one on
/// each of the 13 categories everyone has and one on each of the 200), 100,000 transactions spread
/// over the accounts and the categories, half in categories of their own, the 50 repetitions they may
/// have, 100,000 transfers between the accounts, the 1,000 goals they ever make and the 10,000
/// contributions they may keep, one in ten in an investment, 5 passkeys, and 50 sessions, each with
/// a push token, 200 notifications whose receipt is still to be read, one for each alert, and a month
/// of rotations every 15 minutes: 3,000 refresh tokens, each replaced by the next; and the claim of
/// the id of every record they made: 1,200,000 movements, transactions and transfers, 200 accounts,
/// 200 investments, 1,000 goals, 10,000 contributions, 10 lists and 200 price alerts; and those of the 100,000 records they may
/// have deleted in 91 days; and the 100,000 drafts they may keep, 100 of them open, in their
/// accounts and categories, and each other the one of a transaction, whose deletion looks for it.
/// Last, their deletion, warned and due a day ago.
const LARGEST: [&str; 30] = [
    "INSERT INTO barras.users (id, email, role, created_at) \
     VALUES ($1, 'largest@example.com', 'trader', now() - interval '1 year')",
    "INSERT INTO barras.user_identities (provider, subject, user_id, email, created_at) \
     SELECT provider, subject, $1, 'largest@example.com', now() - interval '1 year' \
     FROM (VALUES ('email', 'largest@example.com'), ('apple', '001.largest'), \
                  ('google', '1000000000')) AS identity (provider, subject)",
    "INSERT INTO barras.user_consents (user_id, consent_version_id, accepted_at) \
     SELECT $1, id, now() - interval '1 year' FROM barras.consent_versions",
    "INSERT INTO barras.user_settings (user_id, created_at, updated_at) VALUES ($1, now(), now())",
    "INSERT INTO barras.financial_profiles (user_id, created_at, updated_at) \
     VALUES ($1, now(), now())",
    "INSERT INTO barras.accounts \
         (id, user_id, name, kind, currency, balance, archived_at, created_at, updated_at) \
     SELECT uuidv7(), $1, 'Cuenta ' || n, 'cash', (ARRAY['COP', 'USD', 'EUR', 'VES'])[1 + n % 4], \
            0, CASE WHEN n > 50 THEN now() END, now(), now() \
     FROM generate_series(1, 200) AS n",
    // Thirty active and the rest archived, whose names an active one may repeat.
    "INSERT INTO barras.categories \
         (id, user_id, kind, name, archived_at, created_at, updated_at) \
     SELECT uuidv7(), $1, 'expense', 'Categoría ' || n % 30, CASE WHEN n > 30 THEN now() END, \
            now(), now() \
     FROM generate_series(1, 200) AS n",
    // One a period for the total, for each code and for each own category.
    "INSERT INTO barras.budgets \
         (id, user_id, category_code, category_id, period, amount, currency, created_at, updated_at) \
     SELECT uuidv7(), $1, category.code, category.id, period, 1, 'COP', now(), now() \
     FROM unnest(ARRAY['month', 'week']) AS period, \
          (SELECT NULL AS code, NULL::uuid AS id \
           UNION ALL \
           SELECT unnest(ARRAY['housing', 'utilities', 'groceries', 'dining', 'transport', \
                               'internet_and_phone', 'health', 'education', 'leisure', 'debt', \
                               'subscriptions', 'insurance', 'other']), NULL \
           UNION ALL \
           SELECT NULL, id FROM barras.categories WHERE user_id = $1) AS category",
    // The most a person keeps, spread over every account and every category.
    "INSERT INTO barras.transactions \
         (id, user_id, account_id, kind, amount, category_code, category_id, occurred_at, \
          created_at, updated_at) \
     SELECT uuidv7(), $1, account.ids[1 + n % 200], 'expense', 1, \
            CASE WHEN n % 2 = 0 THEN 'other' END, \
            CASE WHEN n % 2 = 1 THEN category.ids[1 + n / 2 % 200] END, \
            now() - n * interval '1 hour', now(), now() \
     FROM generate_series(1, 100000) AS n, \
          (SELECT array_agg(id) AS ids FROM barras.accounts WHERE user_id = $1) AS account, \
          (SELECT array_agg(id) AS ids FROM barras.categories WHERE user_id = $1) AS category",
    "INSERT INTO barras.repetitions \
         (id, user_id, account_id, kind, amount, category_id, day, next_on, created_at, updated_at) \
     SELECT uuidv7(), $1, account.ids[n], 'expense', 1, category.ids[n], 1, current_date, now(), \
            now() \
     FROM generate_series(1, 50) AS n, \
          (SELECT array_agg(id) AS ids FROM barras.accounts WHERE user_id = $1) AS account, \
          (SELECT array_agg(id) AS ids FROM barras.categories WHERE user_id = $1) AS category",
    // The most a person keeps, each between two of every account.
    "INSERT INTO barras.transfers \
         (id, user_id, from_account_id, to_account_id, sent, received, occurred_at, created_at) \
     SELECT uuidv7(), $1, account.ids[1 + n % 200], account.ids[1 + (n + 1 + n / 200 % 199) % 200], \
            1, 1, now() - n * interval '1 hour', now() \
     FROM generate_series(1, 100000) AS n, \
          (SELECT array_agg(id) AS ids FROM barras.accounts WHERE user_id = $1) AS account",
    "INSERT INTO barras.investments \
         (id, user_id, name, class, institution, currency, quantity, value, created_at, \
          updated_at) \
     SELECT uuidv7(), $1, 'Inversión ' || n, (ARRAY['crypto', 'stocks', 'bank'])[1 + n % 3], \
            'other', (ARRAY['COP', 'USD', 'EUR', 'VES'])[1 + n % 4], 50, 500, now(), now() \
     FROM generate_series(1, 200) AS n",
    "INSERT INTO barras.investment_movements \
         (id, investment_id, user_id, kind, occurred_at, quantity, unit_price, created_at, \
          account_id, account_amount) \
     SELECT uuidv7(), investment.id, $1, 'buy', now() - n * interval '1 hour', 1, 10, now(), \
            account.ids[1 + n % 200], 10 \
     FROM barras.investments AS investment CROSS JOIN generate_series(1, 5000) AS n \
          CROSS JOIN (SELECT array_agg(id) AS ids FROM barras.accounts WHERE user_id = $1) \
              AS account \
     WHERE investment.user_id = $1",
    "INSERT INTO barras.goals \
         (id, user_id, name, target, currency, achieved_by_hand, closed_at, created_at, updated_at) \
     SELECT uuidv7(), $1, 'Meta ' || n, 1000, 'COP', false, CASE WHEN n > 50 THEN now() END, \
            now(), now() \
     FROM generate_series(1, 1000) AS n",
    "INSERT INTO barras.goal_contributions \
         (id, user_id, goal_id, kind, amount, account_id, investment_id, occurred_at, created_at) \
     SELECT uuidv7(), $1, goal.ids[1 + n % 1000], 'add', 1, \
            CASE WHEN n % 10 > 0 THEN account.ids[1 + n % 200] END, \
            CASE WHEN n % 10 = 0 THEN investment.ids[1 + n / 10 % 50] END, \
            now() - n * interval '1 hour', now() \
     FROM generate_series(1, 10000) AS n, \
          (SELECT array_agg(id) AS ids FROM barras.goals WHERE user_id = $1) AS goal, \
          (SELECT array_agg(id) AS ids FROM barras.accounts WHERE user_id = $1) AS account, \
          (SELECT array_agg(id) AS ids FROM barras.investments WHERE user_id = $1) AS investment",
    "INSERT INTO barras.capital_snapshots (user_id, day, class, currency, amount) \
     SELECT $1, current_date - n, class, currency, 1000 \
     FROM generate_series(1, 400) AS n, \
          unnest(ARRAY['crypto', 'stocks', 'bank']) AS class, \
          unnest(ARRAY['COP', 'USD', 'EUR', 'VES']) AS currency",
    "INSERT INTO barras.notification_preferences (user_id, kind, enabled) \
     SELECT $1, kind, false FROM unnest(ARRAY['price_alerts', 'trends', 'news', 'goals']) AS kind",
    "INSERT INTO barras.favorites (user_id, instrument_id, created_at) \
     SELECT $1, id, now() FROM barras.instruments ORDER BY id LIMIT 50",
    "INSERT INTO barras.watchlists (id, user_id, name, created_at, updated_at) \
     SELECT uuidv7(), $1, 'Lista ' || n, now(), now() FROM generate_series(1, 10) AS n",
    "INSERT INTO barras.watchlist_items (watchlist_id, position, instrument_id) \
     SELECT list.id, instrument.position, instrument.id \
     FROM barras.watchlists AS list \
          CROSS JOIN (SELECT id, row_number() OVER (ORDER BY id) AS position \
                      FROM barras.instruments ORDER BY id LIMIT 50) AS instrument \
     WHERE list.user_id = $1",
    "INSERT INTO barras.price_alerts \
         (id, user_id, instrument_id, price, direction, state, turned_on_at, fired_at, created_at, \
          updated_at) \
     SELECT uuidv7(), $1, '01a295e5-e000-7000-8000-0000000a0001', n, 'above', \
            CASE WHEN n > 50 THEN 'fired' ELSE 'waiting' END, now(), \
            CASE WHEN n > 50 THEN now() END, now(), now() \
     FROM generate_series(1, 200) AS n",
    "INSERT INTO barras.passkeys (id, user_id, credential_id, record, created_at) \
     SELECT uuidv7(), $1, sha256(convert_to('passkey ' || n, 'UTF8')), '{}', now() \
     FROM generate_series(1, 5) AS n",
    "INSERT INTO barras.sessions (id, user_id, created_at, last_used_at) \
     SELECT uuidv7(), $1, now() - interval '3000 minutes' * 15, now() \
     FROM generate_series(1, 50)",
    "INSERT INTO barras.device_tokens (session_id, user_id, token, updated_at) \
     SELECT id, $1, 'ExponentPushToken[' || id || ']', now() \
     FROM barras.sessions WHERE user_id = $1",
    "INSERT INTO barras.push_tickets (id, session_id, sent_at) \
     SELECT id || ' ' || n, id, now() FROM barras.sessions, generate_series(1, 200) AS n \
     WHERE user_id = $1",
    // Each token is replaced by the next of its session, the last by none, as a refresh writes
    // them: a chain never leaves its session, so that the cascade deletes it whole.
    "INSERT INTO barras.refresh_tokens (sha256, session_id, created_at, replaced_at, replaced_by) \
     SELECT sha256(convert_to(session.id || ' ' || n, 'UTF8')), session.id, \
            now() - (3000 - n) * interval '15 minutes', \
            CASE WHEN n < 3000 THEN now() - (2999 - n) * interval '15 minutes' END, \
            CASE WHEN n < 3000 THEN sha256(convert_to(session.id || ' ' || n + 1, 'UTF8')) END \
     FROM barras.sessions AS session CROSS JOIN generate_series(1, 3000) AS n \
     WHERE session.user_id = $1",
    "INSERT INTO barras.record_claims (id, user_id, kind, digest) \
     SELECT id, $1, kind, sha256(convert_to(id::text, 'UTF8')) FROM ( \
         SELECT id, 'transaction' FROM barras.transactions WHERE user_id = $1 \
         UNION ALL SELECT id, 'transfer' FROM barras.transfers WHERE user_id = $1 \
         UNION ALL SELECT id, 'movement' FROM barras.investment_movements WHERE user_id = $1 \
         UNION ALL SELECT id, 'account' FROM barras.accounts WHERE user_id = $1 \
         UNION ALL SELECT id, 'investment' FROM barras.investments WHERE user_id = $1 \
         UNION ALL SELECT id, 'goal' FROM barras.goals WHERE user_id = $1 \
         UNION ALL SELECT id, 'contribution' FROM barras.goal_contributions WHERE user_id = $1 \
         UNION ALL SELECT id, 'watchlist' FROM barras.watchlists WHERE user_id = $1 \
         UNION ALL SELECT id, 'price_alert' FROM barras.price_alerts WHERE user_id = $1 \
     ) AS record (id, kind)",
    "INSERT INTO barras.record_claims (id, user_id, kind, deleted_at) \
     SELECT uuidv7(), $1, 'transaction', now() - n * interval '1 minute' \
     FROM generate_series(1, 100000) AS n",
    "INSERT INTO barras.transaction_drafts \
         (id, user_id, source, state, fingerprint, account_id, kind, amount, currency, \
          occurred_at, merchant, category_id, transaction_id, closed_at, created_at) \
     SELECT uuidv7(), $1, 'receipt', CASE WHEN open THEN 'ready' ELSE 'confirmed' END, \
            sha256(convert_to('draft ' || id, 'UTF8')), CASE WHEN open THEN account_id END, \
            CASE WHEN open THEN kind END, CASE WHEN open THEN amount END, \
            CASE WHEN open THEN 'COP' END, CASE WHEN open THEN occurred_at END, \
            CASE WHEN open THEN 'Tienda' END, CASE WHEN open THEN category_id END, \
            CASE WHEN NOT open THEN id END, CASE WHEN NOT open THEN now() END, now() \
     FROM (SELECT *, row_number() OVER (ORDER BY id) <= 100 AS open \
           FROM barras.transactions WHERE user_id = $1) AS spent",
    "INSERT INTO barras.account_deletions \
         (id, user_id, address_digest, requested_at, due_at, warned_at) \
     VALUES (uuidv7(), $1, sha256('largest'), now() - interval '40 days', now() - interval '1 day', \
             now() - interval '2 days')",
];

/// 10,000 other people, each with an account, an investment and a session.
const OTHERS: &str = "WITH other AS ( \
         INSERT INTO barras.users (id, email, role, created_at) \
         SELECT uuidv7(), 'person' || n || '@example.com', 'trader', now() \
         FROM generate_series(1, 10000) AS n \
         RETURNING id \
     ), accounts AS ( \
         INSERT INTO barras.accounts \
             (id, user_id, name, kind, currency, balance, created_at, updated_at) \
         SELECT uuidv7(), id, 'Ahorros', 'cash', 'COP', 1000, now(), now() FROM other \
     ), investments AS ( \
         INSERT INTO barras.investments \
             (id, user_id, name, class, institution, currency, quantity, value, created_at, \
              updated_at) \
         SELECT uuidv7(), id, 'Inversión', 'crypto', 'binance', 'COP', 1, 100, now(), now() \
         FROM other \
     ) \
     INSERT INTO barras.sessions (id, user_id, created_at, last_used_at) \
     SELECT uuidv7(), id, now(), now() FROM other";

/// How many rows each table of the deletion's path holds, of everyone.
const ROWS: [&str; 28] = [
    "SELECT count(*) FROM barras.users",
    "SELECT count(*) FROM barras.user_identities",
    "SELECT count(*) FROM barras.sessions",
    "SELECT count(*) FROM barras.refresh_tokens",
    "SELECT count(*) FROM barras.user_consents",
    "SELECT count(*) FROM barras.passkeys",
    "SELECT count(*) FROM barras.user_settings",
    "SELECT count(*) FROM barras.financial_profiles",
    "SELECT count(*) FROM barras.accounts",
    "SELECT count(*) FROM barras.investments",
    "SELECT count(*) FROM barras.investment_movements",
    "SELECT count(*) FROM barras.capital_snapshots",
    "SELECT count(*) FROM barras.notification_preferences",
    "SELECT count(*) FROM barras.device_tokens",
    "SELECT count(*) FROM barras.push_tickets",
    "SELECT count(*) FROM barras.favorites",
    "SELECT count(*) FROM barras.categories",
    "SELECT count(*) FROM barras.budgets",
    "SELECT count(*) FROM barras.transactions",
    "SELECT count(*) FROM barras.repetitions",
    "SELECT count(*) FROM barras.transfers",
    "SELECT count(*) FROM barras.record_claims",
    "SELECT count(*) FROM barras.transaction_drafts",
    "SELECT count(*) FROM barras.goals",
    "SELECT count(*) FROM barras.goal_contributions",
    "SELECT count(*) FROM barras.watchlists",
    "SELECT count(*) FROM barras.watchlist_items",
    "SELECT count(*) FROM barras.price_alerts",
];

async fn rows(connection: &mut PgConnection) -> Vec<i64> {
    let mut counts = Vec::new();
    for sql in ROWS {
        let count: i64 = sqlx::query_scalar(sql)
            .fetch_one(&mut *connection)
            .await
            .unwrap();
        counts.push(count);
    }
    counts
}

#[tokio::test]
async fn the_largest_person_is_purged_whole_within_10_seconds() {
    let container = PostgresContainer::start().await;
    let url = DatabaseUrl::parse(container.url()).unwrap();
    migrate(&url).await.unwrap();
    let largest = UserId::generate();
    // A connection of its own: the pool's statement timeout of 5 seconds would cut the fill.
    let mut connection = PgConnection::connect(container.url()).await.unwrap();
    let filling = Instant::now();
    // The fill checks no key: a check on each of some 3 million rows is most of its time, and the
    // counts below say what it left.
    sqlx::raw_sql("SET session_replication_role = replica")
        .execute(&mut connection)
        .await
        .unwrap();
    sqlx::query(OTHERS).execute(&mut connection).await.unwrap();
    for statement in LARGEST {
        sqlx::query(statement)
            .bind(largest.as_uuid())
            .execute(&mut connection)
            .await
            .unwrap();
    }
    // Fresh statistics, as a database that has lived has, so that the plans are its own.
    sqlx::raw_sql("VACUUM (ANALYZE)")
        .execute(&mut connection)
        .await
        .unwrap();
    let filled = filling.elapsed();
    let before = rows(&mut connection).await;
    assert_eq!(
        before,
        [
            10_001, 3, 10_050, 150_000, 1, 5, 1, 1, 10_200, 10_200, 1_000_000, 4_800, 4, 50,
            10_000, 50, 200, 428, 100_000, 50, 100_000, 1_311_610, 100_000, 1_000, 10_000, 10, 500,
            200
        ]
    );
    let pools = Pools::new("barras-ingest", &url, &url, NonZeroU32::new(2).unwrap());
    let deletions = DeletionRepository::new(&pools);

    let purging = Instant::now();
    let purge = deletions
        .purge(largest, OffsetDateTime::now_utc())
        .await
        .unwrap();
    let purged = purging.elapsed();

    println!("filled in {filled:?}, purged in {purged:?}");
    // A guard against a missing index or a table without a limit: what serves everyone
    // no longer waits for the purge, but the pruning of old push tokens (BAR-118 plan R3).
    assert!(purged < Duration::from_secs(10), "purged in {purged:?}");
    let address = EmailAddress::parse("largest@example.com").unwrap();
    assert_eq!(
        purge,
        Purge::Deleted {
            address,
            warned: true
        }
    );
    let after = rows(&mut connection).await;
    assert_eq!(
        after,
        [
            10_000, 0, 10_000, 0, 0, 0, 0, 0, 10_000, 10_000, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 0, 0, 0, 0
        ]
    );
}
