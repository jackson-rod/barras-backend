-- What a person saves for, and the money they set aside for it (ADR-0058; BAR-50 spec §3.10). The
-- money stays in the account or the investment that holds it: no balance, month, budget or figure of
-- Home reads these tables. What is saved, and where, is added up on every read. Every time is the
-- one the use case's clock gave, never the database's `now()`.

CREATE TABLE barras.goals (
    -- UUID v7, as every id is (ADR-0008).
    id uuid PRIMARY KEY,
    -- Goals mean nothing without their person: whichever way a user is deleted, they go too.
    user_id uuid NOT NULL REFERENCES barras.users (id) ON DELETE CASCADE,
    -- The whole rule of `GoalName::parse`, the CHECK of `barras.accounts.name` at another length,
    -- whose migration explains each line.
    name text NOT NULL
        CHECK (
            char_length(name) BETWEEN 1 AND 60
            AND name !~ '[\x01-\x1F\x7F-\x9F]'
            AND name !~ '[\u2028-\u202E\u2066-\u2069]'
            AND name !~ '^[ \u00A0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000]'
            AND name !~ '[ \u00A0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000]$'
        ),
    -- Money, at two places: the rule of `Amount::new`. The upper bound refuses `NaN` too, which
    -- Postgres holds greater than any number.
    target numeric(20, 2) NOT NULL CHECK (target > 0 AND target < 1e18),
    -- Only a currency of the list. A goal keeps the one it was made with.
    currency text NOT NULL REFERENCES barras.currencies (code),
    -- That a new one is after the person's day only the clock can judge. The year 9999 is the last a
    -- `Date` holds: a later one, or `infinity`, would fail every read of the goal.
    due_on date NULL CHECK (due_on >= '1900-01-01' AND due_on < '10000-01-01'),
    -- When the target was reached, or the person said so; null again when it is active again.
    achieved_at timestamptz NULL,
    achieved_by_hand boolean NOT NULL,
    closed_at timestamptz NULL,
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    -- Named, since it spans two columns.
    CONSTRAINT goals_by_hand_is_achieved_check
        CHECK (achieved_at IS NOT NULL OR NOT achieved_by_hand),
    -- What a contribution's key references. `id` is unique alone.
    UNIQUE (id, user_id)
);

-- The lists, newest first and then by id, the counts of the limits and the cascade of a person: at
-- most 1,000 rows of theirs, whatever their state.
CREATE INDEX goals_user_id_created_at_idx
    ON barras.goals (user_id, created_at DESC, id DESC);

CREATE TABLE barras.goal_contributions (
    id uuid PRIMARY KEY,
    -- The goal's person and the place's, kept beside them so that the keys below are pairs. It
    -- references `barras.users` through them, for the reason `transactions.user_id` gives.
    user_id uuid NOT NULL,
    goal_id uuid NOT NULL,
    -- The codes of `ContributionKind`, as a CHECK rather than an enum type, for the reason
    -- `user_settings.language` gives.
    kind text NOT NULL CHECK (kind IN ('add', 'take_back')),
    -- In the goal's currency, by the rule of `goals.target`.
    amount numeric(20, 2) NOT NULL CHECK (amount > 0 AND amount < 1e18),
    account_id uuid NULL,
    investment_id uuid NULL,
    -- That it is there between two currencies, and only then, is the module's rule: the currencies
    -- are the goal's and the place's, and no CHECK reads another table.
    place_amount numeric(20, 2) NULL CHECK (place_amount > 0 AND place_amount < 1e18),
    -- The id of the take-back of the move, on both its halves.
    move_id uuid NULL,
    -- The bounds of `transactions.occurred_at`, for the same reason.
    occurred_at timestamptz NOT NULL
        CHECK (
            occurred_at >= '1900-01-01 00:00:00-05' AND occurred_at < '10000-01-01 00:00:00+00'
        ),
    -- A contribution is never edited, so it has no `updated_at`.
    created_at timestamptz NOT NULL,
    -- Named, since it spans two columns.
    CONSTRAINT goal_contributions_one_place_check
        CHECK (num_nonnulls(account_id, investment_id) = 1),
    -- The keys are the pairs, so that no contribution reaches another person's goal or place.
    CONSTRAINT goal_contributions_goal_fkey FOREIGN KEY (goal_id, user_id)
        REFERENCES barras.goals (id, user_id) ON DELETE CASCADE,
    CONSTRAINT goal_contributions_account_fkey FOREIGN KEY (account_id, user_id)
        REFERENCES barras.accounts (id, user_id) ON DELETE CASCADE,
    CONSTRAINT goal_contributions_investment_fkey FOREIGN KEY (investment_id, user_id)
        REFERENCES barras.investments (id, user_id) ON DELETE CASCADE
);

-- A goal's contributions, newest first and then by id, what they add up to, and the cascade of a
-- goal. A person's are counted through their goals, so no index is led by `user_id`.
CREATE INDEX goal_contributions_goal_id_occurred_at_idx
    ON barras.goal_contributions (goal_id, occurred_at DESC, id DESC);

-- What is set aside in a place, and the cascades of an account and of an investment, one row at a
-- time. Each is partial, since a contribution names one of the two.
CREATE INDEX goal_contributions_account_id_idx
    ON barras.goal_contributions (account_id) WHERE account_id IS NOT NULL;
CREATE INDEX goal_contributions_investment_id_idx
    ON barras.goal_contributions (investment_id) WHERE investment_id IS NOT NULL;

-- A move is one take-back and one add. It finds the other half of the one a person deletes.
CREATE UNIQUE INDEX goal_contributions_move_id_kind_key
    ON barras.goal_contributions (move_id, kind) WHERE move_id IS NOT NULL;

COMMENT ON TABLE barras.goals IS
    'What a person saves for; what is saved, and where, is never stored. A goal is closed, never deleted.';
COMMENT ON COLUMN barras.goals.name IS
    'The name the person gives the goal: personal data, never logged.';
COMMENT ON COLUMN barras.goals.target IS
    'How much the person wants, over 0, in the goal''s currency: personal data, never logged.';
COMMENT ON COLUMN barras.goals.due_on IS
    'The day the person wants it by, in their time zone; null when they gave none.';
COMMENT ON COLUMN barras.goals.achieved_at IS
    'The server''s time of the step that achieved the goal; null while it is not.';
COMMENT ON COLUMN barras.goals.achieved_by_hand IS
    'Whether the person said the goal was achieved, short of its target.';
COMMENT ON COLUMN barras.goals.closed_at IS
    'When the person stopped following the goal, for good; null while they follow it.';
COMMENT ON TABLE barras.goal_contributions IS
    'The money a person sets aside for a goal, or takes back from it: it stays where it is and moves no balance.';
COMMENT ON COLUMN barras.goal_contributions.amount IS
    'The money, over 0, in the goal''s currency: personal data, never logged.';
COMMENT ON COLUMN barras.goal_contributions.account_id IS
    'The account that holds the money, archived since or not; null when an investment does.';
COMMENT ON COLUMN barras.goal_contributions.investment_id IS
    'The investment that holds the money, archived since or not; null when an account does.';
COMMENT ON COLUMN barras.goal_contributions.place_amount IS
    'The money in the currency of its place, as the person wrote it; null when that is the goal''s. Personal data, never logged.';
COMMENT ON COLUMN barras.goal_contributions.move_id IS
    'What the two halves of a move of money between two places share: the id of its take-back; null for any other contribution.';
COMMENT ON COLUMN barras.goal_contributions.occurred_at IS
    'When it happened, as the person says.';
