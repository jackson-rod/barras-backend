-- The account the money of a movement came out of or went into, when the person names one (ADR-0055;
-- BAR-114 plan R5 to R8). A movement recorded without one, as all were before, has neither.

ALTER TABLE barras.investment_movements
    ADD COLUMN account_id uuid NULL,
    -- Money, at two places, in the account's currency: the rule of `Value::new`, since what a trade
    -- is worth may round to 0. The upper bound refuses `NaN` too.
    ADD COLUMN account_amount numeric(20, 2) NULL
        CHECK (account_amount >= 0 AND account_amount < 1e18),
    -- Named, since each spans two columns.
    ADD CONSTRAINT investment_movements_account_whole_check
        CHECK ((account_id IS NULL) = (account_amount IS NULL)),
    -- The kinds of `MovementKind::net`: any other moves no money of an account's.
    ADD CONSTRAINT investment_movements_account_fits_kind_check
        CHECK (account_id IS NULL OR kind IN ('buy', 'sell', 'deposit', 'withdrawal')),
    -- The pair, so that no movement reaches another person's account.
    ADD CONSTRAINT investment_movements_account_fkey FOREIGN KEY (account_id, user_id)
        REFERENCES barras.accounts (id, user_id) ON DELETE CASCADE;

-- The cascade that deletes a person's accounts, one row at a time. Partial, since most movements
-- name none, and the cascade looks for an account's id, never for null.
CREATE INDEX investment_movements_account_id_user_id_idx
    ON barras.investment_movements (account_id, user_id)
    WHERE account_id IS NOT NULL;

COMMENT ON COLUMN barras.investment_movements.account_id IS
    'The account the money came out of, for a buy and a deposit, or went into, for a sell and a withdrawal; null when the person named none.';
COMMENT ON COLUMN barras.investment_movements.account_amount IS
    'What the movement took from its account or brought to it, 0 or more, in the currency of the account; null without one. Personal data, never logged.';
