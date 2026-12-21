-- The cryptos of the catalog (BAR-33 plan R1, S7): Bitstamp's 50 dollar pairs most traded by their
-- volume in dollars over the 30 days to 2026-12-21, its fiat pairs and a pair listed for less than
-- 30 days left out, less the ten tokens of a meme or of politics among them, which the catalog does
-- not list: DOGE, CASHCAT, PEPE, WLFI, TRUMP, WIF, PENGU, SHIB, BONK and POPCAT (owner,
-- 2026-12-21), whose ids stay unused. Each is priced in dollars, as its pair is; USDT too, from its
-- own pair against the dollar (ADR-0051). Reference data every environment needs, so a migration
-- writes it, never a seed (ADR-0030); its ids and its time of listing are fixed, so every database
-- holds the same rows.

INSERT INTO barras.instruments
    (id, symbol, name, class, currency, source, source_symbol, onboarding_code, listed_at)
VALUES
    ('01a295e5-e000-7000-8000-0000000a0001', 'BTC-USD', 'Bitcoin', 'crypto', 'USD', 'bitstamp', 'btcusd', 'btc', '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0002', 'USDT-USD', 'Tether', 'crypto', 'USD', 'bitstamp', 'usdtusd', 'usdt', '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0003', 'ETH-USD', 'Ethereum', 'crypto', 'USD', 'bitstamp', 'ethusd', 'eth', '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0004', 'SOL-USD', 'Solana', 'crypto', 'USD', 'bitstamp', 'solusd', 'sol', '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0005', 'XRP-USD', 'XRP', 'crypto', 'USD', 'bitstamp', 'xrpusd', NULL, '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0007', 'USDG-USD', 'Global Dollar', 'crypto', 'USD', 'bitstamp', 'usdgusd', NULL, '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0008', 'ZEC-USD', 'Zcash', 'crypto', 'USD', 'bitstamp', 'zecusd', NULL, '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0009', 'HYPE-USD', 'Hyperliquid', 'crypto', 'USD', 'bitstamp', 'hypeusd', NULL, '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0010', 'NEAR-USD', 'NEAR Protocol', 'crypto', 'USD', 'bitstamp', 'nearusd', NULL, '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0011', 'ADA-USD', 'Cardano', 'crypto', 'USD', 'bitstamp', 'adausd', NULL, '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0012', 'USDC-USD', 'USDC', 'crypto', 'USD', 'bitstamp', 'usdcusd', 'usdc', '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0014', 'XLM-USD', 'Stellar', 'crypto', 'USD', 'bitstamp', 'xlmusd', NULL, '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0015', 'UNI-USD', 'Uniswap', 'crypto', 'USD', 'bitstamp', 'uniusd', NULL, '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0016', 'LTC-USD', 'Litecoin', 'crypto', 'USD', 'bitstamp', 'ltcusd', NULL, '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0017', 'VVV-USD', 'Venice Token', 'crypto', 'USD', 'bitstamp', 'vvvusd', NULL, '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0018', 'AVAX-USD', 'Avalanche', 'crypto', 'USD', 'bitstamp', 'avaxusd', NULL, '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0019', 'ONDO-USD', 'Ondo', 'crypto', 'USD', 'bitstamp', 'ondousd', NULL, '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0021', 'AAVE-USD', 'Aave', 'crypto', 'USD', 'bitstamp', 'aaveusd', NULL, '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0022', 'QNT-USD', 'Quant', 'crypto', 'USD', 'bitstamp', 'qntusd', NULL, '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0023', 'HBAR-USD', 'Hedera', 'crypto', 'USD', 'bitstamp', 'hbarusd', NULL, '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0024', 'LINK-USD', 'Chainlink', 'crypto', 'USD', 'bitstamp', 'linkusd', NULL, '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0025', 'ENA-USD', 'Ethena', 'crypto', 'USD', 'bitstamp', 'enausd', NULL, '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0027', 'ARB-USD', 'Arbitrum', 'crypto', 'USD', 'bitstamp', 'arbusd', NULL, '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0028', 'SUI-USD', 'Sui', 'crypto', 'USD', 'bitstamp', 'suiusd', NULL, '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0030', 'BCH-USD', 'Bitcoin Cash', 'crypto', 'USD', 'bitstamp', 'bchusd', NULL, '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0031', 'ZRO-USD', 'LayerZero', 'crypto', 'USD', 'bitstamp', 'zrousd', NULL, '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0034', 'LIT-USD', 'Lighter', 'crypto', 'USD', 'bitstamp', 'litusd', NULL, '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0035', 'INJ-USD', 'Injective', 'crypto', 'USD', 'bitstamp', 'injusd', NULL, '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0036', 'DOT-USD', 'Polkadot', 'crypto', 'USD', 'bitstamp', 'dotusd', NULL, '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0037', 'XPL-USD', 'Plasma', 'crypto', 'USD', 'bitstamp', 'xplusd', NULL, '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0039', 'XDC-USD', 'XDC Network', 'crypto', 'USD', 'bitstamp', 'xdcusd', NULL, '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0040', 'BNB-USD', 'BNB', 'crypto', 'USD', 'bitstamp', 'bnbusd', NULL, '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0041', 'PAXG-USD', 'PAX Gold', 'crypto', 'USD', 'bitstamp', 'paxgusd', NULL, '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0042', 'CHIP-USD', 'CHIP', 'crypto', 'USD', 'bitstamp', 'chipusd', NULL, '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0044', 'ALGO-USD', 'Algorand', 'crypto', 'USD', 'bitstamp', 'algousd', NULL, '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0045', 'COMP-USD', 'Compound', 'crypto', 'USD', 'bitstamp', 'compusd', NULL, '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0047', 'TAO-USD', 'Bittensor', 'crypto', 'USD', 'bitstamp', 'taousd', NULL, '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0048', 'FET-USD', 'Artificial Superintelligence Alliance', 'crypto', 'USD', 'bitstamp', 'fetusd', NULL, '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0049', 'RE-USD', 'RE', 'crypto', 'USD', 'bitstamp', 'reusd', NULL, '2026-12-21 00:00:00+00'),
    ('01a295e5-e000-7000-8000-0000000a0050', 'GRAM-USD', 'Gram', 'crypto', 'USD', 'bitstamp', 'gramusd', NULL, '2026-12-21 00:00:00+00');

