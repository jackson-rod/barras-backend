-- The trends (BAR-32 spec §3.11, §3.21; BAR-38 plan R5, R6): the last ranking of the instruments by
-- what is happening to them, the same for everyone, and the ranking of each hour, for the history
-- of the trends (BAR-56). Only barras-ingest writes them: the job `trend_scores` every minute, and
-- `prune_market_bars`, which deletes the hours after 400 days.

CREATE TABLE barras.trends (
    -- An instrument is never deleted, so its trend needs no cascade.
    instrument_id uuid PRIMARY KEY REFERENCES barras.instruments (id),
    score smallint NOT NULL CHECK (score BETWEEN 0 AND 100),
    -- Postgres checks a unique index row by row, so an UPDATE that swaps two ranks would fail: each
    -- run deletes the ranking and inserts its own, in one transaction (R5).
    rank smallint NOT NULL UNIQUE CHECK (rank >= 1),
    -- The codes of markets' `TrendReason`, as a CHECK rather than an enum type, for the reason
    -- `user_settings.language` gives. Empty when nothing notable happened. A null inside is refused
    -- too, since no array contains one.
    reasons text[] NOT NULL
        CHECK (reasons <@ ARRAY['PRICE_UP', 'PRICE_DOWN', 'VOLUME_SURGE', 'IN_THE_NEWS']),
    -- The run's time, by the use case's clock, the same in every row.
    computed_at timestamptz NOT NULL
);

CREATE TABLE barras.trend_history (
    instrument_id uuid NOT NULL REFERENCES barras.instruments (id),
    -- The start of the hour whose first run that ended well this is (R6).
    hour timestamptz NOT NULL CHECK (extract(epoch FROM hour) % 3600 = 0),
    score smallint NOT NULL CHECK (score BETWEEN 0 AND 100),
    rank smallint NOT NULL CHECK (rank >= 1),
    -- Serves the history of one instrument; and, by a skip scan, one step for each instrument, what
    -- asks by the hour alone: whether it is written, every minute, and which hours to prune.
    PRIMARY KEY (instrument_id, hour)
);

COMMENT ON TABLE barras.trends IS
    'The last ranking of the instruments by what is happening to them, one row per instrument ranked, replaced whole every minute. Only barras-ingest writes it.';
COMMENT ON COLUMN barras.trends.reasons IS
    'What happened to the instrument, by code, never what to do about it.';
COMMENT ON COLUMN barras.trends.computed_at IS
    'When the run that ranked the instruments did so, the same in every row.';
COMMENT ON TABLE barras.trend_history IS
    'The place of each instrument in the ranking of each hour, kept 400 days. Only barras-ingest writes it.';
COMMENT ON COLUMN barras.trend_history.hour IS
    'The start of the hour, whose first run that ended well gave the ranking.';
