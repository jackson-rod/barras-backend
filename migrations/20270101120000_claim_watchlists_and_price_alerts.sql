-- Lists and price alerts join the records that are made once under the id the app gives them
-- (ADR-0056; BAR-57 plan R5). The codes are those of the kernel's `RecordKind`.
--
-- Widened, so every row there is passes it, and the code that runs before this release, which writes
-- the first seven alone, goes on. Added NOT VALID, which checks new rows alone, so that the lock that
-- stops every write lasts no longer than the change: the last migration of these validates it, under one
-- that stops none.
ALTER TABLE barras.record_claims
    DROP CONSTRAINT record_claims_kind_check,
    ADD CONSTRAINT record_claims_kind_check CHECK (
        kind IN (
            'transaction', 'transfer', 'movement', 'account', 'investment', 'goal', 'contribution',
            'watchlist', 'price_alert'
        )
    ) NOT VALID;

COMMENT ON COLUMN barras.record_claims.kind IS
    'What was made: a transaction, a transfer, a movement of an investment, an account, an investment, a goal, a contribution to one, whose move is two, a list of instruments or a price alert.';
