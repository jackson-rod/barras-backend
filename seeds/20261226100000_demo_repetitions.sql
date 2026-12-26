-- What the demo user asked to repeat every month, the salary of the 1st and the rent of the 5th, so
-- that a fresh local database shows the list and `just dev-ingest` has something to record (BAR-43
-- spec §3.17). Local development data alone: seeds never reach production (ADR-0030); every amount is
-- made up.
-- They select the user by the seed's own id, never by its address, as the user's settings do.
--
-- Each is one that the demo's transaction of the current month started, in Bogotá, so it records next
-- in the month after. `just db-seed` can run again: with any repetition there already, nothing is
-- written, so one that was changed, or stopped beside the other, stays so. Nor once their account is
-- archived.
INSERT INTO barras.repetitions (id, user_id, account_id, kind, amount, category_code, note, day,
                                next_on, created_at, updated_at)
SELECT entry.id, account.user_id, account.id, entry.kind, entry.amount, entry.category_code,
       entry.note, entry.day,
       (date_trunc('month', now() AT TIME ZONE 'America/Bogota') + interval '1 month')::date
           + (entry.day - 1),
       now(), now()
FROM barras.accounts AS account
CROSS JOIN (
    VALUES
        ('01a26cb3-0000-7000-8000-000000a40001'::uuid, 'income', 4500000.00, 'salary', NULL, 1),
        ('01a26cb3-0000-7000-8000-000000a40002', 'expense', 1800000.00, 'housing', 'Rent', 5)
) AS entry (id, kind, amount, category_code, note, day)
WHERE account.id = '01a26cb3-0000-7000-8000-0000000ac001'
  AND account.user_id = '01a26cb3-0000-7000-8000-00000000de30'
  AND account.archived_at IS NULL
  AND NOT EXISTS (
      SELECT FROM barras.repetitions AS held WHERE held.user_id = account.user_id
  );
