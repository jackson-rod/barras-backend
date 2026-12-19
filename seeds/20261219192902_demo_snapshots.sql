-- The demo user's capital at the end of each of the 35 days before the one the seeds run on (BAR-22
-- spec §3.20; BAR-25 plan S7), so that a fresh local database shows the changes over 1, 7 and 30
-- days. Local development data alone: seeds never reach production (ADR-0030).
-- The days follow the run's, in Bogotá, as those of the rates do.
-- The classes and currencies are those the demo user's accounts and investments hold, and each
-- figure drifts from what they are worth together. The past figures are invented: they are not the
-- demo's movements replayed up to each day.
-- A day that has a row already is left as it is, whole, so that a day the job wrote never mixes with
-- a seeded one, and `just db-seed` can run again.
WITH today AS (
    SELECT (now() AT TIME ZONE 'America/Bogota')::date AS day
)
INSERT INTO barras.capital_snapshots (user_id, day, class, currency, amount)
SELECT users.id, today.day - back, held.class, held.currency, held.amount - held.step * back
FROM barras.users
CROSS JOIN today
CROSS JOIN generate_series(1, 35) AS back
CROSS JOIN (VALUES
    ('bank', 'COP', 5472953.34, 12500.00),
    ('bank', 'USD', 1200.50, 4.25),
    ('crypto', 'USD', 528.89, 3.10),
    ('stocks', 'COP', 694750.00, -1750.00)
) AS held (class, currency, amount, step)
WHERE users.id = '01a26cb3-0000-7000-8000-00000000de30'
  AND NOT EXISTS (
      SELECT FROM barras.capital_snapshots AS written
      WHERE written.user_id = users.id AND written.day = today.day - back
  );
