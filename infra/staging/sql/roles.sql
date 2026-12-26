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
--                  barras.categories, barras.transactions, barras.transfers,
--                  barras.investment_movements, barras.budgets, barras.goals,
--                  barras.goal_contributions and barras.record_claims, nor writes them, and of barras.transaction_drafts
--                  only what tells which drafts have waited too long, to erase them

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
-- categories people made, their transactions, their transfers, their investments' movements, their
-- budgets, their goals with the contributions to them or the claims of their records' ids, so its
-- role loses what the default privileges gave it on them (BAR-97 spec §3.11; BAR-32 spec §3.21; BAR-43 spec §3.15; BAR-114 plan;
-- BAR-116 plan; BAR-50 spec §3.10).
-- Its deletion of a person still reaches the eleven, since Postgres runs a cascade with the rights of
-- the table's owner. The tables come with the migrations, which the first run of this script precedes: it runs again after them
-- (infra/staging/deploy.sh), and a run before them revokes nothing.
SELECT format('REVOKE ALL ON TABLE barras.%I FROM barras_ingest', name)
FROM unnest(ARRAY[
    'refresh_tokens', 'passkeys', 'favorites', 'categories', 'transactions', 'transfers',
    'investment_movements', 'budgets', 'goals', 'goal_contributions', 'record_claims'
]) AS name
WHERE to_regclass(format('barras.%I', name)) IS NOT NULL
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
