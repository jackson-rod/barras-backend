# BAR-33: the instrument catalog, implementation plan

Date: 2026-12-21. Spec: [BAR-32 spec](../specs/BAR-32-markets-news-and-indicators.md), approved by the owner on 2026-12-21 with every recommendation of §9.

The spec says what BAR-33 builds, the first ticket of stage 5:

- The module `markets`, with the catalog's domain, its port `InstrumentStore` and the use cases `ListInstruments` and `GetInstrument` (§3.2, §3.3).
- The tables `instruments` and `instrument_aliases`, and the catalog's rows, written by migrations (§3.3, §3.21).
- The routes `GET /api/v1/instruments` and `GET /api/v1/instruments/{instrumentId}` (§3.19), and the codes `INSTRUMENT_NOT_FOUND` and `MARKETS_UNAVAILABLE` (§3.20).
- The four permissions of §3.18, granted to `trader`.
- Capital's link to an instrument: `instrument_id` on `barras.investments`, `instrumentId` on the create and the update of an investment, the code `INSTRUMENT_NOT_LINKABLE`, and capital's port `InstrumentCatalog`, bridged in `barras-api` to markets' `GetInstrument` (§3.2, §3.3).
- The tests of §6 that touch these, the demo user's links of §4, and the docs of §8.

It also records the owner's answers of 2026-12-21 on the sources: crypto comes from Bitstamp's dollar pairs, not Binance's USDT pairs. ADR-0051 says so and supersedes ADR-0050, and the spec's §3.1, §3.3, §3.4 and §8 follow it here; the feed's sections, §3.5, §3.6 and §3.15, are BAR-34's, whose plan rewrites them after its spike.

Left to later tickets: `ListAliases` and the matching of headlines, BAR-37 (R4); prices, quotes and `valuedBy`, BAR-34 and BAR-36.

The ADRs that bind it: ADR-0003 (ports, a bridge between modules, no foreign key across modules), ADR-0005 and ADR-0006 (codes), ADR-0007 and ADR-0030 (SQL, migrations, reference data never in a seed), ADR-0008 (ids, money), ADR-0010 and ADR-0028 (permissions, routes), ADR-0051 (sources).

It adds five migrations, two routes, one module crate and one seed. No crate enters from crates.io.

## How the work runs

- **One pull request**, `feat/BAR-33-instrument-catalog`, from `develop` at `1a0e0e0`.
- **One task at a time, test first** (`ub-mode`). Errors are asserted by `code`, never by message (ADR-0017).
- **Every commit compiles and passes the hooks.** A query's `.sqlx/` file is committed with it (`just db-prepare`), a route's change of `openapi.json` too (`just openapi`), and a change of members or dependencies with what `just hakari` writes. `barras-markets` enters `[workspace.dependencies]` in the commit where a crate first takes it, since cargo warns on a workspace dependency no member takes.
- **A migration enters with the repository that reads it and the tests that hold it.**
- **Docs move with the code.** The markets README comes with the module; capital's README, `CLAUDE.md`, the schema and the glossary with the change they describe.
- **The card** is in `EN PROCESO`, and goes to `EN PRUEBA` when the branch is pushed (ADR-0025).

## Refinements of the spec

**R1. The cryptos are Bitstamp's 50 most traded dollar pairs.** ADR-0051 makes Bitstamp the source of crypto, and the catalog takes its pairs against the dollar, by their volume in dollars over the 30 days to 2026-12-21, leaving out the pairs of a fiat currency (`eurusd`, `gbpusd`, `sgdusd`) and a pair listed for less than 30 days (`ponsusd`). The five cryptos of onboarding are among them. Each is `<base>-USD`, so `USDT-USD` and `USDC-USD`: a stablecoin is a crypto priced in dollars like any other, and Home turns dollars into pesos with the TRM (ADR-0043). §3.4's `USDT-COP` becomes `USDT-USD`.

**R2. The stocks are the COLCAP's 22 species.** The basket in force since 2026-12-01, as the holdings of the iShares fund that tracks it list them on 2026-12-18: 22 species of 18 issuers, ordinary and preferred alike, each its own instrument, with no source (§3.3). §3.4's example `PFBCOLOM` becomes `PFCIBEST`: Bancolombia's preferred share is Grupo Cibest's since the holding took its place.

