-- The pesos one unit of each currency other than COP is worth on a Bogotá day, and the source
-- that gave it, one row per currency and day (BAR-22 spec §3.6, §3.20; BAR-21 plan S6). The jobs
-- `fx_trm` and `fx_pairs` write it, and a run done twice rewrites the same rows. The rate in force
-- on a day is that of the latest row at or before it.

CREATE TABLE barras.fx_rates (
    -- Only a currency of the list, and never COP: a peso is worth one peso, so a row of it could
    -- only disagree with that.
    currency text NOT NULL REFERENCES barras.currencies (code) CHECK (currency <> 'COP'),
    -- The Bogotá day the rate is valid on.
    valid_on date NOT NULL,
    -- `CopPerUnit`'s rule: a rate is above zero. Its other two, at most 6 decimals and under
    -- 10^14, are the column's type. `NaN` is named: Postgres ranks it above every number, so
    -- `> 0` alone would let it in.
    cop_per_unit numeric(20,6) NOT NULL CHECK (cop_per_unit > 0 AND cop_per_unit <> 'NaN'),
    -- The codes of `RateSource`, as a CHECK rather than an enum type: a value of an enum type can
    -- never be dropped, while a CHECK is replaced in one migration.
    source text NOT NULL CHECK (source IN ('datos_gov_co', 'open_er_api')),
    -- When the job fetched it, by the kernel's clock.
    fetched_at timestamptz NOT NULL,
    -- One rate per currency and day, which a job's upsert is keyed by. Its index also serves the
    -- rate in force: the latest row at or before a day is one step back in it.
    PRIMARY KEY (currency, valid_on)
);
