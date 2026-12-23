-- The instruments each person starred (BAR-32 spec §3.12, §3.21; BAR-36 plan, task 3).

CREATE TABLE barras.favorites (
    -- The person's account deleted takes the row along (BAR-112).
    user_id uuid NOT NULL REFERENCES barras.users (id) ON DELETE CASCADE,
    -- An instrument is never deleted, only delisted, and a delisted favourite stays until the person
    -- removes it, so the reference needs neither a cascade nor an index of its own.
    instrument_id uuid NOT NULL REFERENCES barras.instruments (id),
    -- When the person starred it, by the clock of the use case, never the database's `now()`.
    created_at timestamptz NOT NULL,
    -- A person stars an instrument once. The key serves the count, whether one is starred, and the
    -- cascade that deletes a person's rows (BAR-112 plan S14). The limit of 50 is no constraint
    -- here: the repository counts them under the person's lock.
    PRIMARY KEY (user_id, instrument_id)
);

-- Serves Favoritos, the newest star first.
CREATE INDEX favorites_user_id_created_at_idx ON barras.favorites (user_id, created_at DESC);

COMMENT ON TABLE barras.favorites IS
    'The instruments a person starred, at most 50, one row per person and instrument.';
