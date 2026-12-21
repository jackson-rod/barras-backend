-- The listed instruments the demo user's investments follow (BAR-33 plan, Task 6): its Bitcoin,
-- a crypto in USD, follows BTC-USD, and its Ecopetrol, a stock in COP, follows ECOPETROL, each of
-- its class and its currency, as the use case asks; its CDT, of a bank, follows none. Local
-- development data alone, as the demo user's other seeds (ADR-0030). The instruments are those the
-- migrations list, by their fixed ids.
--
-- An investment that follows an instrument already is left as it is, so that `just db-seed` can run
-- again and a link the person changed stays theirs.
UPDATE barras.investments AS investment
SET instrument_id = link.instrument_id
FROM (VALUES
    ('01a26cb3-0000-7000-8000-0000000b0001'::uuid, '01a295e5-e000-7000-8000-0000000a0001'::uuid),
    ('01a26cb3-0000-7000-8000-0000000b0002', '01a295e5-e000-7000-8000-0000000a0106')
) AS link (investment_id, instrument_id)
WHERE investment.id = link.investment_id
  AND investment.instrument_id IS NULL;
