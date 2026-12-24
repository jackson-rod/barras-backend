-- What moves a balance, said again: transfers and movements that name an account do too, not income
-- and expenses alone (ADR-0055; BAR-114 plan R1). Comments only: no row and no rule changes.

COMMENT ON COLUMN barras.accounts.opening_balance IS
    'What the account held before anything moved it: its balance is this plus its income, the transfers that reached it and what sales and withdrawals brought it, less its expenses, the transfers that left it and what buys and deposits took. Null while nothing has moved it, when the balance says it.';
COMMENT ON TABLE barras.transactions IS
    'The money that came into a person''s accounts as income or went out of them as an expense. A transfer between two of them is in transfers.';
