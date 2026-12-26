-- The demo user's goals, so that a fresh local database shows the kinds there are: one with a date,
-- set aside in two accounts, with a take-back and a move between them; one with no date, part of it in
-- an investment in dollars; and one that its money achieved (BAR-51 plan). Local development data
-- alone: seeds never reach production (ADR-0030); every amount is made up.
-- They select the user by the seed's own id, never by its address, as the user's settings do.
--
-- `just db-seed` can run again: with any goal there already, nothing is written, so one that was closed
-- or changed since stays so. Nor without all the places they name, since a goal with half of its money
-- would have taken back more than it had.
WITH own AS (
    SELECT id AS user_id
    FROM barras.users AS person
    WHERE id = '01a26cb3-0000-7000-8000-00000000de30'
      AND NOT EXISTS (SELECT FROM barras.goals AS held WHERE held.user_id = person.id)
      AND (SELECT count(*) FROM barras.accounts AS account
           WHERE account.user_id = person.id
             AND account.id IN ('01a26cb3-0000-7000-8000-0000000ac001',
                                '01a26cb3-0000-7000-8000-0000000ac003')) = 2
      AND EXISTS (SELECT FROM barras.investments AS investment
                  WHERE investment.user_id = person.id
                    AND investment.id = '01a26cb3-0000-7000-8000-0000000b0001')
), made AS (
    INSERT INTO barras.goals (id, user_id, name, target, currency, due_on, achieved_at,
                              achieved_by_hand, created_at, updated_at)
    SELECT goal.id, own.user_id, goal.name, goal.target, 'COP',
           (now() AT TIME ZONE 'America/Bogota')::date + goal.due_in,
           now() - goal.achieved_since, false, now() - goal.since,
           now() - coalesce(goal.achieved_since, goal.since)
    FROM own
    CROSS JOIN (
        VALUES
            ('01a26cb3-0000-7000-8000-0000000e0001'::uuid, 'Trip to Cartagena', 3000000.00, 180,
             interval '60 days', NULL::interval),
            ('01a26cb3-0000-7000-8000-0000000e0002', 'Emergency fund', 5000000.00, NULL,
             interval '50 days', NULL),
            ('01a26cb3-0000-7000-8000-0000000e0003', 'Headphones', 250000.00, NULL,
             interval '40 days', interval '10 days')
    ) AS goal (id, name, target, due_in, since, achieved_since)
    RETURNING id, user_id
)
INSERT INTO barras.goal_contributions (id, user_id, goal_id, kind, amount, account_id, investment_id,
                                       place_amount, move_id, occurred_at, created_at)
SELECT entry.id, made.user_id, made.id, entry.kind, entry.amount, entry.account_id,
       entry.investment_id, entry.place_amount, entry.move_id, now() - entry.since,
       now() - entry.since
FROM made
JOIN (
    VALUES
        ('01a26cb3-0000-7000-8000-0000000f0001'::uuid, '01a26cb3-0000-7000-8000-0000000e0001'::uuid,
         'add', 800000.00, '01a26cb3-0000-7000-8000-0000000ac001'::uuid, NULL::uuid, NULL::numeric,
         NULL::uuid, interval '55 days'),
        ('01a26cb3-0000-7000-8000-0000000f0002', '01a26cb3-0000-7000-8000-0000000e0001',
         'add', 300000.00, '01a26cb3-0000-7000-8000-0000000ac001', NULL, NULL,
         NULL, interval '25 days'),
        ('01a26cb3-0000-7000-8000-0000000f0003', '01a26cb3-0000-7000-8000-0000000e0001',
         'take_back', 100000.00, '01a26cb3-0000-7000-8000-0000000ac001', NULL, NULL,
         NULL, interval '12 days'),
        -- The two halves of a move.
        ('01a26cb3-0000-7000-8000-0000000f0004', '01a26cb3-0000-7000-8000-0000000e0001',
         'take_back', 50000.00, '01a26cb3-0000-7000-8000-0000000ac001', NULL, NULL,
         '01a26cb3-0000-7000-8000-0000000f0a01', interval '5 days'),
        ('01a26cb3-0000-7000-8000-0000000f0005', '01a26cb3-0000-7000-8000-0000000e0001',
         'add', 50000.00, '01a26cb3-0000-7000-8000-0000000ac003', NULL, NULL,
         '01a26cb3-0000-7000-8000-0000000f0a01', interval '5 days'),
        ('01a26cb3-0000-7000-8000-0000000f0006', '01a26cb3-0000-7000-8000-0000000e0002',
         'add', 500000.00, '01a26cb3-0000-7000-8000-0000000ac001', NULL, NULL,
         NULL, interval '45 days'),
        ('01a26cb3-0000-7000-8000-0000000f0007', '01a26cb3-0000-7000-8000-0000000e0002',
         'add', 200000.00, NULL, '01a26cb3-0000-7000-8000-0000000b0001', 50.00,
         NULL, interval '20 days'),
        ('01a26cb3-0000-7000-8000-0000000f0008', '01a26cb3-0000-7000-8000-0000000e0003',
         'add', 100000.00, '01a26cb3-0000-7000-8000-0000000ac001', NULL, NULL,
         NULL, interval '35 days'),
        ('01a26cb3-0000-7000-8000-0000000f0009', '01a26cb3-0000-7000-8000-0000000e0003',
         'add', 150000.00, '01a26cb3-0000-7000-8000-0000000ac001', NULL, NULL,
         NULL, interval '10 days')
) AS entry (id, goal_id, kind, amount, account_id, investment_id, place_amount, move_id, since)
    ON entry.goal_id = made.id;