**R3. A stock has no source, and the table says so.** `source` and `source_symbol` are both null or both set, by a CHECK, and a crypto has both, by another. The unique `(source, source_symbol)` of §3.21 holds, since two nulls never collide.

**R4. The alias owns its form here, and its matching in BAR-37.** BAR-33 writes the aliases' rows, and a CHECK holds their form: 1 to 64 characters of `a-z 0-9`, words joined by one space. The Rust type `Alias`, the use case `ListAliases` and the tests of §6 on folding and whole words come with their first user, the news feed of BAR-37, which matches headlines with them (§3.10). The table's form is the one that type will check.

**R5. The list is ordered by name, and its cursor is the last instrument's id.** `ORDER BY name, id` under the database's collation, glibc's, as on a managed Postgres (`compose.yaml:14`), so case and accents sort as a person reads them. The cursor `after` is the canonical id of the page's last instrument, and the next page starts after that row's `(name, id)`, read in the same statement. An instrument is never deleted, so the row is always there. An `after` that is not a canonical UUID answers 422 `VALIDATION_FAILED` at `after`, as capital's movements do (`crates/adapters/http/src/capital/dto/movement_page.rs:35-37`); an id of no instrument answers an empty page. `limit` is the kernel's `PageLimit`, 1 to 50, 20 by default.

**R6. The text filter is a plain substring.** `q`, trimmed, is 1 to 64 characters with no control character, else 422 at `q`. It matches the name or the symbol in any case, by `strpos(lower(…), lower($q)) > 0`, so neither `%` nor `_` needs escaping. Accents are not folded: "bogota" does not find "Bogotá". The aliases, which are written without accents, could serve such a search later; nothing asks for it yet. `class` is `crypto` or `stocks`, else 422 at `class`.

**R7. `InstrumentId` is the kernel's.** Markets, capital and later news name an instrument by it, so it is defined once, with `define_id!`, beside `UserId` (`crates/kernel/src/id.rs`).

**R8. A link is judged by one pure function of capital's domain.** `linking::decide(class, currency, current, requested)`, where `requested` is the id asked for with what the catalog answered for it, a `ListedInstrument` of class and currency or none:

- no id asked for: no link;
- the id stored already: kept, unchecked, so that renaming an investment whose instrument was delisted still works (§3.21: a link to a delisted instrument stays valid);
- a bank investment, an id the catalog does not list, or an instrument of another class or currency: 422 `INSTRUMENT_NOT_LINKABLE`.

The create calls it with `current` none. The update asks the catalog before its transaction, as a use case reads what can fail before the step (ADR-0039), and hands the answer to the store, which calls the same function on the locked row; the fakes call it too. The update's body is the whole change, so an `instrumentId` left out or `null` unlinks. A malformed `instrumentId` is 422 `VALIDATION_FAILED` at `instrumentId`. Capital's investment answer carries `instrumentId`, `null` when unlinked.

**R9. The bridge turns markets' answers into capital's.** Capital's port `InstrumentCatalog` answers `Result<Option<ListedInstrument>, CapitalError>`. `apps/api/src/instrument_catalog.rs` implements it on markets' `GetInstrument`, as `apps/api/src/exchange_rates.rs` bridges indicators: `INSTRUMENT_NOT_FOUND` is none, `MARKETS_UNAVAILABLE` is `CAPITAL_UNAVAILABLE` with it as its source, and markets' class is mapped to capital's `AssetClass`.

**R10. The four permissions come together.** `markets:read`, `markets:write`, `news:read` and `indicators:read` enter the kernel's catalog, `Role::permissions` grants them to `trader`, and one migration writes their rows, as `migrations/20261218060100_grant_capital_permissions.sql` did. Only `markets:read` guards a route here; the others are granted ahead of their routes, which changes no answer, since no route asks for them yet.

**R11. An instrument's answer is what the picker needs.** `{ id, symbol, name, class, currency }`. The source, the onboarding code and the dates stay inside: no route needs them yet. A delisted instrument answers 404 `INSTRUMENT_NOT_FOUND` and leaves the list.

**R12. The catalog's rows are fixed.** Each instrument's id is a literal UUID v7 and its `listed_at` the literal `2026-12-21 00:00:00+00`, so that every database holds the same rows and the seed and the tests can name them. The migration's comment names the rule of R1 and R2 and the date of the figures.

