# ADR-0051: Bitstamp for crypto

Status: Accepted
Date: 2026-12-21

## Context

- ADR-0050 took crypto from Binance's market-data hosts, whose terms of use, Binance Vision's, allow non-commercial use alone. Barras is a commercial app.
- The owner approved the BAR-32 spec on 2026-12-21, with every recommendation of its §9, and asked the same day for open sources whose terms allow a commercial app while the licences are asked for: the bars first, with a long history, Lite's included.
- No source of crypto prices that was read lets a commercial app show them without an agreement. Coinbase, Kraken, Gemini, Pyth, CoinGecko, CoinMarketCap, CryptoDataDownload and CoinPaprika each allow personal or internal use alone, forbid keeping the data, or grant nothing in writing. Bitso's terms did not load.
- Bitstamp's API page offers it in writing: it allows the incorporation and redistribution of its exchange data for commercial purposes, ratios, calculations and statistics included, under a commercial use Data License Agreement that a company asks Bitstamp for and signs. Whether it charges is not known. Its terms of use did not load.
- Bitstamp's public market data needs no key. A websocket, `wss://ws.bitstamp.net`, carries each trade on the channels `live_trades_<pair>`; the spike's first trade arrived in 1.9 seconds. Its REST API answers hourly and daily bars, 1,000 a request, with no weekly step, and its daily bars are UTC days. Its limits are 400 requests a second and 10,000 every 10 minutes.
- On 2026-12-21 Bitstamp listed 254 pairs, 114 of them enabled against the US dollar, and none in pesos: 31 of the 50 largest cryptos, stablecoins aside. Its daily bars reach back to 2011-08 for BTC and 2017-08 for ETH. Binance's reach further back for most other cryptos, as SOL from 2020-08 against Bitstamp's 2022-08, and its volume is larger. Both cover the year Lite shows.
- TradingView has no API of data, and its terms allow no commercial use of its services without an agreement. Its charting library, Lightweight Charts, is free under Apache 2.0 and draws bars it is given.
- The owner left the price of USDT to the recommendation, as long as it works.

## Decision

- **Crypto: Bitstamp's dollar pairs.** The live prices come from Bitstamp's websocket, `wss://ws.bitstamp.net`, and the bars from its REST API. A crypto's currency is USD, its pair's; no USDT is taken for a dollar.
- **USDT is a crypto like any other,** `USDT-USD`, priced in dollars from Bitstamp's USDT/USD pair, live and with bars. Home turns it into pesos with the TRM, as any amount in dollars (ADR-0043), with no case of its own.
- **The catalog's cryptos are Bitstamp's 50 most traded dollar pairs, less the tokens of a meme or of politics,** by their volume in dollars over the 30 days to 2026-12-21, the pairs of a fiat currency and the pairs listed for less than 30 days left out. Ten of those 50 are tokens of a meme or of politics, which the catalog does not list, so it lists 40 (BAR-33 plan R1; owner, 2026-12-21). Of the 254 pairs Bitstamp listed that day, 114 were dollar pairs enabled for trading.
- **The switch names it `bitstamp`.** `INGEST_SOURCES` names the sources `barras-ingest` reads, `bitstamp`, `el_espectador` and `oecd`, or `none`. A source left out starts no feed and no job, and a route whose data has no source answers empty. datos.gov.co and open.er-api.com have no switch.
- **Production waits for the agreement.** Staging reads Bitstamp from stage 5 on. Production turns `bitstamp` on once the Data License Agreement is signed, without a release.
- **BAR-34's feed is `bitstamp_market`,** one websocket to `wss://ws.bitstamp.net` subscribed to `live_trades_<pair>` of every listed crypto.
- **The bars come from REST,** 1,000 a request, paged backwards with `end`, since a `start` before a pair's listing answers nothing. A week's bar is built from its days, since Bitstamp has no weekly step. A Bogotá day's bar is built from its hourly bars, since Bitstamp's daily bars are UTC days and Bogotá's offset, UTC−5, is whole hours. The volume is Bitstamp's alone. The requests stay within Bitstamp's limits, 400 a second and 10,000 every 10 minutes.
- **Binance stays the alternative,** should Bitstamp say no.
- **The app draws the candles with Lightweight Charts,** from Barras's own bars, and credits TradingView, as the library's notice asks.
- **What stays of ADR-0050,** which this record supersedes for crypto alone:
  - Buda waits, for a ticket of its own once BAR-10 answers.
  - Headlines: El Espectador's economy feed, headline and link alone (ADR-0021).
  - TRM and bank rates: datos.gov.co, `32sa-8pi3` and `axk9-g2nh`, of the Superintendencia Financiera. Other currency pairs: open.er-api.com (ADR-0043).
  - DANE's figures: inflation and unemployment from the OECD's SDMX API, cited "Fuente: DANE, vía OCDE". An adapter of DANE's files is the fallback, should the OECD stop.
  - Colombian stocks: end-of-day prices alone until a licence is bought, from the vendor BAR-10 picks. Yahoo is not used. Without a licence, a stock stays in the catalog, valued at the last price the person entered.
  - Each source is a port with its attribution and a contract test (ADR-0012), and its job is in ADR-0013.

## Consequences

- Production shows no crypto price until the agreement is signed: `bitstamp` stays off there, as the switch allows. Bitstamp's terms of use are still to be read.
- Crypto prices are in dollars, and USDT's is its price against the dollar: the dollar's premium in Colombia's market does not show. Should a peso book be licensed, Bitso's or Buda's, a new ADR changes this.
- Bitstamp's volume is smaller than Binance's, and it alone weighs in the volume part of a trend's score, 40 % (BAR-32 spec §3.11). Its history is shorter than Binance's for most cryptos but BTC, and a pair listed less than a year ago cannot fill Lite's year.
- A crypto that Bitstamp does not trade against the dollar stays out of the catalog until another source lists it.
- The BAR-32 spec's sections on the feed, the bars and the stream, §3.5, §3.6 and §3.15, and its §9 to §11 name Binance; BAR-34's plan rewrites them after its spike. ADR-0013's list of jobs names Binance's and Buda's feeds for the crypto ticks; `bitstamp_market` takes their place, Buda waiting.
- ADR-0037's pending probe and ADR-0048's note that the stream answered TLS 1.2 alone came from Binance. Neither decision changes here: BAR-34's spike checks which versions of TLS `ws.bitstamp.net` takes.
- No source has been tried from us-east-1, the region of ADR-0037, Bitstamp included; staging tells.
