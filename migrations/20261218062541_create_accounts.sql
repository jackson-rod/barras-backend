-- The accounts where a person keeps money they do not invest, one row per account, archived ones
-- included (BAR-22 spec §3.20; BAR-23 plan S5). Every time is the one the use case's clock gave,
-- never the database's `now()`.

CREATE TABLE barras.accounts (
    -- UUID v7, as every id is (ADR-0008).
    id uuid PRIMARY KEY,
    -- Accounts mean nothing without their person: whichever way a user is deleted, their accounts
    -- go with them, and never block the deletion.
    user_id uuid NOT NULL REFERENCES barras.users (id) ON DELETE CASCADE,
    -- The whole rule of `AccountName::parse`, the rule of `PersonName::parse` at another length
    -- (BAR-23 plan R3), so that a write that skips the domain cannot store a name that every list
    -- of its person's accounts would then fail to read: 1 to 64 characters, counted as the domain
    -- counts them; no control character (Unicode's Cc, `char::is_control`); no line or paragraph
    -- separator, U+2028 and U+2029, which `is_control` misses, and no bidirectional embedding,
    -- override or isolate, U+202A to U+202E and U+2066 to U+2069, which would show the name
    -- reordered on another screen, while the zero-width joiner and non-joiner stay; and no white
    -- space at either end, the set `str::trim` removes less the controls, so a name of spaces
    -- alone is refused too.
    name text NOT NULL
        CHECK (
            char_length(name) BETWEEN 1 AND 64
            AND name !~ '[\x01-\x1F\x7F-\x9F]'
            AND name !~ '[\u2028-\u202E\u2066-\u2069]'
            AND name !~ '^[ \u00A0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000]'
            AND name !~ '[ \u00A0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000]$'
        ),
    -- The codes of `AccountKind` (ADR-0042), as a CHECK rather than an enum type, for the reason
    -- `user_settings.language` gives. A code Barras stops offering stays, so that a row that holds
    -- it reads.
    kind text NOT NULL CHECK (kind IN ('bank', 'exchange', 'broker', 'cash')),
    -- The codes of the kernel's `Institution`, those of `financial_profiles.institutions`, for the
    -- same reason.
    institution text NULL
        CHECK (
            institution IN (
                'bancolombia', 'davivienda', 'banco_de_bogota', 'bbva', 'scotiabank_colpatria',
                'nu', 'nequi', 'daviplata', 'lulo_bank', 'rappipay', 'binance', 'bitso', 'buda',
                'trii', 'other'
            )
        ),
    -- Only a currency of the list. An account keeps the one it was created with.
    currency text NOT NULL REFERENCES barras.currencies (code),
    -- An amount of 0 or more at two places, the rule of `Balance::new` (ADR-0008).
    balance numeric(20, 2) NOT NULL CHECK (balance >= 0),
    archived_at timestamptz NULL,
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    -- Cash names no institution and every other kind names one, the rule of `AccountKind::fits`.
    -- Named, since it spans two columns, so that a test can tell it from the institution's own
    -- CHECK.
    CONSTRAINT accounts_institution_fits_kind_check
        CHECK ((kind = 'cash') = (institution IS NULL))
);

-- The list reads a person's active accounts oldest first, then by id, and a create counts them
-- under the person's lock: both read this index alone, which an account leaves once archived, so
-- that the archived ones a person piles up never slow either.
CREATE INDEX accounts_user_id_active_idx ON barras.accounts (user_id, created_at, id)
    WHERE archived_at IS NULL;

COMMENT ON TABLE barras.accounts IS
    'Where a person keeps money they do not invest: one row per account, archived ones included.';
COMMENT ON COLUMN barras.accounts.name IS
    'The name the person gives the account.';
COMMENT ON COLUMN barras.accounts.institution IS
    'The bank, exchange or broker that holds the account, a code of Institution; null for cash alone.';
COMMENT ON COLUMN barras.accounts.balance IS
    'The money the account holds, as the person last set it, in its currency; never below 0.';
COMMENT ON COLUMN barras.accounts.archived_at IS
    'When the person archived the account; null while it is active. An archived account is never listed or counted.';