**R13. The demo user's links are a seed of their own.** `seeds/<timestamp>_demo_instrument_links.sql` sets `instrument_id` on the demo's BTC, to `BTC-USD`, and its Ecopetrol, to `ECOPETROL`, where it is still null: the investments' seed skips a row that exists (`seeds/20261219171850_demo_investments.sql:11-12`), so an edit there would never reach a database seeded before. The CDT is a bank investment and links to nothing.

## Settled points

**S1. The kernel** gains `InstrumentId` (R7) and four variants of `Permission`, `MarketsRead`, `MarketsWrite`, `NewsRead` and `IndicatorsRead`, with their codes, in `ALL` and in the test's list (`crates/kernel/src/access.rs`), each granted to `trader` by `Role::permissions` (`crates/kernel/src/auth.rs`) (R10).

**S2. Markets' domain**, in `crates/modules/markets/src/domain/`, pure:

- `Symbol`: 1 to 32 characters of `A-Z 0-9 . - _` (§3.4), `Symbol::new` refusing any other with `SymbolError`, which names the rule, never the input.
- `InstrumentClass`: `Crypto` and `Stocks`, codes `crypto` and `stocks`.
- `Instrument { id, symbol, name, class, currency }`, a listed instrument as the routes read it (R11). The source and the onboarding code join it when BAR-34's feed needs them.
- `SearchText`: trimmed, 1 to 64 characters, no control character (R6), with `SearchTextError`.
- `InstrumentFilter { class: Option<InstrumentClass>, text: Option<SearchText> }`.
- `MarketsError`: `InstrumentNotFound`, `INSTRUMENT_NOT_FOUND`, kind not found; `Unavailable(Cause)`, `MARKETS_UNAVAILABLE`, kind unavailable; on the shape of capital's (`crates/modules/capital/src/domain/errors.rs`).

**S3. Markets' port and use cases:**

```rust
#[async_trait]
pub trait InstrumentStore: Send + Sync {
    /// The listed instruments that pass the filter, by name then id, after the one given (R5).
    async fn page(&self, filter: &InstrumentFilter, after: Option<InstrumentId>, limit: PageLimit)
        -> Result<Page<Instrument>, MarketsError>;
    /// The listed instrument with the id; none when no listed one has it.
    async fn listed(&self, id: InstrumentId) -> Result<Option<Instrument>, MarketsError>;
}
```

`ListInstruments` answers the store's page; `GetInstrument` answers the instrument, or `INSTRUMENT_NOT_FOUND`. A page's `next` is the last instrument's id as a `Cursor`, set when the store read one more row than `limit`.

**S4. Capital's side** (R8, R9):

- `domain/linking.rs`: `ListedInstrument { class: AssetClass, currency: Currency }`, `LinkRequest { id: InstrumentId, listed: Option<ListedInstrument> }` and `decide(class, currency, current: Option<InstrumentId>, requested: Option<LinkRequest>) -> Result<Option<InstrumentId>, CapitalError>`.
- `CapitalError::InstrumentNotLinkable`, `INSTRUMENT_NOT_LINKABLE`, kind validation (422).
- `ports/instrument_catalog.rs`: `InstrumentCatalog::listed(id) -> Result<Option<ListedInstrument>, CapitalError>`.
- `Investment` and `NewInvestment` gain `instrument: Option<InstrumentId>`; `InvestmentChange` gains `instrument: Option<LinkRequest>`, and `Investment::changed` answers `Result`, calling `decide` with the stored link.
- `CreateInvestment` and `UpdateInvestment` take the catalog, and their inputs an `instrument: Option<InstrumentId>`. The create decides before it writes; the update asks the catalog, then hands the request to the store.
- The repository reads and writes `instrument_id` in every statement of an investment, and its row and mapper carry it both ways.
- The DTOs `NewInvestment` and `InvestmentUpdate` take `instrumentId`, a canonical UUID or `null`; the answer `Investment` carries it. The create and the update list `INSTRUMENT_NOT_LINKABLE` and say when in their 422's description.

