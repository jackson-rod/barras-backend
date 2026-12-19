-- The demo user's accounts (BAR-22 spec §3.20; BAR-23 plan, Task 8): a bank account and cash in
-- COP, and an exchange's balance in USD, so that a fresh local database shows money in two
-- currencies. Local development data alone: seeds never reach production (ADR-0030).
-- The ids are fixed UUID v7 and the times the seeds' fixed time, so that every reset makes the
-- same rows; the list orders accounts of one time by their id, so the ids give the order below.
-- They select the user by the seed's own id, never by its address: a person who signed up as
-- `demo@barras.test` before the seeds ran holds another id, and their account gets none of these.
-- Each insert skips a row that exists, so that `just db-seed` can run again.
INSERT INTO barras.accounts (id, user_id, name, kind, institution, currency, balance,
                             created_at, updated_at)
SELECT account.id, users.id, account.name, account.kind, account.institution, account.currency,
       account.balance, '2026-12-16 12:00:00+00', '2026-12-16 12:00:00+00'
FROM barras.users
CROSS JOIN (VALUES
    ('01a26cb3-0000-7000-8000-0000000ac001'::uuid, 'Savings', 'bank', 'bancolombia', 'COP',
     3250000.00),
    ('01a26cb3-0000-7000-8000-0000000ac002'::uuid, 'Trading', 'exchange', 'binance', 'USD',
     1200.50),
    ('01a26cb3-0000-7000-8000-0000000ac003'::uuid, 'Wallet', 'cash', NULL, 'COP', 180000.00)
) AS account (id, name, kind, institution, currency, balance)
WHERE users.id = '01a26cb3-0000-7000-8000-00000000de30'
ON CONFLICT (id) DO NOTHING;
