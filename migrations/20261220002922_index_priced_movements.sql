-- The price an investment had at the end of a past day, which Home compares its last price with
-- (BAR-22 spec §3.11; BAR-26 plan S3). Partial, since a dividend, a deposit, a withdrawal and
-- interest carry no unit price: an investment with thousands of them after its last price would
-- otherwise have each read of Home walk past them all.
CREATE INDEX investment_movements_priced_idx
    ON barras.investment_movements (investment_id, occurred_at, id)
    WHERE unit_price IS NOT NULL;
