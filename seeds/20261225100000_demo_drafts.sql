-- The demo user's drafts, so that a fresh local database shows what waits for a person to confirm
-- it: a receipt read whole, in the account they picked, and one whose total could not be told
-- (BAR-49 plan). Local development data alone: seeds never reach production (ADR-0030); every shop
-- and amount is made up.
-- They select the user by the seed's own id, never by its address, as the user's settings do. No
-- receipt has these fingerprints, which are no digest under a key.
--
-- `just db-seed` can run again: with any draft there already, a closed one too, nothing is written,
-- so one that was confirmed or discarded since does not come back.
INSERT INTO barras.transaction_drafts
    (id, user_id, source, state, fingerprint, account_id, kind, amount, currency, occurred_at,
     merchant, created_at)
SELECT draft.id, account.user_id, 'receipt', 'ready', sha256(draft.id::text::bytea),
       CASE WHEN draft.is_picked THEN account.id END, 'expense', draft.amount, 'COP',
       now() - draft.ago, draft.merchant, now() - draft.ago + interval '10 minutes'
FROM barras.accounts AS account
CROSS JOIN (
    VALUES
        ('01a26cb3-0000-7000-8000-0000000df001'::uuid, true, 48900.00, 'Mercado La Esquina',
         interval '1 hour'),
        ('01a26cb3-0000-7000-8000-0000000df002', false, NULL, 'Panadería El Trigal',
         interval '2 days')
) AS draft (id, is_picked, amount, merchant, ago)
WHERE account.id = '01a26cb3-0000-7000-8000-0000000ac001'
  AND account.user_id = '01a26cb3-0000-7000-8000-00000000de30'
  AND account.archived_at IS NULL
  AND NOT EXISTS (
      SELECT FROM barras.transaction_drafts AS held WHERE held.user_id = account.user_id
  );
