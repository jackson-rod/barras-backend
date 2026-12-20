-- The pesos per unit of the demo user's currencies and of the two others Home shows, on each of the
-- 35 days before the one the seeds run on (BAR-22 spec §3.20; BAR-25 plan S7), so that a fresh
-- local database converts every snapshot the next seed writes. Local development data alone: seeds
-- never reach production (ADR-0030).
-- The days follow the run's, in Bogotá, as the jobs' do: with fixed days, no change could be read a
-- month later. So two resets on two days differ, and a run on a later day adds the days since.
-- The figures are invented, near those of mid-December 2026, and each moves a little every day, so
-- that no change is 0. They carry the codes of the sources that the table's CHECK allows.
-- A rate the jobs stored stays. The TRM's job replaces the seeded dollars of the days it reads
-- again, while the seeded euros and bolívares stay: their job writes the day of its run alone.
WITH today AS (
    SELECT (now() AT TIME ZONE 'America/Bogota')::date AS day
)
INSERT INTO barras.fx_rates (currency, valid_on, cop_per_unit, source, fetched_at)
SELECT rate.currency, today.day - back, rate.latest - rate.step * back, rate.source,
       '2026-12-16 12:00:00+00'
FROM today
CROSS JOIN generate_series(1, 35) AS back
CROSS JOIN (VALUES
    ('USD', 3459.43, 2.15, 'datos_gov_co'),
    ('EUR', 3706.390600, 1.80, 'open_er_api'),
    ('VES', 3.677251, -0.012, 'open_er_api')
) AS rate (currency, latest, step, source)
ON CONFLICT (currency, valid_on) DO NOTHING;
