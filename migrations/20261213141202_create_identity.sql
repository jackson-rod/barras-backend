-- Identity's tables (BAR-14 spec §3.13): the accounts, how each signs in, its sessions and their
-- refresh tokens, and the consent each accepted. The email codes live in Valkey, not here.

-- The roles a user can hold, by their stable code (`Role::code`). BAR-17 grants them permissions.
CREATE TABLE barras.roles (
    name text PRIMARY KEY
);

-- Reference data every environment needs, so a migration writes it, never a seed (ADR-0030).
INSERT INTO barras.roles (name) VALUES ('trader');

CREATE TABLE barras.users (
    -- UUID v7, as every id is (ADR-0008).
    id uuid PRIMARY KEY,
    -- The canonical address, which identifies the account: one account per address.
    email text NOT NULL UNIQUE
        -- The domain keeps an address visible ASCII, lower case and at most 254 characters
        -- (`EmailAddress::parse`); the table refuses a write that skips it, since a second
        -- spelling of one address would make a second account.
        CHECK (email ~ '^[!-~]{1,254}$' AND email = lower(email)),
    role text NOT NULL REFERENCES barras.roles (name),
    created_at timestamptz NOT NULL
);

-- How a user signs in: each provider's subject names one user, and a user may have several.
CREATE TABLE barras.user_identities (
    -- A CHECK rather than an enum type: a value of an enum type can never be dropped, while a
    -- CHECK is replaced in one migration.
    provider text NOT NULL CHECK (provider IN ('email', 'apple', 'google')),
    -- The provider's id of the person. An email identity's is its canonical address.
    subject text NOT NULL,
    user_id uuid NOT NULL REFERENCES barras.users (id),
    -- The address the provider gave when the identity was made.
    email text NOT NULL,
    created_at timestamptz NOT NULL,
    PRIMARY KEY (provider, subject),
    -- An email identity's subject and address are one value, so that they cannot disagree.
    CHECK (provider <> 'email' OR subject = email)
);

-- One sign-in on one device. It ends 30 days after its last use or 90 after its start, which
-- the domain decides from these times (`Session::ended`); a revoked one ends at once.
CREATE TABLE barras.sessions (
    id uuid PRIMARY KEY,
    user_id uuid NOT NULL REFERENCES barras.users (id),
    created_at timestamptz NOT NULL,
    -- Its start, then its latest refresh.
    last_used_at timestamptz NOT NULL,
    revoked_at timestamptz,
    -- `sign_out`, or `reuse` when a replaced refresh token was presented again.
    revoked_reason text CHECK (revoked_reason IN ('sign_out', 'reuse')),
    -- A revocation records both its time and its reason, or neither.
    CHECK ((revoked_at IS NULL) = (revoked_reason IS NULL))
);

CREATE INDEX sessions_user_id_idx ON barras.sessions (user_id);

-- Each refresh token a session was given, kept by its SHA-256 alone: the table cannot hand a
-- token back. A token's row says what `rotation::decide` reads (BAR-15 plan, R20):
--   - live: `replaced_at` null;
--   - replaced by a rotation: `replaced_at` and `replaced_by`, its successor;
--   - retired unused, when its predecessor rotated once more within the grace: `replaced_at`
--     alone.
CREATE TABLE barras.refresh_tokens (
    sha256 bytea PRIMARY KEY CHECK (octet_length(sha256) = 32),
    session_id uuid NOT NULL REFERENCES barras.sessions (id),
    created_at timestamptz NOT NULL,
    replaced_at timestamptz,
    replaced_by bytea REFERENCES barras.refresh_tokens (sha256),
    -- A successor is named only by a replacement, which has its time.
    CHECK (replaced_by IS NULL OR replaced_at IS NOT NULL)
);

CREATE INDEX refresh_tokens_session_id_idx ON barras.refresh_tokens (session_id);

-- Each published version of a consent's text (BAR-14 spec §3.1). A migration publishes each
-- one, and the one published last is the one a person must accept.
CREATE TABLE barras.consent_versions (
    id uuid PRIMARY KEY,
    kind text NOT NULL CHECK (kind IN ('data_processing')),
    -- The version's name, as `ConsentVersion::parse` allows it.
    name text NOT NULL CHECK (name ~ '^[a-z0-9.-]{1,32}$'),
    text text NOT NULL,
    -- The SHA-256 of the text's UTF-8 bytes: it pins the exact text that each acceptance of the
    -- version agreed to. The CHECK recomputes it, so that no migration can publish a hash of
    -- another text, and no later change can alter the text alone. `convert_to` is
    -- marked stable rather than immutable only because it reads the database's encoding, which
    -- never changes for a database; for that reason the hash cannot be a generated column.
    text_sha256 bytea NOT NULL CHECK (text_sha256 = sha256(convert_to(text, 'UTF8'))),
    published_at timestamptz NOT NULL,
    UNIQUE (kind, name),
    -- No two versions of a kind share their time, so that one alone is the latest.
    UNIQUE (kind, published_at)
);

-- Each acceptance of a version by a user. Only the latest version is ever offered, so a user
-- accepts each at most once.
CREATE TABLE barras.user_consents (
    user_id uuid NOT NULL REFERENCES barras.users (id),
    consent_version_id uuid NOT NULL REFERENCES barras.consent_versions (id),
    accepted_at timestamptz NOT NULL,
    PRIMARY KEY (user_id, consent_version_id)
);
