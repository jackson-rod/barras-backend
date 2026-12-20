-- What each person's capital was at the end of each Bogotá day: one row per class and currency they
-- held, with the sum in that currency (BAR-22 spec §3.9, §3.20; BAR-25 plan S1). The job
-- `capital_snapshots` writes a day once, in the night after it, and nothing changes it later: a
-- past day is what was recorded then, never what today's holdings would make of it (ADR-0043).

CREATE TABLE barras.capital_snapshots (
    -- Snapshots mean nothing without their person: whichever way a user is deleted, their
    -- snapshots go with them, and never block the deletion.
    user_id uuid NOT NULL REFERENCES barras.users (id) ON DELETE CASCADE,
    -- The Bogotá day whose end it records. `date` also takes `infinity` and `-infinity`, which are
    -- no day and which no `Date` holds.
    day date NOT NULL CHECK (isfinite(day)),
    -- The codes of `AssetClass`, those of `investments.class`, for the reason given there. The
    -- balance of an account counts in `bank`.
    class text NOT NULL CHECK (class IN ('crypto', 'stocks', 'bank')),
    -- Only a currency of the list. A sum is kept in its own currency, never in pesos, so that the
    -- day is converted with the rate of that day.
    currency text NOT NULL REFERENCES barras.currencies (code),
    -- Money, at two places (ADR-0008). 0 is a row: a class that was held and was worth nothing is
    -- not one that was not held. The column holds no number of 10^18 or more anyway; the bound
    -- refuses `NaN`, as `investments.value` does.
    amount numeric(20, 2) NOT NULL CHECK (amount >= 0 AND amount < 1e18),
    -- One row per class and currency of a person's day, which two runs at once meet on. Its index
    -- also serves a person's days in order.
    PRIMARY KEY (user_id, day, class, currency)
);

COMMENT ON TABLE barras.capital_snapshots IS
    'The capital of each person at the end of each Bogotá day: one row per class and currency they held.';
COMMENT ON COLUMN barras.capital_snapshots.day IS
    'The Bogotá day whose end the row records; written in the night after it.';
COMMENT ON COLUMN barras.capital_snapshots.class IS
    'The class of what was held, a code of AssetClass; the accounts count in bank.';
COMMENT ON COLUMN barras.capital_snapshots.amount IS
    'What the person held in the class and the currency, in that currency; 0 when it was worth nothing.';
