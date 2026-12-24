-- A person's limits on what they spend (BAR-43 spec §3.6, §3.15; BAR-45 plan R5). Only the limit is
-- kept: what was spent against it is added up on every read. Every time is the one the use case's
-- clock gave, never the database's `now()`.

CREATE TABLE barras.budgets (
    -- UUID v7, as every id is (ADR-0008).
    id uuid PRIMARY KEY,
    -- Budgets mean nothing without their person: whichever way a user is deleted, they go too. The
    -- reference is their own, since a budget on a category everyone has reaches the person by no
    -- other.
    user_id uuid NOT NULL REFERENCES barras.users (id) ON DELETE CASCADE,
    -- A category of expenses everyone has, a code of the kernel's `ExpenseCategory` (ADR-0042), or
    -- one the person made, or neither, for all expenses together. That an own one is of expenses,
    -- and active when the budget is made, is asked before the write.
    category_code text NULL
        CHECK (
            category_code IN (
                'housing', 'utilities', 'groceries', 'dining', 'transport', 'internet_and_phone',
                'health', 'education', 'leisure', 'debt', 'subscriptions', 'insurance', 'other'
            )
        ),
    category_id uuid NULL,
    -- The codes of `Period`, as a CHECK rather than an enum type, for the reason
    -- `user_settings.language` gives.
    period text NOT NULL CHECK (period IN ('month', 'week')),
    -- The limit: money, at two places, by the rule of `Limit::new`. The upper bound refuses `NaN`
    -- too, which Postgres holds greater than any number.
    amount numeric(20, 2) NOT NULL CHECK (amount > 0 AND amount < 1e18),
    -- Which currencies are offered is the kernel's to say, on a save.
    currency text NOT NULL REFERENCES barras.currencies (code),
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    -- Named, since it spans two columns.
    CONSTRAINT budgets_one_category_check CHECK (num_nonnulls(category_code, category_id) <= 1),
    -- The key is the pair, so that no budget is on another person's category.
    CONSTRAINT budgets_category_fkey FOREIGN KEY (category_id, user_id)
        REFERENCES barras.categories (id, user_id) ON DELETE CASCADE
);

-- One budget per category and period. `NULLS NOT DISTINCT`, since every row leaves a category
-- column null, and a total leaves both: by default no two of them would be equal. It serves the
-- list and the cascade of a person too, being led by `user_id`.
CREATE UNIQUE INDEX budgets_category_period_key
    ON barras.budgets (user_id, period, category_code, category_id) NULLS NOT DISTINCT;

-- The cascade that deletes a person's categories, one row at a time.
CREATE INDEX budgets_category_id_user_id_idx ON barras.budgets (category_id, user_id);

COMMENT ON TABLE barras.budgets IS
    'The limits a person sets on what they spend in a month or a week, at most one per category and period; their progress is never stored.';
COMMENT ON COLUMN barras.budgets.category_code IS
    'A category of expenses everyone has, a code of the application; null for one of the person''s own and for all expenses together.';
COMMENT ON COLUMN barras.budgets.category_id IS
    'A category of expenses the person made, archived since or not; null otherwise.';
COMMENT ON COLUMN barras.budgets.period IS
    'Whether the limit is for each month or for each week, from Monday to Sunday; never changed.';
COMMENT ON COLUMN barras.budgets.amount IS
    'The limit, in the budget''s currency: personal data, never logged.';
