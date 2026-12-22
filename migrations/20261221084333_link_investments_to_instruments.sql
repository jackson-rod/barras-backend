-- The instrument of markets' catalog an investment follows, which its form may name (BAR-32 spec
-- §3.21; BAR-33 plan R8, S6). Null for the rows there are already, for a bank product, which
-- follows no instrument, and for an investment its person links to none. New and null, so the
-- running code reads and writes the table as before (ADR-0030: expand).

ALTER TABLE barras.investments
    -- No foreign key to barras.instruments: markets owns that table, and a key would tie the two
    -- modules' migrations (ADR-0003). Capital checks the link through its port when it is written,
    -- and an instrument is never deleted, so a link to one that markets delists stays valid.
    ADD COLUMN instrument_id uuid NULL;

COMMENT ON COLUMN barras.investments.instrument_id IS
    'The id of the instrument of barras.instruments the investment follows; null for none.';

-- Partial: most investments follow no instrument, so the index holds only those that do, found by
-- the instrument they follow.
CREATE INDEX investments_instrument_id_idx
    ON barras.investments (instrument_id)
    WHERE instrument_id IS NOT NULL;
