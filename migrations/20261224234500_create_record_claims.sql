-- The ids the app gives the records it makes, so that each is made once however many times its
-- request arrives (BAR-43 spec §3.16; ADR-0056). A claim is written in the transaction that makes
-- its record. A record made before this table has none, nor has a seed's.
CREATE TABLE barras.record_claims (
    -- The record's own id, a UUID v7 the app made (ADR-0008). The key is what puts two tries at
    -- once in order: the second waits for the first, then finds its claim.
    id uuid PRIMARY KEY,
    -- A claim means nothing without its person: whichever way a user is deleted, it goes too.
    user_id uuid NOT NULL REFERENCES barras.users (id) ON DELETE CASCADE,
    -- The codes of `RecordKind`, as a CHECK rather than an enum type, for the reason
    -- `user_settings.language` gives. The digest covers it; the column tells a deletion that the
    -- claim is of the record it deletes.
    kind text NOT NULL
        CHECK (kind IN ('transaction', 'transfer', 'movement', 'account', 'investment')),
    -- The SHA-256 of what the app sent. Of a deleted record nothing is kept.
    digest bytea NULL CHECK (octet_length(digest) = 32),
    deleted_at timestamptz NULL,
    -- Named, since it spans two columns.
    CONSTRAINT record_claims_kept_or_deleted_check CHECK (num_nonnulls(digest, deleted_at) = 1)
);

-- The cascade that deletes a person. The partial index below holds a few rows alone, so it cannot
-- serve it.
CREATE INDEX record_claims_user_id_idx ON barras.record_claims (user_id);

-- The clearing of a person's claims whose ids are too old to be sent again, and the count of the
-- others, which bounds how many a person deletes: partial, so that it reads the deleted ones alone, never the hundreds of thousands kept.
CREATE INDEX record_claims_user_id_deleted_at_idx ON barras.record_claims (user_id, deleted_at)
    WHERE deleted_at IS NOT NULL;

COMMENT ON TABLE barras.record_claims IS
    'The id the app gave each record it made, so that a request sent twice records once; a deleted record keeps its own, with nothing of its content, for 91 days at least, and until a later record or deletion of the person clears it.';
COMMENT ON COLUMN barras.record_claims.kind IS
    'What was made: a transaction, a transfer, a movement of an investment, an account or an investment.';
COMMENT ON COLUMN barras.record_claims.digest IS
    'The SHA-256 of what the app sent, by which a repeat is told from another record under the same id: personal data, never logged; null once the record is deleted.';
COMMENT ON COLUMN barras.record_claims.deleted_at IS
    'When the person deleted the record; null while it is kept.';