**S5. The wiring.** `apps/api/src/markets.rs`: `MarketsPorts { instruments: Arc<dyn InstrumentStore> }`, `wire(&pools)` on the read pool, since the catalog is a read model that changes only by migration, and `offline()`, whose store answers `MARKETS_UNAVAILABLE`. `Dependencies` gains `markets: MarketsPorts`, and `CapitalPorts::wire(&pools, clock, &markets)` builds the bridge of R9 on markets' store; `CapitalPorts::offline()`'s catalog answers `CAPITAL_UNAVAILABLE`, as its stores do (`apps/api/src/capital.rs:66`). Every place that builds `Dependencies` or `CapitalPorts`, the two examples included (`apps/api/examples/load_dashboard.rs:151`), follows.

**S6. The migrations:**

1. `grant_markets_news_and_indicators_permissions`: the four rows of `barras.permissions` and of `barras.role_permissions` for `trader` (R10).
2. `create_instruments`: `barras.instruments`, `id` uuid PK; `symbol` text unique, CHECK `^[A-Z0-9._-]{1,32}$`; `name` text, 1 to 80 characters, trimmed; `class` text, CHECK `crypto` or `stocks`; `currency` references `barras.currencies`; `source` text null, CHECK snake_case of 1 to 32; `source_symbol` text null, 1 to 32 characters; the two CHECKs of R3; unique `(source, source_symbol)`; `onboarding_code` text null, CHECK one of `btc`, `eth`, `usdt`, `usdc`, `sol` (`migrations/20261216233547_create_financial_profiles.sql:20-28`), unique where not null; `listed_at` timestamptz; `delisted_at` timestamptz null, after `listed_at`. And `barras.instrument_aliases`, `instrument_id` references `barras.instruments`, the same module's; `alias` text, CHECK of R4; PK `(instrument_id, alias)`; index `alias`. Each CHECK carries a comment that says why.
3. `list_bitstamp_cryptos`: the 50 rows of S7 with their aliases.
4. `list_colcap_shares`: the 22 rows of S8 with their aliases.
5. `link_investments_to_instruments`: `barras.investments` gains `instrument_id` uuid null, with no foreign key (ADR-0003, §3.21), and an index on it where not null. The column is new and null, so the running code is untouched (expand).

No grant is needed: `infra/staging/sql/roles.sql:55-57` grants every new table of the owner to both roles by default privileges. Since only the migrations write the catalog, `roles.sql` then takes `INSERT`, `UPDATE` and `DELETE` on its two tables from `barras_api` and `barras_ingest`, which keep `SELECT`, when the tables exist; `int_roles` holds it. So the roles task runs again after the migrate of the deploy that makes them (`infra/README.md`).

**S7. The cryptos** (R1), class `crypto`, currency `USD`, source `bitstamp`. Among them are tokens of memes and of politics that their volume lets in, such as `TRUMP`, `WLFI`, `CASHCAT`, `PEPE`, `BONK` and `POPCAT`; the rule is the volume, and a later migration can delist any. An alias is left out where the name is a common word or a person's (`sol`, `quant`, `stellar`, `plasma`):

