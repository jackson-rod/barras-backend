-- The deletions people ask for, and the proof of consent kept from each account deleted (BAR-97
-- spec §3.12, §3.21).

-- Each deletion of an account: pending until the job deletes the account, then completed. Cancelling
-- deletes the pending row; a completed one stays, as the proof that the account was deleted.
CREATE TABLE barras.account_deletions (
    -- UUID v7, as every id is (ADR-0008).
    id uuid PRIMARY KEY,
    -- No foreign key: the row outlives the user it names, whom the job deletes.
    user_id uuid NOT NULL,
    -- The HMAC-SHA256 of the address under the retention key, which finds the deletions of an
    -- address once the account, and so the address, is gone (BAR-112 plan S9).
    address_digest bytea NOT NULL CHECK (octet_length(address_digest) = 32),
    requested_at timestamptz NOT NULL,
    due_at timestamptz NOT NULL,
    -- When the job's warning left, null until it does; a later request keeps it only when it is not
    -- due earlier (`deletion::request`).
    warned_at timestamptz,
    -- When the job deleted the account, null while the deletion is pending.
    completed_at timestamptz
);

-- One pending deletion per user: a second request replaces the first. The completed ones are not
-- counted, so a user id may appear in any number of them.
CREATE UNIQUE INDEX account_deletions_pending_user_id_idx ON barras.account_deletions (user_id)
    WHERE completed_at IS NULL;

-- The job's keyset pages: the pending deletions not yet warned, the oldest request first, and the
-- pending deletions by the time they are due. Partial, so that the completed rows, which only grow,
-- never weigh on them.
CREATE INDEX account_deletions_unwarned_idx ON barras.account_deletions (requested_at, user_id)
    WHERE completed_at IS NULL AND warned_at IS NULL;
CREATE INDEX account_deletions_due_idx ON barras.account_deletions (due_at, user_id)
    WHERE completed_at IS NULL;

-- The command that answers a request for an address's records reads its deletions by the digest.
-- Not unique: one address may have been deleted more than once (BAR-112 plan R3).
CREATE INDEX account_deletions_address_digest_idx ON barras.account_deletions (address_digest);

-- The versions of the consent that a deleted account accepted, kept apart from `user_consents`,
-- which goes with the user. Keyed as `user_consents` is; BAR-60 sets for how long they stay.
CREATE TABLE barras.retained_consents (
    -- No foreign key: the user is gone. The completed deletion of this id holds the address's
    -- digest.
    user_id uuid NOT NULL,
    -- The versions are never deleted, so this key outlives the user too.
    consent_version_id uuid NOT NULL REFERENCES barras.consent_versions (id),
    accepted_at timestamptz NOT NULL,
    PRIMARY KEY (user_id, consent_version_id)
);
