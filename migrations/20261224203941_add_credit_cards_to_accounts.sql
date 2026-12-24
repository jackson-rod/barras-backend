-- A credit card is a kind of account, whose balance below 0 is what the person owes on it
-- (ADR-0055; BAR-114 plan R9). The list is wider than the one it replaces, so every row there is
-- already passes. That a card alone takes a balance below 0 written by hand stays a rule of the
-- module, `AccountKind::takes`: no CHECK can tell what a person wrote from what the account's
-- transactions leave. A card names an institution, as `accounts_institution_fits_kind_check` asks
-- of every kind but cash.

ALTER TABLE barras.accounts
    DROP CONSTRAINT accounts_kind_check,
    -- The codes of `AccountKind` (ADR-0042).
    ADD CONSTRAINT accounts_kind_check
        CHECK (kind IN ('bank', 'exchange', 'broker', 'cash', 'credit_card'));

COMMENT ON COLUMN barras.accounts.institution IS
    'The bank, exchange or broker that holds the account, or that issued the card, a code of Institution; null for cash alone.';
