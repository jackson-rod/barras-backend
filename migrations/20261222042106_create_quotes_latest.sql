-- The latest quote of each instrument (BAR-32 spec §3.21; BAR-34 plan S1), which the feed of
-- barras-ingest writes every 5 seconds for the instruments that changed, and the routes read.

CREATE TABLE barras.quotes_latest (
    -- One row per instrument. An instrument is never deleted, so its quote needs no cascade.
    instrument_id uuid PRIMARY KEY REFERENCES barras.instruments (id),
    -- Markets' `MarketPrice`, in the instrument's currency: what `numeric(38,18)` and
    -- `rust_decimal` both hold exactly, never a float (ADR-0008; R12).
    price numeric(38, 18) NOT NULL CHECK (price > 0),
    -- A signed percent, at 2 places.
    change_24h numeric(38, 18) NOT NULL,
    high_24h numeric(38, 18) NOT NULL,
    low_24h numeric(38, 18) NOT NULL,
    volume_24h numeric(38, 18) NOT NULL,
    quote_volume_24h numeric(38, 18) NOT NULL,
    -- When the source last vouched for the figures: a write older than it changes nothing.
    at timestamptz NOT NULL
);

COMMENT ON TABLE barras.quotes_latest IS
    'The latest quote of each instrument, over 24 hours. Only barras-ingest writes it.';
COMMENT ON COLUMN barras.quotes_latest.change_24h IS
    'How much the price moved over 24 hours, in percent, signed.';
COMMENT ON COLUMN barras.quotes_latest.volume_24h IS
    'What traded over 24 hours, in the base, such as bitcoins.';
COMMENT ON COLUMN barras.quotes_latest.quote_volume_24h IS
    'What traded over 24 hours, in the instrument''s currency.';
COMMENT ON COLUMN barras.quotes_latest.at IS
    'When the source last vouched for the figures.';
