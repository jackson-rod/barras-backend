-- The lists of instruments a person on Pro names and orders (BAR-53 spec §3.10, §3.18; BAR-57 plan
-- R2).

CREATE TABLE barras.watchlists (
    -- The one the app gives, which `record_claims` keeps from making a second list.
    id uuid PRIMARY KEY,
    -- The person's account deleted takes the row along (BAR-112).
    user_id uuid NOT NULL REFERENCES barras.users (id) ON DELETE CASCADE,
    -- The whole rule of the domain's `WatchlistName` is the repository's to hold; the length alone is
    -- held here too.
    name text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 40),
    -- By the clock of the use case, never the database's `now()`.
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL
);

-- Serves the lists of a person, the oldest first, their count, and the cascade that deletes a
-- person's rows (BAR-112 plan S14). The limit of 10 is no constraint here: the repository counts
-- them under the person's lock.
CREATE INDEX watchlists_user_id_created_at_id_idx ON barras.watchlists (user_id, created_at, id);

CREATE TABLE barras.watchlist_items (
    watchlist_id uuid NOT NULL REFERENCES barras.watchlists (id) ON DELETE CASCADE,
    -- Where the instrument goes in the list, from 1.
    position smallint NOT NULL CHECK (position BETWEEN 1 AND 50),
    -- An instrument is never deleted, only delisted, and a delisted one stays until the person
    -- removes it, so the reference needs neither a cascade nor an index of its own.
    instrument_id uuid NOT NULL REFERENCES barras.instruments (id),
    -- Serves the reading in order, and the cascade from the list.
    PRIMARY KEY (watchlist_id, position),
    -- A list holds an instrument once.
    UNIQUE (watchlist_id, instrument_id)
);

COMMENT ON TABLE barras.watchlists IS
    'The lists of instruments a person on Pro made, at most 10 a person.';
COMMENT ON TABLE barras.watchlist_items IS
    'The instruments of each list, at most 50, in the order the person chose.';