-- The names a person may type for a crypto, lower case and without accents. A name that is a
-- common word, or a person's, has none, so that it never finds a headline that does not name it.
INSERT INTO barras.instrument_aliases (instrument_id, alias)
VALUES
    ('01a295e5-e000-7000-8000-0000000a0001', 'bitcoin'),
    ('01a295e5-e000-7000-8000-0000000a0001', 'btc'),
    ('01a295e5-e000-7000-8000-0000000a0002', 'tether'),
    ('01a295e5-e000-7000-8000-0000000a0002', 'usdt'),
    ('01a295e5-e000-7000-8000-0000000a0003', 'ethereum'),
    ('01a295e5-e000-7000-8000-0000000a0003', 'ether'),
    ('01a295e5-e000-7000-8000-0000000a0003', 'eth'),
    ('01a295e5-e000-7000-8000-0000000a0004', 'solana'),
    ('01a295e5-e000-7000-8000-0000000a0005', 'xrp'),
    ('01a295e5-e000-7000-8000-0000000a0005', 'ripple'),
    ('01a295e5-e000-7000-8000-0000000a0008', 'zcash'),
    ('01a295e5-e000-7000-8000-0000000a0009', 'hyperliquid'),
    ('01a295e5-e000-7000-8000-0000000a0010', 'near protocol'),
    ('01a295e5-e000-7000-8000-0000000a0011', 'cardano'),
    ('01a295e5-e000-7000-8000-0000000a0012', 'usdc'),
    ('01a295e5-e000-7000-8000-0000000a0015', 'uniswap'),
    ('01a295e5-e000-7000-8000-0000000a0016', 'litecoin'),
    ('01a295e5-e000-7000-8000-0000000a0021', 'aave'),
    ('01a295e5-e000-7000-8000-0000000a0023', 'hedera'),
    ('01a295e5-e000-7000-8000-0000000a0024', 'chainlink'),
    ('01a295e5-e000-7000-8000-0000000a0025', 'ethena'),
    ('01a295e5-e000-7000-8000-0000000a0027', 'arbitrum'),
    ('01a295e5-e000-7000-8000-0000000a0030', 'bitcoin cash'),
    ('01a295e5-e000-7000-8000-0000000a0031', 'layerzero'),
    ('01a295e5-e000-7000-8000-0000000a0035', 'injective'),
    ('01a295e5-e000-7000-8000-0000000a0036', 'polkadot'),
    ('01a295e5-e000-7000-8000-0000000a0039', 'xdc network'),
    ('01a295e5-e000-7000-8000-0000000a0040', 'bnb'),
    ('01a295e5-e000-7000-8000-0000000a0041', 'pax gold'),
    ('01a295e5-e000-7000-8000-0000000a0044', 'algorand'),
    ('01a295e5-e000-7000-8000-0000000a0047', 'bittensor');
