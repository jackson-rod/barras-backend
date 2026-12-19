-- The demo user's investments and their movements (BAR-22 spec §3.20; BAR-24 plan, Task 8): a
-- crypto in USD, a stock in COP and a CDT in COP. Local development data alone, as the demo
-- user's other seeds (ADR-0030); every price and amount is made up. The ids are fixed UUID v7,
-- those of the movements in the order of their dates, and the rows were recorded at the seeds'
-- fixed time, so that every reset makes the same rows. They select the user by the seed's own id,
-- never by its address, as the user's settings do.
--
-- No seed runs the use case, so each investment's quantity, last price and value are written here
-- as its movements give them; `int_seed` replays the movements and compares.
--
-- An investment that exists is skipped, so that `just db-seed` can run again, and its movements
-- with it: one deleted since would come back under figures that no longer count it.
WITH opened AS (
    INSERT INTO barras.investments (id, user_id, name, class, institution, currency, quantity,
                                    last_price, value, created_at, updated_at)
    SELECT investment.id, users.id, investment.name, investment.class, investment.institution,
           investment.currency, investment.quantity, investment.last_price, investment.value,
           '2026-12-16 12:00:00+00', '2026-12-16 12:00:00+00'
    FROM barras.users
    CROSS JOIN (VALUES
        ('01a26cb3-0000-7000-8000-0000000b0001'::uuid, 'BTC', 'crypto', 'binance', 'USD',
         0.006, 88147.50, 528.89),
        ('01a26cb3-0000-7000-8000-0000000b0002', 'Ecopetrol', 'stocks', 'trii', 'COP',
         350, 1985.00, 694750.00),
        ('01a26cb3-0000-7000-8000-0000000b0003', 'CDT Bancolombia', 'bank', 'bancolombia', 'COP',
         2042953.34, 1, 2042953.34)
    ) AS investment (id, name, class, institution, currency, quantity, last_price, value)
    WHERE users.id = '01a26cb3-0000-7000-8000-00000000de30'
    ON CONFLICT (id) DO NOTHING
    RETURNING id, user_id
)
INSERT INTO barras.investment_movements (id, investment_id, user_id, kind, occurred_at, quantity,
                                         unit_price, amount, created_at)
SELECT movement.id, opened.id, opened.user_id, movement.kind, movement.occurred_at,
       movement.quantity, movement.unit_price, movement.amount, '2026-12-16 12:00:00+00'
FROM opened
JOIN (VALUES
    ('01a26cb3-0000-7000-8000-0000000c0001'::uuid, '01a26cb3-0000-7000-8000-0000000b0002'::uuid,
     'buy', '2026-02-12 10:15:00-05'::timestamptz, 200, 2050.00, NULL),
    ('01a26cb3-0000-7000-8000-0000000c0002', '01a26cb3-0000-7000-8000-0000000b0001',
     'buy', '2026-03-10 19:40:00-05', 0.005, 68400.00, NULL),
    ('01a26cb3-0000-7000-8000-0000000c0003', '01a26cb3-0000-7000-8000-0000000b0002',
     'buy', '2026-05-20 11:05:00-05', 150, 1985.00, NULL),
    ('01a26cb3-0000-7000-8000-0000000c0004', '01a26cb3-0000-7000-8000-0000000b0003',
     'deposit', '2026-06-10 09:30:00-05', NULL, NULL, 2000000.00),
    ('01a26cb3-0000-7000-8000-0000000c0005', '01a26cb3-0000-7000-8000-0000000b0001',
     'buy', '2026-06-18 20:10:00-05', 0.004, 71250.50, NULL),
    ('01a26cb3-0000-7000-8000-0000000c0006', '01a26cb3-0000-7000-8000-0000000b0002',
     'dividend', '2026-06-26 08:00:00-05', NULL, NULL, 38500.00),
    ('01a26cb3-0000-7000-8000-0000000c0007', '01a26cb3-0000-7000-8000-0000000b0003',
     'interest', '2026-09-08 09:30:00-05', NULL, NULL, 42953.34),
    ('01a26cb3-0000-7000-8000-0000000c0008', '01a26cb3-0000-7000-8000-0000000b0001',
     'sell', '2026-09-22 21:25:00-05', 0.003, 84300.00, NULL),
    ('01a26cb3-0000-7000-8000-0000000c0009', '01a26cb3-0000-7000-8000-0000000b0001',
     'price_update', '2026-12-15 18:00:00-05', NULL, 88147.50, NULL)
) AS movement (id, investment_id, kind, occurred_at, quantity, unit_price, amount)
    ON movement.investment_id = opened.id;