| # | Id | Symbol | Bitstamp pair | Name | Onboarding | Aliases |
| --- | --- | --- | --- | --- | --- | --- |
| 1 | `01a295e5-e000-7000-8000-0000000a0001` | `BTC-USD` | `btcusd` | Bitcoin | `btc` | `bitcoin`, `btc` |
| 2 | `01a295e5-e000-7000-8000-0000000a0002` | `USDT-USD` | `usdtusd` | Tether | `usdt` | `tether`, `usdt` |
| 3 | `01a295e5-e000-7000-8000-0000000a0003` | `ETH-USD` | `ethusd` | Ethereum | `eth` | `ethereum`, `ether`, `eth` |
| 4 | `01a295e5-e000-7000-8000-0000000a0004` | `SOL-USD` | `solusd` | Solana | `sol` | `solana` |
| 5 | `01a295e5-e000-7000-8000-0000000a0005` | `XRP-USD` | `xrpusd` | XRP |  | `xrp`, `ripple` |
| 6 | `01a295e5-e000-7000-8000-0000000a0006` | `DOGE-USD` | `dogeusd` | Dogecoin |  | `dogecoin` |
| 7 | `01a295e5-e000-7000-8000-0000000a0007` | `USDG-USD` | `usdgusd` | Global Dollar |  |  |
| 8 | `01a295e5-e000-7000-8000-0000000a0008` | `ZEC-USD` | `zecusd` | Zcash |  | `zcash` |
| 9 | `01a295e5-e000-7000-8000-0000000a0009` | `HYPE-USD` | `hypeusd` | Hyperliquid |  | `hyperliquid` |
| 10 | `01a295e5-e000-7000-8000-0000000a0010` | `NEAR-USD` | `nearusd` | NEAR Protocol |  | `near protocol` |
| 11 | `01a295e5-e000-7000-8000-0000000a0011` | `ADA-USD` | `adausd` | Cardano |  | `cardano` |
| 12 | `01a295e5-e000-7000-8000-0000000a0012` | `USDC-USD` | `usdcusd` | USDC | `usdc` | `usdc` |
| 13 | `01a295e5-e000-7000-8000-0000000a0013` | `CASHCAT-USD` | `cashcatusd` | Cash Cat |  |  |
| 14 | `01a295e5-e000-7000-8000-0000000a0014` | `XLM-USD` | `xlmusd` | Stellar |  |  |
| 15 | `01a295e5-e000-7000-8000-0000000a0015` | `UNI-USD` | `uniusd` | Uniswap |  | `uniswap` |
| 16 | `01a295e5-e000-7000-8000-0000000a0016` | `LTC-USD` | `ltcusd` | Litecoin |  | `litecoin` |
| 17 | `01a295e5-e000-7000-8000-0000000a0017` | `VVV-USD` | `vvvusd` | Venice Token |  |  |
| 18 | `01a295e5-e000-7000-8000-0000000a0018` | `AVAX-USD` | `avaxusd` | Avalanche |  |  |
| 19 | `01a295e5-e000-7000-8000-0000000a0019` | `ONDO-USD` | `ondousd` | Ondo |  |  |
| 20 | `01a295e5-e000-7000-8000-0000000a0020` | `PEPE-USD` | `pepeusd` | Pepe |  |  |
| 21 | `01a295e5-e000-7000-8000-0000000a0021` | `AAVE-USD` | `aaveusd` | Aave |  | `aave` |
| 22 | `01a295e5-e000-7000-8000-0000000a0022` | `QNT-USD` | `qntusd` | Quant |  |  |
| 23 | `01a295e5-e000-7000-8000-0000000a0023` | `HBAR-USD` | `hbarusd` | Hedera |  | `hedera` |
| 24 | `01a295e5-e000-7000-8000-0000000a0024` | `LINK-USD` | `linkusd` | Chainlink |  | `chainlink` |
| 25 | `01a295e5-e000-7000-8000-0000000a0025` | `ENA-USD` | `enausd` | Ethena |  | `ethena` |
| 26 | `01a295e5-e000-7000-8000-0000000a0026` | `WLFI-USD` | `wlfiusd` | World Liberty Financial |  | `world liberty financial` |
| 27 | `01a295e5-e000-7000-8000-0000000a0027` | `ARB-USD` | `arbusd` | Arbitrum |  | `arbitrum` |
| 28 | `01a295e5-e000-7000-8000-0000000a0028` | `SUI-USD` | `suiusd` | Sui |  |  |
| 29 | `01a295e5-e000-7000-8000-0000000a0029` | `TRUMP-USD` | `trumpusd` | Official Trump |  | `official trump` |
| 30 | `01a295e5-e000-7000-8000-0000000a0030` | `BCH-USD` | `bchusd` | Bitcoin Cash |  | `bitcoin cash` |
| 31 | `01a295e5-e000-7000-8000-0000000a0031` | `ZRO-USD` | `zrousd` | LayerZero |  | `layerzero` |
| 32 | `01a295e5-e000-7000-8000-0000000a0032` | `WIF-USD` | `wifusd` | dogwifhat |  | `dogwifhat` |
| 33 | `01a295e5-e000-7000-8000-0000000a0033` | `PENGU-USD` | `penguusd` | Pudgy Penguins |  | `pudgy penguins` |
| 34 | `01a295e5-e000-7000-8000-0000000a0034` | `LIT-USD` | `litusd` | Lighter |  |  |
| 35 | `01a295e5-e000-7000-8000-0000000a0035` | `INJ-USD` | `injusd` | Injective |  | `injective` |
| 36 | `01a295e5-e000-7000-8000-0000000a0036` | `DOT-USD` | `dotusd` | Polkadot |  | `polkadot` |
| 37 | `01a295e5-e000-7000-8000-0000000a0037` | `XPL-USD` | `xplusd` | Plasma |  |  |
| 38 | `01a295e5-e000-7000-8000-0000000a0038` | `SHIB-USD` | `shibusd` | Shiba Inu |  | `shiba inu` |
| 39 | `01a295e5-e000-7000-8000-0000000a0039` | `XDC-USD` | `xdcusd` | XDC Network |  | `xdc network` |
| 40 | `01a295e5-e000-7000-8000-0000000a0040` | `BNB-USD` | `bnbusd` | BNB |  | `bnb` |
| 41 | `01a295e5-e000-7000-8000-0000000a0041` | `PAXG-USD` | `paxgusd` | PAX Gold |  | `pax gold` |
| 42 | `01a295e5-e000-7000-8000-0000000a0042` | `CHIP-USD` | `chipusd` | CHIP |  |  |
| 43 | `01a295e5-e000-7000-8000-0000000a0043` | `BONK-USD` | `bonkusd` | Bonk |  |  |
| 44 | `01a295e5-e000-7000-8000-0000000a0044` | `ALGO-USD` | `algousd` | Algorand |  | `algorand` |
| 45 | `01a295e5-e000-7000-8000-0000000a0045` | `COMP-USD` | `compusd` | Compound |  |  |
| 46 | `01a295e5-e000-7000-8000-0000000a0046` | `POPCAT-USD` | `popcatusd` | Popcat |  |  |
| 47 | `01a295e5-e000-7000-8000-0000000a0047` | `TAO-USD` | `taousd` | Bittensor |  | `bittensor` |
| 48 | `01a295e5-e000-7000-8000-0000000a0048` | `FET-USD` | `fetusd` | Artificial Superintelligence Alliance |  |  |
| 49 | `01a295e5-e000-7000-8000-0000000a0049` | `RE-USD` | `reusd` | RE |  |  |
| 50 | `01a295e5-e000-7000-8000-0000000a0050` | `GRAM-USD` | `gramusd` | Gram |  |  |

