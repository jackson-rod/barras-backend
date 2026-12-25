-- The transactions Barras read and their person has not confirmed, from a receipt, a statement or a
-- wallet (BAR-43 spec §3.9, §3.15; BAR-49 plan R4). A draft counts nowhere: no balance, month or
-- budget reads this table. Every time is the one the use case's clock gave.
CREATE TABLE barras.transaction_drafts (
    -- UUID v7, as every id is (ADR-0008).
    id uuid PRIMARY KEY,
    -- A row outlives what its draft held, for its fingerprint, and goes with its person.
    user_id uuid NOT NULL REFERENCES barras.users (id) ON DELETE CASCADE,
    -- The codes of `DraftSource` and of `DraftState`, as CHECKs rather than enum types, for the
    -- reason `user_settings.language` gives.
    source text NOT NULL CHECK (source IN ('receipt', 'statement', 'wallet')),
    state text NOT NULL
        CHECK (state IN ('ready', 'unreadable', 'confirmed', 'discarded', 'expired')),
    -- The HMAC-SHA256 of what the draft came from, under a key of its own: it finds the same receipt
    -- sent again.
    fingerprint bytea NOT NULL CHECK (octet_length(fingerprint) = 32),
    -- The account the person picked before the reading, if they did.
    account_id uuid NULL,
    -- What was read, each part null when it was not. The rules of the columns of the same names in
    -- `transactions`, and the merchant's those of `accounts.name`.
    kind text NULL CHECK (kind IN ('income', 'expense')),
    amount numeric(20, 2) NULL CHECK (amount > 0 AND amount < 1e18),
    -- Its shape alone, since a receipt may be in a currency no account may have.
    currency text NULL CHECK (currency ~ '^[A-Z]{3}$'),
    occurred_at timestamptz NULL
        CHECK (
            occurred_at >= '1900-01-01 00:00:00-05' AND occurred_at < '10000-01-01 00:00:00+00'
        ),
    merchant text NULL
        CHECK (
            char_length(merchant) BETWEEN 1 AND 64
            AND merchant !~ '[\x01-\x1F\x7F-\x9F]'
            AND merchant !~ '[\u2028-\u202E\u2066-\u2069]'
            AND merchant !~ '^[ \u00A0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000]'
            AND merchant !~ '[ \u00A0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000]$'
        ),
    -- The category proposed, one everyone has or one the person made.
    category_code text NULL,
    category_id uuid NULL,
    -- The transaction a confirmed draft became. Null again once that one is deleted, which is what
    -- lets the same receipt be read again, so it is no cascade: the fingerprint stays.
    transaction_id uuid NULL REFERENCES barras.transactions (id) ON DELETE SET NULL,
    -- When it was confirmed, discarded or expired.
    closed_at timestamptz NULL,
    -- When what it holds was read: a row read again starts anew, its 30 days too.
    created_at timestamptz NOT NULL,
    -- The same text sent twice, and twice at once, is one draft. Led by the person, it serves the
    -- cascade that deletes them and the count of all they have.
    CONSTRAINT transaction_drafts_user_id_fingerprint_key UNIQUE (user_id, fingerprint),
    -- Each of these spans columns, so it is named, for a test to tell them from the columns' own.
    -- What was read is personal data: whichever way a draft stops waiting, none of it stays.
    CONSTRAINT transaction_drafts_only_ready_holds_check
        CHECK (
            state = 'ready'
            OR num_nonnulls(account_id, kind, amount, currency, occurred_at, merchant,
                            category_code, category_id) = 0
        ),
    CONSTRAINT transaction_drafts_only_confirmed_became_check
        CHECK (state = 'confirmed' OR transaction_id IS NULL),
    CONSTRAINT transaction_drafts_closed_check
        CHECK ((closed_at IS NULL) = (state IN ('ready', 'unreadable'))),
    CONSTRAINT transaction_drafts_one_category_check
        CHECK (num_nonnulls(category_code, category_id) <= 1),
    -- `coalesce`, since a CHECK passes on null: a category says its kind, so that one is there too.
    CONSTRAINT transaction_drafts_category_fits_kind_check
        CHECK (
            coalesce(
                CASE
                    WHEN category_id IS NOT NULL THEN kind IS NOT NULL
                    WHEN category_code IS NULL THEN true
                    WHEN kind = 'income' THEN
                        category_code IN ('salary', 'freelance', 'sales', 'gift', 'other')
                    WHEN kind = 'expense' THEN
                        category_code IN (
                            'housing', 'utilities', 'groceries', 'dining', 'transport',
                            'internet_and_phone', 'health', 'education', 'leisure', 'debt',
                            'subscriptions', 'insurance', 'other'
                        )
                END,
                false
            )
        ),
    -- The keys are the pairs, as those of `transactions` are, so that no draft names another
    -- person's account or category.
    FOREIGN KEY (account_id, user_id)
        REFERENCES barras.accounts (id, user_id) ON DELETE CASCADE,
    FOREIGN KEY (category_id, user_id)
        REFERENCES barras.categories (id, user_id) ON DELETE CASCADE
);

-- The person's list, newest first and then by id, and the count of those that wait for them:
-- partial, so that it holds none of the closed ones, which may be a hundred thousand.
CREATE INDEX transaction_drafts_user_id_created_at_idx
    ON barras.transaction_drafts (user_id, created_at DESC, id DESC) WHERE state = 'ready';

-- The daily job, which looks for everyone's old ones.
CREATE INDEX transaction_drafts_created_at_idx
    ON barras.transaction_drafts (created_at) WHERE state = 'ready';

-- What the deletion of an account, of a category or of a transaction looks for, each partial, since
-- most rows name none.
CREATE INDEX transaction_drafts_account_id_idx
    ON barras.transaction_drafts (account_id) WHERE account_id IS NOT NULL;
CREATE INDEX transaction_drafts_category_id_idx
    ON barras.transaction_drafts (category_id) WHERE category_id IS NOT NULL;
CREATE INDEX transaction_drafts_transaction_id_idx
    ON barras.transaction_drafts (transaction_id) WHERE transaction_id IS NOT NULL;

COMMENT ON TABLE barras.transaction_drafts IS
    'What was read from a receipt, a statement or a wallet and its person has not confirmed as a transaction; once closed, only the fingerprint of its source stays, until the person goes.';
COMMENT ON COLUMN barras.transaction_drafts.fingerprint IS
    'The HMAC-SHA256, under API_DRAFT_KEY, of the person, the source and what it said, by which the same source is told: personal data, never logged.';
COMMENT ON COLUMN barras.transaction_drafts.merchant IS
    'Who was paid, as read: personal data, never logged; null once the draft is closed.';
COMMENT ON COLUMN barras.transaction_drafts.transaction_id IS
    'The transaction a confirmed draft became; null while that one is not there.';
COMMENT ON COLUMN barras.transaction_drafts.closed_at IS
    'When the draft was confirmed, discarded or expired; null while it is ready or unreadable.';
