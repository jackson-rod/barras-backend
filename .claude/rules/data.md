---
paths:
  - "crates/adapters/postgres/**"
  - "migrations/**"
  - "seeds/**"
  - ".sqlx/**"
  - "sqlx.toml"
---

# Data access

## Data access

- sqlx 0.9 with hand-written SQL, checked at compile time in offline mode. No ORM. Commit the offline query metadata in `.sqlx/` (ADR-0007).
- A query is a compile-time checked macro: `query!`, `query_as!` or `query_scalar!`. Only SQL the compiler cannot see takes a string at run time, marked with sqlx's `AssertSqlSafe`: a seed file, and the statements that drop and create a database (ADR-0030).
- Every cargo command compiles offline, with `SQLX_OFFLINE=true` from `.cargo/config.toml`, or from the postgres adapter's build script when it is unset: no build connects to a database (ADR-0030).
- After changing a query or adding a migration, run `just db-prepare` and commit what it changes in `.sqlx/`. `just db-check` fails until then, in `just verify` and in CI (ADR-0030).
- Two pools: primary for writes and for reads that follow a write; a read pool for read models (a replica when one exists) (ADR-0007). They are built without connecting. Each opens at most `API_DATABASE_POOL_SIZE` connections and keeps none while idle, gives up getting one after 2 seconds, and gives each statement 5 seconds (`statement_timeout`). When the two URLs are the same, one pool serves both roles (ADR-0030).
- Read models aggregate in SQL. Lists use cursor pagination, never `OFFSET`, with at most 50 items per page (ADR-0007).
- Each repository has an explicit mapper in both directions (ADR-0007).
- SQL names the schema of every table it touches (`barras.users`): no query depends on a connection's `search_path` (ADR-0030).
- A job that serves everyone and holds a person takes their row `FOR KEY SHARE SKIP LOCKED`, and passes over whom it does not get: a long purge of one person never holds back the others. A person's own write waits, with `hold_person` (ADR-0045; BAR-118 plan R1, R2).
- The schema changes only through migrations in `migrations/` (ADR-0007). Every non-hidden entry in `migrations/` must be a regular file named `YYYYMMDDHHMMSS_snake_case.sql`, with ASCII digits, and no two may share a version; `migrations/` itself must be a folder, not a link (`check-structure`). `just db-migrate <name>` creates one.
- A migration that cannot run inside a transaction, such as `CREATE INDEX CONCURRENTLY`, starts with sqlx's `-- no-transaction` line and a comment that says why (ADR-0030).
- sqlx's history table is `public._sqlx_migrations`, named in the postgres adapter's `migrate.rs` and, for sqlx-cli, in `sqlx.toml`; a test fails when the two differ (ADR-0030).
- SQL that looks odd (a partial index, a CHECK) carries a comment that says why (ADR-0007).
- Seeds are local development data, such as the demo user: SQL files in `seeds/`, named like migrations, no two sharing a version (`check-structure`). `barras-api seed` and `reset` apply them in name order, in one transaction, only when `APP_ENV` is `local` and the database is the local one. A seed never ends that transaction with `COMMIT` or `ROLLBACK`: the run fails naming it, and what it did may stay (ADR-0030).
- Reference data that every environment needs, such as the role `trader`, the permission catalog, the plans and the currencies, never goes in a seed: it comes in a migration or from its module's code, since seeds never reach production (ADR-0030). The currencies a person may pick are the kernel's `CURRENCIES`, which a migration mirrors in `barras.currencies`, and an `int_` test keeps the two equal; a stored currency reads whatever the table holds, so only a save meets the list. The fixed codes of the lists a person picks from live in their module's code, with no table, or in the kernel's when two modules validate them, as the institutions do (ADR-0042; BAR-19 plan; BAR-22 spec §3.3).
- A new table: check what each binary may do to it in `infra/staging/sql/roles.sql` (`staging.md`).
- Money, time, ids and forward-only migrations are in `CLAUDE.md`.
