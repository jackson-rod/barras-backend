-- The official figures and the rates of the banks (BAR-32 spec §3.13, §3.21; BAR-39 plan R2b, R5 to
-- R7), the same for everyone. The migrations alone write the series; the jobs of barras-ingest write
-- the rest: `indicators_oecd`, `bank_rates`, and `prune_market_bars`, which deletes the cuts after
-- 400 days.

CREATE TABLE barras.indicator_series (
    -- The codes of indicators' `Series`.
    code text PRIMARY KEY,
    unit text NOT NULL CHECK (unit IN ('percent')),
    -- The provider the job reads it from, by its name.
    source text NOT NULL
);

INSERT INTO barras.indicator_series (code, unit, source) VALUES
    ('inflation', 'percent', 'oecd'),
    ('unemployment', 'percent', 'oecd');

CREATE TABLE barras.indicator_observations (
    series_code text NOT NULL REFERENCES barras.indicator_series (code),
    -- A month, by its first day.
    period date NOT NULL CHECK (extract(day FROM period) = 1),
    -- The range of indicators' `Percent`, which rounds each value to 2 decimals.
    value numeric(12, 4) NOT NULL CHECK (value BETWEEN -100 AND 1000),
    fetched_at timestamptz NOT NULL,
    PRIMARY KEY (series_code, period)
);

CREATE TABLE barras.bank_rates (
    -- A code of the kernel's `Institution`, whose list lives in the code, with no table (ADR-0042).
    institution text NOT NULL,
    -- The codes of indicators' `BankProduct`, as a CHECK rather than an enum type, for the reason
    -- `user_settings.language` gives.
    product text NOT NULL CHECK (product IN ('savings', 'cdt')),
    -- The shortest and the longest term, in days: 0 and none for savings, which have no term, and no
    -- longest for the CDTs that have no end.
    min_days smallint NOT NULL CHECK ((product = 'savings') = (min_days = 0) AND min_days >= 0),
    max_days smallint CHECK (max_days IS NULL OR (product = 'cdt' AND max_days >= min_days)),
    rate numeric(8, 4) NOT NULL CHECK (rate > 0 AND rate <= 100),
    cut_date date NOT NULL,
    -- The cut stands before the term, so that the latest cut of a bank's product is one step in it.
    PRIMARY KEY (institution, product, cut_date, min_days)
);

COMMENT ON TABLE barras.indicator_series IS
    'The official figures Barras keeps, each a number a month. Only the migrations write it.';
COMMENT ON TABLE barras.indicator_observations IS
    'The value of each series in each month, which a later run replaces, since DANE revises. Only barras-ingest writes it.';
COMMENT ON COLUMN barras.indicator_observations.period IS
    'The first day of the month.';
COMMENT ON TABLE barras.bank_rates IS
    'What each bank reported it paid for its savings and its CDTs, on the day of each cut, kept 400 days. Only barras-ingest writes it.';
COMMENT ON COLUMN barras.bank_rates.rate IS
    'An effective annual percent: for savings, of the money already there, not an offer.';
