-- An account's balance below 10^18, the bound of `Balance::new` that `numeric(20, 2)` already gives
-- every number, written so that it also refuses `NaN`: Postgres takes it as larger than every
-- number, so `balance >= 0` alone lets it in, while no `Decimal` holds it, and one such row would
-- keep its person out of every snapshot of their capital (BAR-25 plan R3). It is the CHECK
-- `investments.value` was created with.
ALTER TABLE barras.accounts
    ADD CONSTRAINT accounts_balance_bounds_check CHECK (balance < 1e18);
