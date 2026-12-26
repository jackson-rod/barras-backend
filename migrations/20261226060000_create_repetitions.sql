-- What a person asked to repeat every month, an income or an expense (BAR-43 spec §3.15, §3.17;
-- ADR-0059). Every time is the one the use case's clock gave, never the database's `now()`.

CREATE TABLE barras.repetitions (
    -- UUID v7, as every id is (ADR-0008). The server makes it, never the app, so it takes no claim.
    id uuid PRIMARY KEY,
    -- Its account's person, and its category's, kept beside both as `transactions.user_id` is.
    user_id uuid NOT NULL,
    account_id uuid NOT NULL,
    -- What each transaction it records says: the rules of the columns of the same names in
    -- `transactions`, whose reasons stand there.
    kind text NOT NULL CHECK (kind IN ('income', 'expense')),
    amount numeric(20, 2) NOT NULL CHECK (amount > 0 AND amount < 1e18),
    category_code text NULL,
    category_id uuid NULL,
    note text NULL
        CHECK (
            char_length(note) BETWEEN 1 AND 200
            AND note !~ '[\x01-\x1F\x7F-\x9F]'
            AND note !~ '[\u2028-\u202E\u2066-\u2069]'
            AND note !~ '^[ \u00A0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000]'
            AND note !~ '[ \u00A0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000]$'
        ),
    -- The day as the person chose it, kept beside `next_on`, since a month that lacks it takes its
    -- last one: one of the 31st is on 28 February, then on 31 March.
    day smallint NOT NULL CHECK (day BETWEEN 1 AND 31),
    -- A day of the person's zone, so a date and no instant. The bounds are those of
    -- `transactions.occurred_at`, and refuse `infinity`, which no date of ours reads.
    next_on date NOT NULL CHECK (next_on >= '1900-01-01' AND next_on < '10000-01-01'),
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    -- Both span columns, so they are named, for a test to tell them from the columns' own CHECKs.
    CONSTRAINT repetitions_one_category_check
        CHECK (num_nonnulls(category_code, category_id) = 1),
    CONSTRAINT repetitions_category_code_fits_kind_check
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
    -- The keys are the pairs, and none is to `barras.users`, for the reasons `transactions` gives.
    FOREIGN KEY (account_id, user_id)
        REFERENCES barras.accounts (id, user_id) ON DELETE CASCADE,
    FOREIGN KEY (category_id, user_id)
        REFERENCES barras.categories (id, user_id) ON DELETE CASCADE
);

-- The hourly job, which looks for everyone's that are due.
CREATE INDEX repetitions_next_on_idx ON barras.repetitions (next_on);

-- The person's list, in the order they were started, and the count of theirs.
CREATE INDEX repetitions_user_id_created_at_idx ON barras.repetitions (user_id, created_at, id);

-- The cascades that delete a person's accounts and categories, as the indexes of `transactions`.
CREATE INDEX repetitions_account_id_user_id_idx ON barras.repetitions (account_id, user_id);
CREATE INDEX repetitions_category_id_user_id_idx ON barras.repetitions (category_id, user_id)
    WHERE category_id IS NOT NULL;

COMMENT ON TABLE barras.repetitions IS
    'The incomes and expenses that barras-ingest records every month, as their person asked; one that is stopped is deleted, and one whose account is archived records nothing.';
COMMENT ON COLUMN barras.repetitions.kind IS
    'Whether it adds to its account or takes from it, a code of TransactionKind.';
COMMENT ON COLUMN barras.repetitions.amount IS
    'How much each month, over 0, in the currency of its account: personal data, never logged.';
COMMENT ON COLUMN barras.repetitions.category_code IS
    'A category everyone has, a code of the catalog of its kind; null when it is in one the person made.';
COMMENT ON COLUMN barras.repetitions.category_id IS
    'A category the person made, archived since or not; null when it is in one everyone has.';
COMMENT ON COLUMN barras.repetitions.note IS
    'What the person wrote about it: personal data, never logged.';
COMMENT ON COLUMN barras.repetitions.day IS
    'The day of the month it records on, 1 to 31; a month that lacks it takes its last one.';
COMMENT ON COLUMN barras.repetitions.next_on IS
    'The day it records next, in the person''s time zone, and the only memory of what it recorded: the step that records a month moves it on.';
