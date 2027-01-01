-- The database's roles (BAR-105 spec §3.7), made by each deploy as the superuser, which owns the
-- database `barras` until this script hands it to barras_owner: once before the migrations and once
-- after them. Running it again changes nothing but the passwords, which it sets to those of
-- roles.env each time, and the rights of barras_api and barras_ingest on the tables the migrations
-- have made since its last run.
--
--   barras_owner   owns the database, and so the schemas and tables the migrations create; only
--                  the deploy's `migrate` logs in as it
--   barras_api,    read and write the tables of those schemas through default privileges, and
--   barras_ingest  own nothing; neither writes barras.instruments, barras.instrument_aliases nor
--                  barras.indicator_series, which both read; barras_api reads barras.quotes_latest, barras.market_bars,
--                  barras.headlines, barras.headline_instruments, barras.trends,
--                  barras.trend_history, barras.indicator_observations and
--                  barras.bank_rates, which barras_ingest alone writes; and barras_ingest reads
--                  none of barras.refresh_tokens, barras.passkeys, barras.favorites,
--                  barras.watchlists, barras.watchlist_items,
--                  barras.categories, barras.transfers, barras.investment_movements,
--                  barras.budgets, barras.goals and barras.goal_contributions, nor writes them;
--                  of barras.transaction_drafts only what tells which drafts have waited too long,
--                  to erase them; and of barras.transactions and barras.record_claims only what
--                  counts a person's, to add the transactions they asked to repeat, of which it
--                  changes, deletes and reads none; it reads barras.repetitions and barras.accounts,
--                  makes and deletes none of either, and changes only a repetition's next day and
--                  what a balance's move writes of an account; it reads barras.price_alerts,
--                  and changes only what marks one as fired; of the subscriptions it writes what
--                  a reading of RevenueCat says, makes no person's id there and changes none, and
--                  of the notices handled it reads their time alone, to delete the old ones; and
--                  barras.billing_removals, the ids of accounts deleted, and barras.push_tickets,
--                  the notifications whose receipt is still to be read, are its alone, and it
--                  changes no ticket

\set ON_ERROR_STOP on
-- An error names no statement, and so no password.
\set VERBOSITY terse
\set SHOW_CONTEXT never

\getenv owner_password BARRAS_OWNER_PASSWORD
\getenv api_password BARRAS_API_PASSWORD
\getenv ingest_password BARRAS_INGEST_PASSWORD

-- A password the container was not given stops the script, by its variable's name, before it changes
-- anything.
\if :{?owner_password}
\else
  DO $$ BEGIN RAISE EXCEPTION 'BARRAS_OWNER_PASSWORD is not set'; END $$;
\endif
\if :{?api_password}
\else
  DO $$ BEGIN RAISE EXCEPTION 'BARRAS_API_PASSWORD is not set'; END $$;
\endif
\if :{?ingest_password}
\else
  DO $$ BEGIN RAISE EXCEPTION 'BARRAS_INGEST_PASSWORD is not set'; END $$;
\endif

BEGIN;

SELECT format('CREATE ROLE %I', name)
FROM unnest(ARRAY['barras_owner', 'barras_api', 'barras_ingest']) AS name
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = name)
\gexec

ALTER ROLE barras_owner LOGIN PASSWORD :'owner_password';
ALTER ROLE barras_api LOGIN PASSWORD :'api_password';
ALTER ROLE barras_ingest LOGIN PASSWORD :'ingest_password';

-- The superuser may act as barras_owner when it says so, which handing over the database needs, and
-- never holds its privileges otherwise.
GRANT barras_owner TO CURRENT_USER WITH INHERIT FALSE, SET TRUE;
ALTER DATABASE barras OWNER TO barras_owner;

SET ROLE barras_owner;

-- What barras_owner creates from now on, the migrations' schemas and tables.
ALTER DEFAULT PRIVILEGES GRANT USAGE ON SCHEMAS TO barras_api, barras_ingest;
ALTER DEFAULT PRIVILEGES GRANT SELECT, INSERT, UPDATE, DELETE ON TABLES TO barras_api, barras_ingest;
ALTER DEFAULT PRIVILEGES GRANT USAGE, SELECT ON SEQUENCES TO barras_api, barras_ingest;

-- sqlx keeps its history in public._sqlx_migrations, which barras_owner creates: the default
-- privileges reach it too, so the two roles lose their way into `public` instead.
REVOKE ALL ON SCHEMA public FROM PUBLIC;

