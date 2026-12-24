-- A person's income and expenses (BAR-43 spec §3.2, §3.15; ADR-0054). Every time is the one the use
-- case's clock gave, never the database's `now()`.

CREATE TABLE barras.transactions (
    -- UUID v7, as every id is (ADR-0008).
    id uuid PRIMARY KEY,
    -- Its account's person, and its category's, kept beside both so that a person's list, month and
    -- Home read one index, and so that the references below hold all three to one person.
    user_id uuid NOT NULL,
    account_id uuid NOT NULL,
    -- The codes of `TransactionKind`, as a CHECK rather than an enum type, for the reason
    -- `user_settings.language` gives.
    kind text NOT NULL CHECK (kind IN ('income', 'expense')),
    -- Money, at two places and in the account's currency, which never changes: the rule of
    -- `Amount::new`. The upper bound refuses `NaN` too, which Postgres holds greater than any number.
    amount numeric(20, 2) NOT NULL CHECK (amount > 0 AND amount < 1e18),
    -- A category everyone has, a code of the catalog of its kind (ADR-0042), or one the person
    -- made. That one's kind is the transaction's too, which the repository holds, its row locked.
    category_code text NULL,
    category_id uuid NULL,
    -- When it happened, as the person says: the bounds of `investment_movements.occurred_at`, for
    -- the reason given there.
    occurred_at timestamptz NOT NULL
        CHECK (
            occurred_at >= '1900-01-01 00:00:00-05' AND occurred_at < '10000-01-01 00:00:00+00'
        ),
    -- The whole rule of `Note::parse`, which is that of `accounts.name` at another length, so that
    -- a write that skips the domain cannot store a note that its person's list would then fail to
    -- read.
    note text NULL
        CHECK (
            char_length(note) BETWEEN 1 AND 200
            AND note !~ '[\x01-\x1F\x7F-\x9F]'
            AND note !~ '[\u2028-\u202E\u2066-\u2069]'
            AND note !~ '^[ \u00A0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000]'
            AND note !~ '[ \u00A0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000]$'
        ),
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    -- Both span columns, so they are named, for a test to tell them from the columns' own CHECKs.
    CONSTRAINT transactions_one_category_check
        CHECK (num_nonnulls(category_code, category_id) = 1),
    CONSTRAINT transactions_category_code_fits_kind_check
        CHECK (
            category_code IS NULL
            OR (
                kind = 'income'
                AND category_code IN ('salary', 'freelance', 'sales', 'gift', 'other')
            )
            OR (
                kind = 'expense'
                AND category_code IN (
                    'housing', 'utilities', 'groceries', 'dining', 'transport',
                    'internet_and_phone', 'health', 'education', 'leisure', 'debt',
                    'subscriptions', 'insurance', 'other'
                )
            )
        ),
    -- The keys are the pairs, so that no transaction is in another person's account or category
    -- (BAR-44 plan R12). A person's transactions go with their accounts. A reference of `user_id`
    -- to `barras.users` would add nothing, the account's holding the person already, but a check on
    -- every insert, which locks the person: after the account's row, in a write that did not hold
    -- the person first as the repository does, the other way round than the purge.
    FOREIGN KEY (account_id, user_id)
        REFERENCES barras.accounts (id, user_id) ON DELETE CASCADE,
    FOREIGN KEY (category_id, user_id)
        REFERENCES barras.categories (id, user_id) ON DELETE CASCADE
);

-- Serves the list, newest first and then by id, a month of it and Home.
CREATE INDEX transactions_user_id_occurred_at_idx
    ON barras.transactions (user_id, occurred_at DESC, id DESC);

-- The cascades that delete a person's accounts and categories, one row of theirs at a time: by the
-- index above, each would read every transaction of the person.
CREATE INDEX transactions_account_id_user_id_idx ON barras.transactions (account_id, user_id);
-- Partial, since most transactions are in a category everyone has. The cascade looks for a
-- category's id, which is never null, so the predicate leaves out nothing it needs.
CREATE INDEX transactions_category_id_user_id_idx ON barras.transactions (category_id, user_id)
    WHERE category_id IS NOT NULL;

COMMENT ON TABLE barras.transactions IS
    'The money that came into a person''s accounts or went out of them; an account''s balance is its opening balance plus its income less its expenses.';
COMMENT ON COLUMN barras.transactions.kind IS
    'Whether it adds to its account or takes from it, a code of TransactionKind.';
COMMENT ON COLUMN barras.transactions.amount IS
    'How much, over 0, in the currency of its account: personal data, never logged.';
COMMENT ON COLUMN barras.transactions.category_code IS
    'A category everyone has, a code of the catalog of its kind; null when it is in one the person made.';
COMMENT ON COLUMN barras.transactions.category_id IS
    'A category the person made; null when it is in one everyone has.';
COMMENT ON COLUMN barras.transactions.occurred_at IS
    'When it happened, as the person says.';
COMMENT ON COLUMN barras.transactions.note IS
    'What the person wrote about it: personal data, never logged.';
