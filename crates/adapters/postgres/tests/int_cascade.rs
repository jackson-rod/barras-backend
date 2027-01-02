//! The deletion's path in the catalog (BAR-112 plan S14): `barras.users` and every table that a
//! foreign key ties to it, walked to the end. Deleting a person's row takes the rest by cascade, so
//! every foreign key into the path cascades, a token's reference to its replacement and a draft's to
//! the transaction it became aside, and each has an index by which the cascade finds its rows rather than scanning its table.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

use std::collections::BTreeSet;

use barras_adapter_postgres::{DatabaseUrl, migrate};
use barras_testkit::PostgresContainer;
use sqlx::{Connection, PgConnection};

/// A foreign key as the catalog holds it: tables by their qualified names, its columns in order.
#[derive(Debug, sqlx::FromRow)]
struct ForeignKey {
    name: String,
    table: String,
    referenced: String,
    on_delete: String,
    columns: Vec<String>,
    /// Whether an index of its table starts with the column that names the referenced row's `id`,
    /// so that the cascade of one row reads that row's alone. One led by `user_id` beside an
    /// `account_id` would read all the person has for each of their accounts. Its predicate, if it
    /// has one, is that this column is not null, which the cascade's `=` implies.
    indexed: bool,
}

impl ForeignKey {
    /// A chain's tokens go with their session together, so a token's reference to its replacement
    /// keeps `NO ACTION`: a cascade on it would only walk the chain again.
    fn is_the_chain(&self) -> bool {
        self.table == "barras.refresh_tokens"
            && self.referenced == "barras.refresh_tokens"
            && self.columns == ["replaced_by"]
    }

    /// A draft outlives the transaction it became, for its fingerprint, so its reference turns null
    /// when a person deletes that one. It goes with its person through a key of its own.
    fn is_what_a_draft_became(&self) -> bool {
        self.table == "barras.transaction_drafts"
            && self.referenced == "barras.transactions"
            && self.columns == ["transaction_id"]
    }

    fn describe(&self) -> String {
        format!(
            "{} of {} ({}) into {}",
            self.name,
            self.table,
            self.columns.join(", "),
            self.referenced
        )
    }
}

const FOREIGN_KEYS: &str = "
    SELECT c.conname::text AS name,
           (SELECT n.nspname || '.' || r.relname FROM pg_class r
            JOIN pg_namespace n ON n.oid = r.relnamespace WHERE r.oid = c.conrelid) AS table,
           (SELECT n.nspname || '.' || r.relname FROM pg_class r
            JOIN pg_namespace n ON n.oid = r.relnamespace WHERE r.oid = c.confrelid) AS referenced,
           c.confdeltype::text AS on_delete,
           ARRAY(
               SELECT a.attname::text
               FROM unnest(c.conkey) WITH ORDINALITY AS k (number, position)
               JOIN pg_attribute a ON a.attrelid = c.conrelid AND a.attnum = k.number
               ORDER BY k.position
           ) AS columns,
           EXISTS (
               SELECT 1 FROM pg_index i
               WHERE i.indrelid = c.conrelid
                 AND i.indisvalid
                 AND i.indkey[0] = (
                     SELECT k.own
                     FROM unnest(c.conkey, c.confkey) AS k (own, referenced)
                     JOIN pg_attribute r ON r.attrelid = c.confrelid AND r.attnum = k.referenced
                     ORDER BY r.attname = 'id' DESC
                     LIMIT 1
                 )
                 AND (
                     i.indpred IS NULL
                     OR pg_get_expr(i.indpred, i.indrelid) = (
                         SELECT format('(%I IS NOT NULL)', a.attname)
                         FROM pg_attribute a
                         WHERE a.attrelid = i.indrelid AND a.attnum = i.indkey[0]
                     )
                 )
           ) AS indexed
    FROM pg_constraint c
    WHERE c.contype = 'f'
    ORDER BY 2, 1";

/// `barras.users` and every table whose foreign key reaches it, through any number of others.
fn path(keys: &[ForeignKey]) -> BTreeSet<String> {
    let mut path = BTreeSet::from(["barras.users".to_owned()]);
    loop {
        let joining: Vec<String> = keys
            .iter()
            .filter(|key| path.contains(&key.referenced) && !path.contains(&key.table))
            .map(|key| key.table.clone())
            .collect();
        if joining.is_empty() {
            return path;
        }
        path.extend(joining);
    }
}

#[tokio::test]
async fn every_foreign_key_into_a_persons_rows_cascades_and_has_its_index() {
    let container = PostgresContainer::start().await;
    migrate(&DatabaseUrl::parse(container.url()).unwrap())
        .await
        .unwrap();
    let mut connection = PgConnection::connect(container.url()).await.unwrap();
    let keys: Vec<ForeignKey> = sqlx::query_as(FOREIGN_KEYS)
        .fetch_all(&mut connection)
        .await
        .unwrap();

    let path = path(&keys);

    // The walk itself: a table two steps away, through `sessions` or `investments`, is reached.
    let known = [
        "barras.users",
        "barras.user_identities",
        "barras.sessions",
        "barras.refresh_tokens",
        "barras.user_consents",
        "barras.passkeys",
        "barras.user_settings",
        "barras.financial_profiles",
        "barras.accounts",
        "barras.investments",
        "barras.investment_movements",
        "barras.capital_snapshots",
        "barras.categories",
        "barras.transactions",
        "barras.repetitions",
        "barras.transfers",
        "barras.budgets",
        "barras.goals",
        "barras.goal_contributions",
        "barras.transaction_drafts",
        "barras.record_claims",
        "barras.notification_preferences",
        "barras.device_tokens",
        "barras.push_tickets",
        "barras.favorites",
        "barras.billing_customers",
        "barras.subscriptions",
        "barras.watchlists",
        "barras.watchlist_items",
        "barras.price_alerts",
    ];
    let unreached: Vec<&str> = known
        .into_iter()
        .filter(|table| !path.contains(*table))
        .collect();
    assert!(
        unreached.is_empty(),
        "the path lacks {unreached:?}: {path:?}"
    );
    let mut problems = Vec::new();
    for key in keys.iter().filter(|key| path.contains(&key.referenced)) {
        // In `pg_constraint`, `a` is NO ACTION, `n` is SET NULL and `c` is CASCADE.
        let expected = if key.is_the_chain() {
            "a"
        } else if key.is_what_a_draft_became() {
            "n"
        } else {
            "c"
        };
        if key.on_delete != expected {
            problems.push(format!(
                "{} deletes with {:?}, not {expected:?}",
                key.describe(),
                key.on_delete
            ));
        }
        if !key.indexed {
            problems.push(format!(
                "{} has no index, of all its rows, led by the column of the referenced id",
                key.describe()
            ));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