-- No job of barras-ingest reads the refresh tokens' digests, the passkeys, the favourites, the
-- lists of instruments, the categories people made, their transfers, their investments' movements, their budgets or their goals
-- with the contributions to them, nor what their transactions and the claims of their records' ids
-- say, nor makes or deletes what a person asked to repeat, so its role loses what the default
-- privileges gave it on them, and the next statement gives back the little that one job needs of the
-- last three (BAR-97 spec §3.11; BAR-32 spec §3.21; BAR-43 spec §3.15; BAR-114 plan;
-- BAR-116 plan; BAR-50 spec §3.10; BAR-57 plan R9).
-- Its deletion of a person still reaches the fourteen, since Postgres runs a cascade with the rights of
-- the table's owner. The tables come with the migrations, which the first run of this script precedes: it runs again after them
-- (infra/staging/deploy.sh), and a run before them revokes nothing.
SELECT format('REVOKE ALL ON TABLE barras.%I FROM barras_ingest', name)
FROM unnest(ARRAY[
    'refresh_tokens', 'passkeys', 'favorites', 'categories', 'transactions', 'transfers',
    'investment_movements', 'budgets', 'goals', 'goal_contributions', 'record_claims',
    'repetitions', 'watchlists', 'watchlist_items'
]) AS name
WHERE to_regclass(format('barras.%I', name)) IS NOT NULL
\gexec

-- The job that records what people asked to repeat every month (BAR-115 plan R10; ADR-0059) counts a
-- person's transactions and the claims of those they deleted, which bound how many they may have, and
-- adds a transaction. It never reads the amount or the note of one, nor changes or deletes one. It
-- reads a repetition whole, since it records its amount and its note, and moves its next day on, but
-- makes, deletes and changes nothing else of one. Its role gets back those columns alone, in the transaction that took them, so that a run while the job works takes
-- nothing from it. The accounts have a statement of their own, below; the settings it has by the
-- default privileges.
-- `transactions` was there before the column `repeated`, which one of the migrations of BAR-115
-- brings, after the one that makes `repetitions`, so it is the column that is asked for: as above, a
-- run before it gives nothing.
SELECT rights
FROM unnest(ARRAY[
    'GRANT SELECT (id, user_id) ON TABLE barras.transactions TO barras_ingest',
    'GRANT INSERT (id, user_id, account_id, kind, amount, category_code, category_id, occurred_at, '
        'note, repeated, created_at, updated_at) ON TABLE barras.transactions TO barras_ingest',
    'GRANT SELECT (user_id, deleted_at) ON TABLE barras.record_claims TO barras_ingest',
    'GRANT SELECT, UPDATE (next_on, updated_at) ON TABLE barras.repetitions TO barras_ingest'
]) AS rights
WHERE EXISTS (
    SELECT FROM pg_attribute
    WHERE attrelid = to_regclass('barras.transactions') AND attname = 'repeated'
      AND NOT attisdropped
)
\gexec

-- The snapshots read the accounts, and the job above locks one and writes its balance with the
-- statement that `barras-api` writes an account with, `store_account`: those columns, and no other,
-- are its to change (BAR-115 plan R10). It makes none and deletes none, since a deletion there would
-- take the account's transactions with it; the purge's cascade runs with the owner's rights, as
-- above. It keeps its SELECT, and all in one transaction, so that a run while a job works takes
-- nothing from it. A run before the migration that brings `opening_balance` changes nothing.
SELECT rights
FROM unnest(ARRAY[
    'REVOKE INSERT, UPDATE, DELETE ON TABLE barras.accounts FROM barras_ingest',
    'GRANT UPDATE (name, institution, balance, opening_balance, updated_at) '
        'ON TABLE barras.accounts TO barras_ingest'
]) WITH ORDINALITY AS step (rights, position)
WHERE EXISTS (
    SELECT FROM pg_attribute
    WHERE attrelid = to_regclass('barras.accounts') AND attname = 'opening_balance'
      AND NOT attisdropped
)
ORDER BY position
\gexec

-- The job that erases the drafts no one confirmed asks which are old and empties them (BAR-49 plan
-- R7). It never reads what a draft says of a person's purchases, nor its fingerprint, nor makes or
-- deletes one: its role loses everything and gets back those columns alone, in one transaction, so
-- that a run while the job works takes nothing from it. As above, a run before the migration that
-- makes the table changes nothing.
SELECT rights
FROM unnest(ARRAY[
    'REVOKE ALL ON TABLE barras.transaction_drafts FROM barras_ingest',
    'GRANT SELECT (id, state, created_at) ON TABLE barras.transaction_drafts TO barras_ingest',
    'GRANT UPDATE (state, closed_at, account_id, kind, amount, currency, occurred_at, merchant, '
        'category_code, category_id) ON TABLE barras.transaction_drafts TO barras_ingest'
]) WITH ORDINALITY AS step (rights, position)
WHERE to_regclass('barras.transaction_drafts') IS NOT NULL
ORDER BY position
\gexec

