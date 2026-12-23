-- The market of a fresh local database (BAR-38 plan R10, task 6): the quotes of 12 listed cryptos,
-- their last 24 closed hours, and the trends, so that Mercados and Tendencias show something with
-- every source switched off, and Lite, which gets 8 trends, is told there are more. Local
-- development data alone: seeds never reach production (ADR-0030).
-- Every price, volume and bar is invented. Bitcoin's price is one at which the demo user's 0.006
-- are worth the 528.89 they entered, so that Home's totals agree with the seeded snapshots.
-- Each quote is made from its own bars: its price is their last close, its range and its volumes
-- are theirs. The dates go back from the run's, so the trends show for a day: a ranking 24 hours old
-- counts as none (R12).
-- No seed runs the job, so each rank, score and list of reasons is written here as `trend::score`
-- gives it for these quotes and the seeded headlines, two of the last 24 hours that name Bitcoin and
-- one of them Ethereum; `int_seed` ranks them again and compares. No day bar is seeded, so no volume
-- has an average to surge over.
-- It writes all or nothing: with a quote, a bar or a trend kept already it changes nothing, so that
-- `just db-seed` can run again and an invented bar never lands among those of a source. Switching
-- Bitstamp on afterwards keeps the invented hours that its job does not write again.
WITH market AS MATERIALIZED (
    SELECT demo.id::uuid AS instrument_id, demo.*, demo.price / (1 + demo.change / 100) AS first
    FROM (VALUES
        -- wave: how far the price strays from a straight line, in percent, and how many times.
        -- id, price, places, change, wave, waves, volume, rank, score, reasons
        -- Bitcoin.
        ('01a295e5-e000-7000-8000-0000000a0001', 88148.00, 2, 1.42, 0.6, 2, 1850, 7, 51,
         ARRAY['IN_THE_NEWS']),
        -- Ethereum.
        ('01a295e5-e000-7000-8000-0000000a0003', 3024.50, 2, -2.18, 0.8, 3, 24600, 6, 53,
         ARRAY['IN_THE_NEWS']),
        -- Solana.
        ('01a295e5-e000-7000-8000-0000000a0004', 131.42, 2, 6.42, 1.2, 2, 310000, 3, 61,
         ARRAY['PRICE_UP']),
        -- XRP.
        ('01a295e5-e000-7000-8000-0000000a0005', 1.9365, 4, -5.31, 0.9, 1, 38500000, 4, 57,
         ARRAY['PRICE_DOWN']),
        -- Cardano.
        ('01a295e5-e000-7000-8000-0000000a0011', 0.3748, 4, -1.26, 0.7, 3, 9200000, 10, 35,
         ARRAY[]::text[]),
        -- USDC.
        ('01a295e5-e000-7000-8000-0000000a0012', 0.9999, 4, 0.01, 0.01, 4, 12400000, 12, 28,
         ARRAY[]::text[]),
        -- Stellar.
        ('01a295e5-e000-7000-8000-0000000a0014', 0.2216, 4, 3.37, 1.0, 2, 21000000, 8, 50,
         ARRAY[]::text[]),
        -- Litecoin.
        ('01a295e5-e000-7000-8000-0000000a0016', 78.35, 2, 0.63, 0.5, 3, 41000, 11, 32,
         ARRAY[]::text[]),
        -- Avalanche.
        ('01a295e5-e000-7000-8000-0000000a0018', 12.640, 3, -6.90, 1.1, 1, 268000, 2, 65,
         ARRAY['PRICE_DOWN']),
        -- Aave.
        ('01a295e5-e000-7000-8000-0000000a0021', 158.90, 2, 7.85, 1.4, 2, 19500, 1, 68,
         ARRAY['PRICE_UP']),
        -- Chainlink.
        ('01a295e5-e000-7000-8000-0000000a0024', 12.870, 3, 2.75, 0.8, 1, 342000, 9, 46,
         ARRAY[]::text[]),
        -- Polkadot.
        ('01a295e5-e000-7000-8000-0000000a0036', 1.8420, 4, -3.90, 1.0, 3, 1150000, 5, 54,
         ARRAY[]::text[])
    ) AS demo (id, price, places, change, wave, waves, volume, rank, score, reasons)
    WHERE NOT EXISTS (SELECT FROM barras.quotes_latest)
      AND NOT EXISTS (SELECT FROM barras.market_bars)
      AND NOT EXISTS (SELECT FROM barras.trends)
),
-- The price at the end of each hour, and at the start of the first, hour 0. The wave is 0 at both
-- ends of the day.
path AS (
    SELECT market.instrument_id, market.places, market.volume, step.hour,
           round(market.first + (market.price - market.first) * step.hour / 24
                 + market.price * market.wave / 100
                   * sind(15 * market.waves * step.hour)::numeric, market.places) AS price
    FROM market CROSS JOIN generate_series(0, 24) AS step (hour)
),
hourly AS MATERIALIZED (
    SELECT instrument_id, date_trunc('hour', now()) - (25 - hour) * interval '1 hour' AS starts_at,
           open, round(greatest(open, close) * 1.0010, places) AS high,
           round(least(open, close) * 0.9990, places) AS low, close,
           -- Half as much again at the day's busiest hour, half as much less at its quietest.
           round(volume / 24.0 * (1 + 0.5 * sind(15 * hour)::numeric), 4) AS volume
    FROM (
        SELECT path.*, path.price AS close,
               lag(path.price) OVER (PARTITION BY path.instrument_id ORDER BY path.hour) AS open
        FROM path
    ) AS walked
    WHERE hour > 0
),
bars AS (
    INSERT INTO barras.market_bars (instrument_id, interval, starts_at, open, high, low, close,
                                    volume)
    SELECT instrument_id, '1h', starts_at, open, high, low, close, volume
    FROM hourly
),
quotes AS (
    INSERT INTO barras.quotes_latest (instrument_id, price, change_24h, high_24h, low_24h,
                                      volume_24h, quote_volume_24h, at)
    SELECT market.instrument_id, market.price, market.change, day.high, day.low, day.volume,
           day.quote_volume, now() - interval '3 minutes'
    FROM market
    JOIN (
        SELECT instrument_id, max(high) AS high, min(low) AS low, sum(volume) AS volume,
               round(sum(volume * close), 2) AS quote_volume
        FROM hourly
        GROUP BY instrument_id
    ) AS day ON day.instrument_id = market.instrument_id
)
INSERT INTO barras.trends (instrument_id, score, rank, reasons, computed_at)
SELECT instrument_id, score, rank, reasons, now() - interval '2 minutes'
FROM market;
