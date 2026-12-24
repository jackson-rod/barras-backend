-- The demo user's budgets, so that a fresh local database shows the kinds there are: one for all
-- their expenses of a month, one on a category everyone has, one on the category they made and one
-- for a week (BAR-45 plan). Local development data alone: seeds never reach production (ADR-0030);
-- every amount is made up.
-- They select the user by the seed's own id, never by its address, as the user's settings do.
--
-- `just db-seed` can run again: with any budget there already, nothing is written, so one that was
-- deleted since stays deleted while another is left. A budget on the category they made needs it,
-- so none is written without it.
INSERT INTO barras.budgets (id, user_id, category_code, category_id, period, amount, currency,
                            created_at, updated_at)
SELECT budget.id, own.user_id, budget.category_code,
       CASE WHEN budget.on_own THEN own.id END, budget.period, budget.amount, 'COP',
       '2026-12-16 12:00:00+00', '2026-12-16 12:00:00+00'
FROM barras.categories AS own
CROSS JOIN (
    VALUES
        ('01a26cb3-0000-7000-8000-0000000b0001'::uuid, NULL, false, 'month', 3500000.00),
        ('01a26cb3-0000-7000-8000-0000000b0002', 'groceries', false, 'month', 800000.00),
        ('01a26cb3-0000-7000-8000-0000000b0003', NULL, true, 'month', 90000.00),
        ('01a26cb3-0000-7000-8000-0000000b0004', 'dining', false, 'week', 120000.00)
) AS budget (id, category_code, on_own, period, amount)
WHERE own.id = '01a26cb3-0000-7000-8000-0000000ca001'
  AND own.user_id = '01a26cb3-0000-7000-8000-00000000de30'
  AND NOT EXISTS (
      SELECT FROM barras.budgets AS held WHERE held.user_id = own.user_id
  );