-- The job that fires the price alerts reads those that wait and marks each one that reached its price
-- (BAR-57 plan R9). It never changes what a person asked for, nor makes or deletes one: its role loses
-- everything and gets back that alone, in one transaction, so that a run while the job works takes
-- nothing from it. As above, a run before the migration that makes the table changes nothing.
SELECT rights
FROM unnest(ARRAY[
    'REVOKE ALL ON TABLE barras.price_alerts FROM barras_ingest',
    'GRANT SELECT, UPDATE (state, fired_at) ON TABLE barras.price_alerts TO barras_ingest'
]) WITH ORDINALITY AS step (rights, position)
WHERE to_regclass('barras.price_alerts') IS NOT NULL
ORDER BY position
\gexec

-- The hourly job reads again at RevenueCat whom it is time to, the purge moves the id of the person it
-- deletes into `billing_removals`, another job has RevenueCat delete whom that table names, and another
-- deletes the notices handled long ago (BAR-54 plan R5, R8, R11). None makes an id nor changes one,
-- nor reads what a notice was: the role loses everything and gets back those rights alone, in one
-- transaction, so that a run while a job works takes nothing from it. barras_api does nothing with
-- the ids of accounts deleted, so it loses that table. As above, a run before the migration that
-- makes the four tables changes nothing.
SELECT rights
FROM unnest(ARRAY[
    'REVOKE ALL ON TABLE barras.billing_customers, barras.subscriptions, '
        'barras.subscription_events, barras.billing_removals FROM barras_ingest',
    'REVOKE ALL ON TABLE barras.billing_removals FROM barras_api',
    'GRANT SELECT, UPDATE (read_at, next_read_at) ON TABLE barras.billing_customers '
        'TO barras_ingest',
    'GRANT SELECT, INSERT, DELETE ON TABLE barras.subscriptions TO barras_ingest',
    'GRANT SELECT (handled_at), DELETE ON TABLE barras.subscription_events TO barras_ingest',
    'GRANT SELECT, INSERT, DELETE ON TABLE barras.billing_removals TO barras_ingest'
]) WITH ORDINALITY AS step (rights, position)
WHERE to_regclass('barras.billing_removals') IS NOT NULL
ORDER BY position
\gexec

-- The jobs and `notify` write the ticket of each notification sent, and one job reads its receipt and
-- forgets it (BAR-57 plan R11): barras_ingest keeps those rights alone, and barras_api does nothing
-- with them. No job changes a ticket: Postgres asks for the right to change a column of whoever locks a
-- row, as the jobs do to pass over those that a purge holds. As above, a run before the migration that makes the table changes
-- nothing.
SELECT rights
FROM unnest(ARRAY[
    'REVOKE ALL ON TABLE barras.push_tickets FROM barras_api, barras_ingest',
    'GRANT SELECT, INSERT, DELETE, UPDATE (sent_at) ON TABLE barras.push_tickets TO barras_ingest'
]) WITH ORDINALITY AS step (rights, position)
WHERE to_regclass('barras.push_tickets') IS NOT NULL
ORDER BY position
\gexec

-- Only the migrations write the instrument catalog (BAR-33 plan) and the list of the official figures
-- (BAR-39 plan, task 2), so both roles lose the writes the default privileges gave them on those three
-- tables, and keep reading them. As above, a run before the
-- migrations that make the tables revokes nothing.
SELECT format('REVOKE INSERT, UPDATE, DELETE ON TABLE barras.%I FROM barras_api, barras_ingest', name)
FROM unnest(ARRAY['instruments', 'instrument_aliases', 'indicator_series']) AS name
WHERE to_regclass(format('barras.%I', name)) IS NOT NULL
\gexec

-- Only the feed and the jobs of barras-ingest write the quotes and the bars (BAR-34 plan S1), the
-- headlines with their tags (BAR-37 plan, task 3), the trends with their history (BAR-38 plan,
-- task 3), and the official figures' months and the banks' rates (BAR-39 plan, task 2), so barras_api loses its writes on them, and keeps reading them. As above, a run before
-- the migrations that make the tables revokes nothing.
SELECT format('REVOKE INSERT, UPDATE, DELETE ON TABLE barras.%I FROM barras_api', name)
FROM unnest(ARRAY['quotes_latest', 'market_bars', 'headlines', 'headline_instruments', 'trends',
                  'trend_history', 'indicator_observations', 'bank_rates']) AS name
WHERE to_regclass(format('barras.%I', name)) IS NOT NULL
\gexec

RESET ROLE;

COMMIT;
