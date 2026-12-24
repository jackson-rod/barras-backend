-- A balance follows the account's transactions, so it may fall below 0, and the account keeps what
-- it held before them (BAR-43 spec §3.3; ADR-0054). No row is rewritten: a null column adds
-- nothing to a row, and each CHECK is wider than the one it replaces.

ALTER TABLE barras.accounts
    -- Null until the account's first transaction, which stores it in the same step: until then the
    -- balance is the opening balance. So the accounts there are already need no value, and code
    -- that writes `balance` alone stays right on every account without a transaction (BAR-44 plan
    -- R1).
    ADD COLUMN opening_balance numeric(20, 2) NULL
        -- The bounds of `balance`, for the same reason.
        CONSTRAINT accounts_opening_balance_bounds_check
            CHECK (opening_balance > -1e18 AND opening_balance < 1e18),
    -- 0 or more is now the rule of what a person writes by hand alone, `EnteredBalance`, and no
    -- CHECK can tell that from what the transactions leave.
    DROP CONSTRAINT accounts_balance_check,
    DROP CONSTRAINT accounts_balance_bounds_check,
    -- The bounds of `Balance::new`. `numeric(20, 2)` holds no number outside them; written, they
    -- also refuse `NaN`, which Postgres takes as larger than every number and no `Decimal` holds.
    ADD CONSTRAINT accounts_balance_bounds_check CHECK (balance > -1e18 AND balance < 1e18),
    -- `id` is unique alone. A foreign key can only name columns that are unique together, and a
    -- transaction names its account and its person at once, so that the database itself refuses
    -- another person's account (BAR-44 plan R12).
    ADD CONSTRAINT accounts_id_user_id_key UNIQUE (id, user_id);

COMMENT ON COLUMN barras.accounts.balance IS
    'The money the account holds, in its currency: its opening balance and its transactions, or what the person last set while it has none. Below 0 when it owes money.';
COMMENT ON COLUMN barras.accounts.opening_balance IS
    'What the account held before its transactions; null while it has had none, when the balance says it.';

-- A person's accounts in one currency may add up to less than 0.
ALTER TABLE barras.capital_snapshots
    DROP CONSTRAINT capital_snapshots_amount_check,
    -- The bounds of `DayAmount::new`, which also refuse `NaN`, as those of `accounts.balance` do.
    ADD CONSTRAINT capital_snapshots_amount_check CHECK (amount > -1e18 AND amount < 1e18);

COMMENT ON COLUMN barras.capital_snapshots.amount IS
    'What the person held in the class and the currency, in that currency; 0 when it was worth nothing, below 0 when their accounts owed more than the class held.';
