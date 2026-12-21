-- A person's rows go with their user (BAR-97 spec §3.21; BAR-112 plan S14): deleting the row of
-- `barras.users` takes every row that a foreign key ties to it, walked to the end, so the job that
-- deletes an account deletes one row and the cascade the rest. `int_cascade` reads the catalog and
-- fails on a foreign key into that path which does not cascade, or which no index serves.

-- Postgres cannot change a foreign key's action in place: each is dropped and made again under its
-- name, in this one transaction, so no moment holds the table without it.
ALTER TABLE barras.user_identities
    DROP CONSTRAINT user_identities_user_id_fkey,
    ADD CONSTRAINT user_identities_user_id_fkey
        FOREIGN KEY (user_id) REFERENCES barras.users (id) ON DELETE CASCADE;
ALTER TABLE barras.sessions
    DROP CONSTRAINT sessions_user_id_fkey,
    ADD CONSTRAINT sessions_user_id_fkey
        FOREIGN KEY (user_id) REFERENCES barras.users (id) ON DELETE CASCADE;
ALTER TABLE barras.refresh_tokens
    DROP CONSTRAINT refresh_tokens_session_id_fkey,
    ADD CONSTRAINT refresh_tokens_session_id_fkey
        FOREIGN KEY (session_id) REFERENCES barras.sessions (id) ON DELETE CASCADE;
ALTER TABLE barras.user_consents
    DROP CONSTRAINT user_consents_user_id_fkey,
    ADD CONSTRAINT user_consents_user_id_fkey
        FOREIGN KEY (user_id) REFERENCES barras.users (id) ON DELETE CASCADE;
ALTER TABLE barras.passkeys
    DROP CONSTRAINT passkeys_user_id_fkey,
    ADD CONSTRAINT passkeys_user_id_fkey
        FOREIGN KEY (user_id) REFERENCES barras.users (id) ON DELETE CASCADE;

-- `refresh_tokens.replaced_by` keeps NO ACTION: a chain's tokens go with their session together,
-- and the check of NO ACTION runs at the statement's end, when the whole chain is gone.

-- The indexes by which the cascade, and the check of `replaced_by`, find a person's rows rather than
-- scanning each table. Without a predicate: the partial indexes of the active accounts and
-- investments leave the archived ones out. Plain, not CONCURRENTLY, inside this migration's
-- transaction: no production database exists yet, and staging's tables are small.
CREATE INDEX user_identities_user_id_idx ON barras.user_identities (user_id);
CREATE INDEX refresh_tokens_replaced_by_idx ON barras.refresh_tokens (replaced_by);
CREATE INDEX accounts_user_id_idx ON barras.accounts (user_id);
CREATE INDEX investments_user_id_idx ON barras.investments (user_id);
