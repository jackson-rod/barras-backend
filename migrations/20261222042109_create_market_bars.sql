-- The price bars of each instrument (BAR-32 spec §3.6, §3.21; BAR-34 plan S1), which barras-ingest
-- writes, the minutes from its feed and the hours and the days from the job `market_bars`, and the
-- charts read. The job `prune_market_bars` deletes the minutes after 30 days and the hours after 2
-- years; the days stay.
--
-- One table, not partitioned: some 3 million rows, while a partition a month would need a
-- migration a month, since barras_ingest owns no table (§3.6).

CREATE TABLE barras.market_bars (
    -- An instrument is never deleted, so its bars need no cascade.
    instrument_id uuid NOT NULL REFERENCES barras.instruments (id),
    -- The codes of markets' `BarInterval`, as a CHECK rather than an enum type, for the reason
    -- `user_settings.language` gives.
    interval text NOT NULL CHECK (interval IN ('1m', '1h', '1d')),
    -- A bar of a day starts at Bogotá's midnight, 05:00 UTC.
    starts_at timestamptz NOT NULL,
    -- In the instrument's currency.
    open numeric(38, 18) NOT NULL,
    high numeric(38, 18) NOT NULL,
    low numeric(38, 18) NOT NULL,
    close numeric(38, 18) NOT NULL,
    volume numeric(38, 18) NOT NULL CHECK (volume >= 0),
    -- Every read is of one instrument's bars of one interval in a range of time, so the key serves
    -- them all, and the table has no other index: each would cost every write.
    PRIMARY KEY (instrument_id, interval, starts_at),
    -- The rule of markets' `Bar::new`. Named, since it spans four columns.
    CONSTRAINT market_bars_range_check
        CHECK (low <= open AND open <= high AND low <= close AND close <= high)
);

COMMENT ON TABLE barras.market_bars IS
    'What each instrument''s price did in each minute, hour and Bogotá day. Only barras-ingest writes it.';
COMMENT ON COLUMN barras.market_bars.interval IS
    'How long the bar lasts: 1m, 1h or 1d.';
COMMENT ON COLUMN barras.market_bars.volume IS
    'What traded in the interval, in the base, such as bitcoins.';
