# ADR-0050: The market data sources, as tried

Status: Superseded by ADR-0051
Date: 2026-12-21

## Context

- ADR-0020 named the market data sources before any was tried. Stage 5's spikes tried each one (BAR-32 spec §3.1).
- Buda's peso books are thin: BTC-COP traded about 12 million pesos in a day. Its public API documents no bars, and its terms ask for written authorization.
- Binance lists one peso pair, USDT-COP; its deep books are against USDT. Its market-data hosts need no key: a websocket for the live prices and a REST API for the bars. Binance Vision's terms of use allow non-commercial use.
- DANE publishes files whose layout changes, not an API (risk 4 of the foundation design). The OECD's SDMX API republishes DANE's monthly series, and the spike matched DANE's figures for October 2026.
- El Espectador's terms, read for the headlines, ask for written authorization.
- Without a licence (BAR-10), the first version ships crypto, news and official figures (ADR-0020). Each source's terms may still say no.

## Decision

- **Crypto:** Binance's market-data hosts, `data-stream.binance.vision` for the live prices and `data-api.binance.vision` for the bars, from its USDT pairs. One USDT is taken as one US dollar, so a crypto's currency is USD; USDT itself is priced in pesos, from USDT-COP.
- **Buda waits.** It stays a source, read in a ticket of its own once BAR-10 answers.
- **Headlines:** El Espectador's economy feed, headline and link alone (ADR-0021).
- **TRM and bank rates:** datos.gov.co, `32sa-8pi3` and `axk9-g2nh`, of the Superintendencia Financiera. **Other currency pairs:** open.er-api.com (ADR-0043).
- **DANE's figures:** inflation and unemployment from the OECD's SDMX API, cited "Fuente: DANE, vía OCDE". An adapter of DANE's files is the fallback, should the OECD stop.
- **Colombian stocks:** end-of-day prices alone until a licence is bought, from the vendor BAR-10 picks. Yahoo is not used. Without a licence, a stock stays in the catalog, valued at the last price the person entered.
- **Each source is a port** with its attribution and a contract test (ADR-0012), and its job is in ADR-0013.
- **A switch per source.** `INGEST_SOURCES` names the sources `barras-ingest` reads, `binance`, `el_espectador` and `oecd`, or `none`. A source left out starts no feed and no job, and a route whose data has no source answers empty. A source whose terms are not cleared for production stays out of it, without a release. datos.gov.co and open.er-api.com have no switch.

## Consequences

- Crypto prices are in dollars, not pesos; Home converts them as any amount (ADR-0043). A gap between USDT and the dollar shows in them.
- Barras does not price crypto in pesos from a peso book, while Buda waits. ADR-0013's list of jobs names Buda's feed beside Binance's; that feed waits with Buda.
- One JSON source replaces a parser of spreadsheets; the figures depend on the OECD republishing them.
- Production may run without live prices or headlines until their terms are cleared, as the switch allows.
- Whether Binance's hosts answer from the region of ADR-0037 is still to be tried.
