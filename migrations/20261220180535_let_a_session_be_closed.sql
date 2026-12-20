-- The two reasons a session may now be revoked for besides a sign-out and a reuse (BAR-97 spec
-- §3.6, §3.21): `closed`, by its person from a live session, and `account_deletion`, by a
-- deletion, which BAR-112 writes.

ALTER TABLE barras.sessions
    -- The name Postgres gave the column's CHECK, which the migration that made it left unnamed.
    DROP CONSTRAINT sessions_revoked_reason_check,
    -- Named, so that the next reason drops it by a name this file states.
    ADD CONSTRAINT sessions_revoked_reason_check CHECK (
        revoked_reason IN ('sign_out', 'reuse', 'closed', 'account_deletion')
    );

COMMENT ON COLUMN barras.sessions.revoked_reason IS
    'sign_out; reuse, a replaced refresh token presented again; closed, by its person from a live session; account_deletion. Null while not revoked.';
