-- The demo user (BAR-14 spec §2, §4; BAR-15 plan, R11): `demo@barras.test`, a trader who signs
-- in with an email code and has accepted `draft-1`. Local development data alone: seeds never
-- reach production, so reference data such as the role and the consent's text come from
-- migrations (ADR-0030). The id is a fixed UUID v7, so that every reset makes the same user.
-- Each insert skips a row that exists, so that `just db-seed` can run again.
-- The name and the phone number (BAR-19 plan S14): the phone number is one of 555-0100 to
-- 555-0199, which the North American plan keeps for fiction, so it reaches no one.
INSERT INTO barras.users (id, email, role, name, phone, created_at)
VALUES ('01a26cb3-0000-7000-8000-00000000de30', 'demo@barras.test', 'trader', 'Demo',
        '+12025550143', now())
ON CONFLICT DO NOTHING;

-- A database seeded before BAR-19 holds the demo user without a name, and the insert above leaves
-- that row alone: without this, the demo user would have a completed onboarding and no name
-- (BAR-19 plan S14). A name the person gave since is kept.
UPDATE barras.users SET name = 'Demo', phone = '+12025550143'
WHERE id = '01a26cb3-0000-7000-8000-00000000de30' AND name IS NULL;

-- The identity and the acceptance take the user's id by its address, so that a demo user who
-- signed up with an email code before the seed ran keeps its own id and the seed still passes.
INSERT INTO barras.user_identities (provider, subject, user_id, email, created_at)
SELECT 'email', email, id, email, now() FROM barras.users WHERE email = 'demo@barras.test'
ON CONFLICT DO NOTHING;

-- `draft-1` is found by its kind and its name, since its migration draws its id. A subquery that
-- finds nothing gives null, which the column refuses: the seed fails rather than leave the user
-- without a consent.
INSERT INTO barras.user_consents (user_id, consent_version_id, accepted_at)
VALUES ((SELECT id FROM barras.users WHERE email = 'demo@barras.test'),
        (SELECT id FROM barras.consent_versions
         WHERE kind = 'data_processing' AND name = 'draft-1'),
        now())
ON CONFLICT DO NOTHING;

-- The settings and the profile of a completed onboarding (BAR-19 plan S14). They select the user
-- by the seed's own id, never by its address: a person who signed up as `demo@barras.test` before
-- the seeds ran holds another id, so their account keeps no profile, and no row is inserted
-- for an id that does not exist. The times are fixed, so that every reset makes the same rows.
INSERT INTO barras.user_settings (user_id, display_currency, language, onboarding_last_step,
                                  onboarding_completed_at, tours_seen, created_at, updated_at)
SELECT id, 'COP', NULL, 7, '2026-12-16 12:00:00+00', '{}', '2026-12-16 12:00:00+00',
       '2026-12-16 12:00:00+00'
FROM barras.users WHERE id = '01a26cb3-0000-7000-8000-00000000de30'
ON CONFLICT (user_id) DO NOTHING;

-- The plan `balanced` keeps its split of today, 60, 25 and 15, as a save of the step would.
INSERT INTO barras.financial_profiles (user_id, cryptos, stock_interest, institutions,
                                       income_currency, net_income, gross_income,
                                       fixed_expense_kinds, fixed_expenses_currency,
                                       fixed_expenses_total, budget_plan, spending_percent,
                                       saving_percent, investing_percent, goals, created_at,
                                       updated_at)
SELECT id, ARRAY['btc', 'eth'], 'interested', ARRAY['bancolombia', 'nequi', 'binance'],
       'COP', 4500000.00, 5200000.00,
       ARRAY['housing', 'utilities', 'transport'], 'COP',
       2100000.00, 'balanced', 60,
       25, 15, ARRAY['save_for_goal', 'grow_money'], '2026-12-16 12:00:00+00',
       '2026-12-16 12:00:00+00'
FROM barras.users WHERE id = '01a26cb3-0000-7000-8000-00000000de30'
ON CONFLICT (user_id) DO NOTHING;
