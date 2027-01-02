-- What a person on Pro asked to be told: that an instrument reached a price (BAR-53 spec §3.11,
-- §3.18; BAR-57 plan R3, R6, R7, R9).

CREATE TABLE barras.price_alerts (
    -- The one the app gives, which `record_claims` keeps from making a second alert.
    id uuid PRIMARY KEY,
    -- The person's account deleted takes the row along (BAR-112).
    user_id uuid NOT NULL REFERENCES barras.users (id) ON DELETE CASCADE,
    -- An instrument is never deleted, only delisted, so the reference needs neither a cascade nor an
    -- index of its own.
    instrument_id uuid NOT NULL REFERENCES barras.instruments (id),
    -- In the currency of the instrument.
    price numeric(38, 18) NOT NULL CHECK (price > 0),
    -- Whether the price is reached by rising to it or by falling, told from the quote of when the
    -- alert was turned on.
    direction text NOT NULL CHECK (direction IN ('above', 'below')),
    state text NOT NULL CHECK (state IN ('waiting', 'fired')),
    -- When it was last turned on, by the clock of the use case: only the minutes from then on may fire
    -- it, and a batch of the job that read an earlier one fires nothing.
    turned_on_at timestamptz NOT NULL,
    fired_at timestamptz,
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    -- One that waits has not fired since it was turned on, and one that fired says when.
    CONSTRAINT price_alerts_fired_check CHECK ((state = 'fired') = (fired_at IS NOT NULL))
);

-- Serves the alerts of a person, the newest first, their counts, and the cascade that deletes a
-- person's rows (BAR-112 plan S14). The limits are no constraint here: the repository counts them
-- under the person's lock.
CREATE INDEX price_alerts_user_id_created_at_id_idx
    ON barras.price_alerts (user_id, created_at DESC, id DESC);

-- Serves the job that fires them, which asks for the ones that wait, by instrument and by the minute
-- each is looked at from. Partial, so that the fired ones, which only rest, never weigh on it.
CREATE INDEX price_alerts_waiting_idx
    ON barras.price_alerts (instrument_id, turned_on_at)
    WHERE state = 'waiting';

COMMENT ON TABLE barras.price_alerts IS
    'The price alerts of a person on Pro: at most 50 that wait, and 200 with the fired ones.';
