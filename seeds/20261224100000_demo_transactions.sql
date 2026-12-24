-- The demo user's income and expenses of the month the seeds run in and of the one before, in COP,
-- with a category of their own (BAR-43 spec §3.2, §3.4), so that a fresh local database shows a
-- month, one to compare it with and both kinds of item in Home's latest activity: they are eight, so
-- that its ten hold the two latest movements too. Local development data alone: seeds never reach
-- production (ADR-0030); every amount is made up.
-- They select the user by the seed's own id, never by its address, as the user's settings do.
INSERT INTO barras.categories (id, user_id, kind, name, created_at, updated_at)
SELECT '01a26cb3-0000-7000-8000-0000000ca001', id, 'expense', 'Pets', '2026-12-16 12:00:00+00',
       '2026-12-16 12:00:00+00'
FROM barras.users WHERE id = '01a26cb3-0000-7000-8000-00000000de30'
ON CONFLICT (id) DO NOTHING;

-- Each is dated from the start of its month in Bogotá, and none later than the run: on the first
-- days of a month, those to come are dated at the run itself. The ids are in the order of the dates.
--
-- No seed runs the use case, so each account's opening balance is written here as its transactions
-- give it, and the balance stays as it is; `int_seed` adds them up and compares. An account that has
-- an opening balance has had a transaction, so it gets none, and `just db-seed` can run again: one
-- deleted since would come back under a balance that no longer counts it.
WITH month AS (
    SELECT date_trunc('month', now() AT TIME ZONE 'America/Bogota') AS start
), entry (id, account_id, kind, amount, category_code, category_id, months_back, since, note) AS (
    VALUES
    ('01a26cb3-0000-7000-8000-0000000d0001'::uuid, '01a26cb3-0000-7000-8000-0000000ac001'::uuid,
     'income', 4500000.00, 'salary', NULL::uuid, 1, interval '8 hours', NULL),
    ('01a26cb3-0000-7000-8000-0000000d0002', '01a26cb3-0000-7000-8000-0000000ac001',
     'expense', 1800000.00, 'housing', NULL, 1, '4 days 09:30', 'Rent'),
    ('01a26cb3-0000-7000-8000-0000000d0003', '01a26cb3-0000-7000-8000-0000000ac001',
     'expense', 1650000.00, 'debt', NULL, 1, '14 days 18:15', NULL),
    ('01a26cb3-0000-7000-8000-0000000d0004', '01a26cb3-0000-7000-8000-0000000ac003',
     'expense', 85000.00, NULL, '01a26cb3-0000-7000-8000-0000000ca001', 1, '21 days 11:00',
     'Vet'),
    ('01a26cb3-0000-7000-8000-0000000d0005', '01a26cb3-0000-7000-8000-0000000ac001',
     'income', 4500000.00, 'salary', NULL, 0, '8 hours', NULL),
    ('01a26cb3-0000-7000-8000-0000000d0006', '01a26cb3-0000-7000-8000-0000000ac001',
     'expense', 1800000.00, 'housing', NULL, 0, '4 days 09:30', 'Rent'),
    ('01a26cb3-0000-7000-8000-0000000d0007', '01a26cb3-0000-7000-8000-0000000ac001',
     'expense', 642750.50, 'groceries', NULL, 0, '7 days 17:40', NULL),
    ('01a26cb3-0000-7000-8000-0000000d0008', '01a26cb3-0000-7000-8000-0000000ac003',
     'expense', 92000.00, NULL, '01a26cb3-0000-7000-8000-0000000ca001', 0, '12 days 10:20', NULL)
), opened AS (
    UPDATE barras.accounts AS account
    SET opening_balance = account.balance - net.amount
    FROM (
        SELECT account_id, sum(CASE kind WHEN 'income' THEN amount ELSE -amount END) AS amount
        FROM entry GROUP BY account_id
    ) AS net
    WHERE account.id = net.account_id
      AND account.user_id = '01a26cb3-0000-7000-8000-00000000de30'
      AND account.opening_balance IS NULL
    RETURNING account.id, account.user_id
), dated AS (
    SELECT entry.*, opened.user_id,
           least((month.start - make_interval(months => entry.months_back) + entry.since)
                     AT TIME ZONE 'America/Bogota', now()) AS occurred_at
    FROM opened
    JOIN entry ON entry.account_id = opened.id
    CROSS JOIN month
)
INSERT INTO barras.transactions (id, user_id, account_id, kind, amount, category_code, category_id,
                                 occurred_at, note, created_at, updated_at)
SELECT id, user_id, account_id, kind, amount, category_code, category_id, occurred_at, note,
       occurred_at, occurred_at
FROM dated;
