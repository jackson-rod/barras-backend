-- The database's roles (BAR-12 spec §3.6), made by the roles task as the RDS master, which owns
-- the database `barras` until this script hands it to barras_owner. Running it again changes
-- nothing but the passwords, which it sets to those of the secret each time.
--
--   barras_owner   owns the database, and so the schemas and tables the migrations create; only
--                  the deploy's migrate task logs in as it
--   barras_api,    read and write the tables of those schemas through default privileges, and
--   barras_ingest  own nothing

\set ON_ERROR_STOP on
-- An error names no statement, and so no password.
\set VERBOSITY terse
\set SHOW_CONTEXT never

\getenv owner_password BARRAS_OWNER_PASSWORD
\getenv api_password BARRAS_API_PASSWORD
\getenv ingest_password BARRAS_INGEST_PASSWORD

-- A password the task was not given stops the script, by its variable's name, before it changes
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

-- The master may act as barras_owner when it says so, which handing over the database needs, and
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

RESET ROLE;

COMMIT;
