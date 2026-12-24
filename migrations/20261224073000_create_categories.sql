-- The categories a person makes, beside the ones everyone has, which are fixed codes with no table
-- (BAR-43 spec §3.4, §3.15; ADR-0042). Every time is the one the use case's clock gave, never the
-- database's `now()`.

CREATE TABLE barras.categories (
    -- UUID v7, as every id is (ADR-0008).
    id uuid PRIMARY KEY,
    -- Categories mean nothing without their person: whichever way a user is deleted, they go too.
    user_id uuid NOT NULL REFERENCES barras.users (id) ON DELETE CASCADE,
    -- The codes of `TransactionKind`, as a CHECK rather than an enum type, for the reason
    -- `user_settings.language` gives. A category keeps the one it was created with.
    kind text NOT NULL CHECK (kind IN ('income', 'expense')),
    -- The whole rule of `Name::parse`, as `accounts.name` writes and explains it, so that a write
    -- that skips the domain cannot store a name that its person's list would then fail to read.
    name text NOT NULL
        CHECK (
            char_length(name) BETWEEN 1 AND 64
            AND name !~ '[\x01-\x1F\x7F-\x9F]'
            AND name !~ '[\u2028-\u202E\u2066-\u2069]'
            AND name !~ '^[ \u00A0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000]'
            AND name !~ '[ \u00A0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000]$'
        ),
    archived_at timestamptz NULL,
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    -- `id` is unique alone. A foreign key can only name columns that are unique together, and what
    -- names a category names its person at once, so that the database itself refuses another
    -- person's category (BAR-44 plan R12).
    CONSTRAINT categories_id_user_id_key UNIQUE (id, user_id)
);

-- Two active categories of a person and a kind never share a name, in any case. Partial, since an
-- archived one frees its name. The repository reads a refusal of this index, by its name, as
-- `CATEGORY_NAME_TAKEN`. The collation is Postgres's own, which folds by Unicode's full mapping,
-- as Rust's `to_lowercase` does, on every machine alike: the database's default would follow the
-- locale the server was made with, and some of those leave `É` as it is.
CREATE UNIQUE INDEX categories_active_name_key
    ON barras.categories (user_id, kind, lower(name COLLATE pg_catalog.pg_unicode_fast))
    WHERE archived_at IS NULL;

-- Serves the list, archived ones included, oldest first and then by id, and the cascade that
-- deletes a person's rows, which cannot use a partial index.
CREATE INDEX categories_user_id_created_at_idx
    ON barras.categories (user_id, created_at, id);

COMMENT ON TABLE barras.categories IS
    'The categories a person made for their income and expenses, at most 30 active, archived ones included; those everyone has are codes of the application.';
COMMENT ON COLUMN barras.categories.kind IS
    'Whether it is a category of income or of expenses, a code of TransactionKind; never changed.';
COMMENT ON COLUMN barras.categories.name IS
    'The name the person gives the category: personal data, never logged.';
COMMENT ON COLUMN barras.categories.archived_at IS
    'When the person archived the category; null while it is active. An archived category takes no new transaction and frees its name.';
