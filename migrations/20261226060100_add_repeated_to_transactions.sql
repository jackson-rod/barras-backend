-- Whether a repetition recorded the transaction (BAR-43 spec §3.15, §3.17). The default is constant,
-- so Postgres keeps it in the catalog and rewrites no row, and the code before this one, which names
-- no `repeated`, keeps recording ones made by hand (ADR-0030).

ALTER TABLE barras.transactions
    ADD COLUMN repeated boolean NOT NULL DEFAULT false;

COMMENT ON COLUMN barras.transactions.repeated IS
    'Whether the job recorded it, a month of what its person asked to repeat; false for one made by hand, the first of a repetition included.';