**S8. The stocks** (R2), class `stocks`, currency `COP`, no source. `MINEROS` has no alias: the word is a common one, and no longer phrase is how headlines name the company.

| # | Id | Symbol | Name | Aliases |
| --- | --- | --- | --- | --- |
| 1 | `01a295e5-e000-7000-8000-0000000a0101` | `CIBEST` | Grupo Cibest | `grupo cibest`, `cibest`, `bancolombia` |
| 2 | `01a295e5-e000-7000-8000-0000000a0102` | `PFCIBEST` | Grupo Cibest Preferencial | `grupo cibest`, `cibest`, `bancolombia` |
| 3 | `01a295e5-e000-7000-8000-0000000a0103` | `ISA` | Interconexión Eléctrica | `interconexion electrica`, `grupo isa` |
| 4 | `01a295e5-e000-7000-8000-0000000a0104` | `GRUPOSURA` | Grupo Sura | `grupo sura`, `grupo suramericana` |
| 5 | `01a295e5-e000-7000-8000-0000000a0105` | `PFGRUPSURA` | Grupo Sura Preferencial | `grupo sura`, `grupo suramericana` |
| 6 | `01a295e5-e000-7000-8000-0000000a0106` | `ECOPETROL` | Ecopetrol | `ecopetrol` |
| 7 | `01a295e5-e000-7000-8000-0000000a0107` | `GEB` | Grupo Energía Bogotá | `grupo energia bogota`, `grupo energia de bogota` |
| 8 | `01a295e5-e000-7000-8000-0000000a0108` | `GRUPOARGOS` | Grupo Argos | `grupo argos` |
| 9 | `01a295e5-e000-7000-8000-0000000a0109` | `PFGRUPOARG` | Grupo Argos Preferencial | `grupo argos` |
| 10 | `01a295e5-e000-7000-8000-0000000a0110` | `CEMARGOS` | Cementos Argos | `cementos argos` |
| 11 | `01a295e5-e000-7000-8000-0000000a0111` | `PFDAVIGRP` | Davivienda Group Preferencial | `davivienda` |
| 12 | `01a295e5-e000-7000-8000-0000000a0112` | `PFAVAL` | Grupo Aval Preferencial | `grupo aval` |
| 13 | `01a295e5-e000-7000-8000-0000000a0113` | `PEI` | Patrimonio Estrategias Inmobiliarias | `patrimonio estrategias inmobiliarias` |
| 14 | `01a295e5-e000-7000-8000-0000000a0114` | `CELSIA` | Celsia | `celsia` |
| 15 | `01a295e5-e000-7000-8000-0000000a0115` | `MINEROS` | Mineros |  |
| 16 | `01a295e5-e000-7000-8000-0000000a0116` | `CORFICOLCF` | Corficolombiana | `corficolombiana` |
| 17 | `01a295e5-e000-7000-8000-0000000a0117` | `PFCORFICOL` | Corficolombiana Preferencial | `corficolombiana` |
| 18 | `01a295e5-e000-7000-8000-0000000a0118` | `GRUBOLIVAR` | Grupo Bolívar | `grupo bolivar` |
| 19 | `01a295e5-e000-7000-8000-0000000a0119` | `BOGOTA` | Banco de Bogotá | `banco de bogota` |
| 20 | `01a295e5-e000-7000-8000-0000000a0120` | `TERPEL` | Terpel | `terpel` |
| 21 | `01a295e5-e000-7000-8000-0000000a0121` | `EXITO` | Grupo Éxito | `grupo exito`, `almacenes exito` |
| 22 | `01a295e5-e000-7000-8000-0000000a0122` | `PROMIGAS` | Promigas | `promigas` |

