-- The money a person moves between two of their accounts (ADR-0055; BAR-114 plan R2 to R4). It is a
-- row of its own table, never a transaction, so that no month, category or budget counts it. Every
-- time is the one the use case's clock gave, never the database's `now()`.

CREATE TABLE barras.transfers (
    -- UUID v7, as every id is (ADR-0008).
    id uuid PRIMARY KEY,
    -- Both accounts' person, kept beside them for the reason `transactions.user_id` gives.
    user_id uuid NOT NULL,
    from_account_id uuid NOT NULL,
    to_account_id uuid NOT NULL,
    -- Money, at two places, each in its account's currency, which never changes: the rule of
    -- `Amount::new`. The upper bounds refuse `NaN` too, which Postgres holds greater than any
    -- number. That the two are equal within one currency is the module's rule, `ledger::converted`:
    -- the currencies are the accounts', and no CHECK reads another table.
    sent numeric(20, 2) NOT NULL CHECK (sent > 0 AND sent < 1e18),
    received numeric(20, 2) NOT NULL CHECK (received > 0 AND received < 1e18),
    -- The bounds of `transactions.occurred_at`, for the same reason.
    occurred_at timestamptz NOT NULL
        CHECK (
            occurred_at >= '1900-01-01 00:00:00-05' AND occurred_at < '10000-01-01 00:00:00+00'
        ),
    -- The whole rule of `Note::parse`, as `transactions.note` holds it.
    note text NULL
        CHECK (
            char_length(note) BETWEEN 1 AND 200
            AND note !~ '[\x01-\x1F\x7F-\x9F]'
            AND note !~ '[\u2028-\u202E\u2066-\u2069]'
            AND note !~ '^[ \u00A0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000]'
            AND note !~ '[ \u00A0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000]$'
        ),
    -- A transfer is never edited, so it has no `updated_at`.
    created_at timestamptz NOT NULL,
    -- The rule of `TransferAccounts::new`. Named, since it spans two columns.
    CONSTRAINT transfers_two_accounts_check CHECK (from_account_id <> to_account_id),
    -- The keys are the pairs, so that no transfer reaches another person's account. A person's
    -- transfers go with their accounts, and no reference of `user_id` to `barras.users` is needed,
    -- for the reason `transactions` gives.
    CONSTRAINT transfers_from_account_fkey FOREIGN KEY (from_account_id, user_id)
        REFERENCES barras.accounts (id, user_id) ON DELETE CASCADE,
    CONSTRAINT transfers_to_account_fkey FOREIGN KEY (to_account_id, user_id)
        REFERENCES barras.accounts (id, user_id) ON DELETE CASCADE
);

-- Serves the list, newest first and then by id, and the count of the limit.
CREATE INDEX transfers_user_id_occurred_at_idx
    ON barras.transfers (user_id, occurred_at DESC, id DESC);

-- The cascades that delete a person's accounts, one row at a time, from either side.
CREATE INDEX transfers_from_account_id_user_id_idx ON barras.transfers (from_account_id, user_id);
CREATE INDEX transfers_to_account_id_user_id_idx ON barras.transfers (to_account_id, user_id);

COMMENT ON TABLE barras.transfers IS
    'The money a person moved between two of their accounts: neither income nor expense.';
COMMENT ON COLUMN barras.transfers.from_account_id IS
    'The account the money left.';
COMMENT ON COLUMN barras.transfers.to_account_id IS
    'The account the money reached.';
COMMENT ON COLUMN barras.transfers.sent IS
    'What left, over 0, in the currency of its account: personal data, never logged.';
COMMENT ON COLUMN barras.transfers.received IS
    'What arrived, over 0, in the currency of its account: what the person wrote between two currencies, what was sent within one. Personal data, never logged.';
COMMENT ON COLUMN barras.transfers.occurred_at IS
    'When it happened, as the person says.';
COMMENT ON COLUMN barras.transfers.note IS
    'What the person wrote about it: personal data, never logged.';
