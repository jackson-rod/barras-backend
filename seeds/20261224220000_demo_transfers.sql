-- The demo user's credit card, with what they owed the day they added it, a purchase on it and a
-- payment of it from their savings; and shares bought with money of those savings (BAR-114 plan R2,
-- R5, R9), so that a fresh local database shows a debt and the three kinds of item in Home's latest
-- activity. Local development data alone: seeds never reach production (ADR-0030); every amount is
-- made up.
-- They select the user by the seed's own id, never by its address, as the user's settings do.
--
-- Each is dated from the start of the month the seeds run in, in Bogotá, and none later than the run,
-- as the transactions of the seed before this one, which they follow; the ids are in the order of
-- the dates, those of two kinds included.
--
-- No seed runs the use case, so what each write stores is written here: the card's balance is its
-- opening one less the purchase plus the payment, and the shares are what their buy gives. The
-- savings keep their balance, and their opening one rises by what left them; `int_seed` adds it all
-- up. The debt is what the shares are worth, so that Home's total is the one the snapshots lead to.
--
-- Everything follows the card's insertion, so that `just db-seed` can run again: with the card there
-- already, nothing is written, and what was deleted since stays deleted.
WITH card AS (
    INSERT INTO barras.accounts (id, user_id, name, kind, institution, currency, balance,
                                 opening_balance, created_at, updated_at)
    SELECT '01a26cb3-0000-7000-8000-0000000ac004', id, 'Credit card', 'credit_card', 'bancolombia',
           'COP', -124300.00, -134400.00, '2026-12-16 12:00:00+00', '2026-12-16 12:00:00+00'
    FROM barras.users WHERE id = '01a26cb3-0000-7000-8000-00000000de30'
    ON CONFLICT (id) DO NOTHING
    RETURNING id, user_id
), paying AS (
    UPDATE barras.accounts AS savings
    SET opening_balance = coalesce(savings.opening_balance, savings.balance) + 200000.00 + 124300.00
    FROM card
    WHERE savings.id = '01a26cb3-0000-7000-8000-0000000ac001' AND savings.user_id = card.user_id
    RETURNING savings.id, savings.user_id
), month AS (
    SELECT date_trunc('month', now() AT TIME ZONE 'America/Bogota') AS start
), dated AS (
    SELECT least((start + interval '13 days 19:20') AT TIME ZONE 'America/Bogota', now())
               AS purchased_at,
           least((start + interval '15 days 08:30') AT TIME ZONE 'America/Bogota', now()) AS paid_at,
           least((start + interval '16 days 10:05') AT TIME ZONE 'America/Bogota', now())
               AS bought_at
    FROM month
), purchase AS (
    INSERT INTO barras.transactions (id, user_id, account_id, kind, amount, category_code,
                                     occurred_at, note, created_at, updated_at)
    SELECT '01a26cb3-0000-7000-8000-0000000d0009', card.user_id, card.id, 'expense', 189900.00,
           'leisure', purchased_at, NULL, purchased_at, purchased_at
    FROM card CROSS JOIN dated
), payment AS (
    INSERT INTO barras.transfers (id, user_id, from_account_id, to_account_id, sent, received,
                                  occurred_at, note, created_at)
    SELECT '01a26cb3-0000-7000-8000-0000000e0001', card.user_id, paying.id, card.id, 200000.00,
           200000.00, paid_at, 'Card payment', paid_at
    FROM card CROSS JOIN paying CROSS JOIN dated
), shares AS (
    INSERT INTO barras.investments (id, user_id, name, class, institution, currency, quantity,
                                    last_price, value, created_at, updated_at)
    SELECT '01a26cb3-0000-7000-8000-0000000b0004', user_id, 'ISA', 'stocks', 'trii', 'COP', 5,
           24860.00, 124300.00, '2026-12-16 12:00:00+00', '2026-12-16 12:00:00+00'
    FROM card
    RETURNING id, user_id
)
INSERT INTO barras.investment_movements (id, investment_id, user_id, kind, occurred_at, quantity,
                                         unit_price, amount, account_id, account_amount, created_at)
SELECT '01a26cb3-0000-7000-8000-0000000f0001', shares.id, shares.user_id, 'buy', bought_at, 5,
       24860.00, NULL, paying.id, 124300.00, bought_at
FROM shares CROSS JOIN paying CROSS JOIN dated;