**S9. The answers' names in `openapi.json`:** `Instrument` and `Instruments`, as capital's `Movements`; capital's `Investment` gains `instrumentId`.

**S10. The tests** (§6), each in the task that brings its code:

- `Symbol` and `SearchText`: their bounds, each allowed character, and the refusals; `InstrumentClass`'s codes; `decide`, every branch of R8.
- The four use cases with fake ports, each refusal by its code, and each store failing.
- `int_instruments` of the Postgres adapter: the order, the class, `q` in any case and in the symbol, `after` and `next`, an unknown `after`, a delisted instrument hidden from both reads, the catalog's counts and onboarding codes, and the CHECKs refusing a lower-case symbol, an alias with an accent and a source without its symbol. `int_permissions` with the four new. The investments' `int_` test reads and writes the link, `null` included.
- `e2e_markets` of `barras-api`, through `TestClient`: each route, each code, a path id that is not a canonical UUID (404 `ROUTE_NOT_FOUND`), and the offline app's 503. `e2e_capital` gains a link that holds, each `INSTRUMENT_NOT_LINKABLE`, a malformed `instrumentId` and an update that unlinks.

## Tasks

### Task 1: the decision and the docs

ADR-0051, the sources as decided on 2026-12-21, superseding ADR-0050 (its status line alone changes) and listed in the index. The spec's status becomes approved, and §3.1, §3.3, §3.4 and §8 follow R1 and R2, with one dated note that ADR-0051 supersedes the Binance of §3.5, §3.6 and §3.15, which BAR-34's plan rewrites. The lines that name Binance as the crypto source today follow ADR-0051: `CLAUDE.md`'s diagram and sources, the glossary's instrument, source switch and tick, `docs/standards/performance.md` and the foundation design. This plan. Commit `docs(BAR-33): …`.

### Task 2: the permissions and the id

S1, the first migration of S6, `int_permissions`. `CLAUDE.md`'s paragraph on permissions names the four.

### Task 3: the module

`just new-module markets`, whose example port and use case S2 and S3 replace in the same commit, then `just hakari`. The README: the routes, the use cases, the port, the tables it owns.

### Task 4: the catalog's tables and their repository

The migrations 2 to 4 of S6; `crates/adapters/postgres/src/markets/instrument_repository.rs` with its row and mapper; `int_instruments`; `just db-prepare`. `barras-markets` enters `[workspace.dependencies]` here, then `just hakari`.

### Task 5: the routes

`crates/adapters/http/src/markets/`, `routes.rs` and `dto/`; S5's `MarketsPorts` and `Dependencies`; `e2e_markets`; `just openapi`. `CLAUDE.md`'s paragraph on `Dependencies` names `markets`.

### Task 6: the link

The fifth migration of S6; S4 with its tests; the bridge of R9 and S5's `CapitalPorts`; `just db-prepare`, `just openapi`; the seed of R13; capital's README.

### Task 7: the close

The schema doc and the glossary for the new tables and terms; then the review, the audit, `just verify` through the push, and the pull request.
