-- The official figures and the banks' rates of a fresh local database (BAR-39 plan, task 6): 24
-- months of inflation and of unemployment, so that Lite, which gets 12, is told there are more, and
-- one cut of each bank the provider knows. Local development data alone: seeds never reach
-- production (ADR-0030).
-- Every figure and every rate is invented, and round: none is DANE's, nor what a bank pays.
-- The dates go back from the run's Bogotá day. The months end with the one before it. The cut is 11
-- days old: `bank_rates` reads the last 10, so a cut it stores of a bank's product is newer and shows
-- in its place. That job has no switch: beside its rates, the invented ones of a product it finds no
-- cut of, as Scotiabank Colpatria's, show until they are more than 30 days old (R10).
-- A series with a month kept already gets none, and neither do the banks with a rate kept already,
-- so that `just db-seed` can run again and an invented figure never lands among those of a source.
-- With `oecd` switched on, `indicators_oecd` reads the whole history each day, and its months take the
-- place of the invented ones; one newer than the source's newest shows until the source has it.
INSERT INTO barras.indicator_observations (series_code, period, value, fetched_at)
SELECT demo.series_code,
       (date_trunc('month', now() AT TIME ZONE 'America/Bogota')
        - make_interval(months => month.back::int))::date,
       month.value, now()
FROM (VALUES
    -- The newest month first, a line a year.
    ('inflation', ARRAY[
        5.5, 5.4, 5.4, 5.3, 5.2, 5.1, 5.0, 5.1, 5.2, 5.3, 5.3, 5.2,
        5.3, 5.5, 5.8, 6.1, 6.5, 6.9, 7.1, 7.2, 7.4, 7.8, 8.3, 9.0]),
    -- It falls through a year and jumps at the start of the next, as unemployment does each January,
    -- though here the month of the jump depends on the run's.
    ('unemployment', ARRAY[
        8.5, 8.6, 8.8, 9.0, 9.1, 9.2, 9.1, 9.3, 9.6, 10.2, 11.5, 9.0,
        8.8, 9.0, 9.2, 9.5, 9.7, 10.0, 10.1, 10.4, 10.9, 11.4, 12.5, 9.8])
) AS demo (series_code, newest_first)
CROSS JOIN LATERAL unnest(demo.newest_first) WITH ORDINALITY AS month (value, back)
WHERE NOT EXISTS (
    SELECT FROM barras.indicator_observations AS kept WHERE kept.series_code = demo.series_code
);

WITH term AS (
    -- The terms of indicators' `CDT_TERMS`, in its order.
    SELECT * FROM unnest(
        ARRAY[30, 31, 45, 60, 61, 90, 91, 120, 121, 180, 181, 360, 361]::smallint[],
        ARRAY[30, 44, 45, 60, 89, 90, 119, 120, 179, 180, 359, 360, NULL]::smallint[]
    ) WITH ORDINALITY AS term (min_days, max_days, place)
),
bank AS (
    -- The rate of the savings, then those of the CDTs, one for each term, NULL where the bank took
    -- none. Nequi and RappiPay issue no CDT.
    SELECT * FROM (VALUES
        ('bancolombia', 0.1, ARRAY[
            4.0, 4.2, NULL, 5.0, 5.5, 7.5, 7.6, 8.0, 8.1, 8.5, 8.6, 9.0, 9.1]),
        ('davivienda', 0.2, ARRAY[
            4.1, 4.3, 4.5, 5.2, 5.6, 7.6, 7.8, 8.1, 8.2, 8.7, 8.8, 9.1, 9.2]),
        ('banco_de_bogota', 0.3, ARRAY[
            4.2, NULL, NULL, 5.1, 5.7, 7.7, 7.9, 8.2, 8.3, 8.8, 8.9, 9.2, 9.3]),
        ('bbva', 0.1, ARRAY[
            NULL, NULL, NULL, 5.0, NULL, 7.4, 7.5, NULL, 8.0, 8.6, 8.7, 9.0, NULL]),
        ('scotiabank_colpatria', 0.5, ARRAY[
            4.0, NULL, NULL, 5.3, NULL, 7.8, NULL, 8.3, 8.4, 8.9, NULL, 9.3, 9.4]),
        ('nu', 8.5, ARRAY[
            NULL, NULL, NULL, NULL, NULL, 9.0, 9.1, 9.3, 9.4, 9.8, 9.9, 10.0, 10.1]),
        ('nequi', 0.4, NULL),
        ('lulo_bank', 8.0, ARRAY[
            NULL, NULL, NULL, 8.0, 8.1, 9.2, 9.3, 9.5, 9.6, 10.0, 10.1, 10.2, 10.3]),
        ('rappipay', 9.0, NULL)
    ) AS bank (institution, savings, cdts)
),
paid AS (
    SELECT institution, 'savings' AS product, 0::smallint AS min_days, NULL::smallint AS max_days,
           savings AS rate
    FROM bank
    UNION ALL
    SELECT bank.institution, 'cdt', term.min_days, term.max_days, bank.cdts[term.place]
    FROM bank CROSS JOIN term
)
INSERT INTO barras.bank_rates (institution, product, min_days, max_days, rate, cut_date)
SELECT institution, product, min_days, max_days, rate,
       (now() AT TIME ZONE 'America/Bogota')::date - 11
FROM paid
WHERE rate IS NOT NULL AND NOT EXISTS (SELECT FROM barras.bank_rates);
