# markets

The module `barras-markets`: the catalog of instruments a person may follow and link an investment
to (BAR-32 spec §3.3, §3.4; BAR-33 plan). Today, the cryptos of Bitstamp's dollar pairs and the
shares of the COLCAP, each with its symbol, its name, its class and its currency. Only the
migrations write the catalog. An instrument is never deleted: one that leaves its source is
delisted, and leaves the list and the reads with it.

## Routes

The HTTP adapter will serve them, as the BAR-33 plan R5, R6 and R11 have them (Task 5);
`openapi.json` will hold their bodies and answers. Each handler calls one use case. Both routes are
signed in: each names `markets:read` of the kernel's catalog and sits behind the bearer guard, which
answers 401 `UNAUTHENTICATED` or `TOKEN_EXPIRED` unless the token is accepted, then 403
`PERMISSION_DENIED` unless the token's role grants the permission. Neither needs a plan feature.

| Route | Access | Use case | Error codes |
| --- | --- | --- | --- |
| `GET /api/v1/instruments` | `markets:read` | `ListInstruments` | `MARKETS_UNAVAILABLE`, `PERMISSION_DENIED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED`, `VALIDATION_FAILED` |
| `GET /api/v1/instruments/{instrumentId}` | `markets:read` | `GetInstrument` | `INSTRUMENT_NOT_FOUND`, `MARKETS_UNAVAILABLE`, `PERMISSION_DENIED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED` |

The list takes `class`, `crypto` or `stocks`; `q`, a `SearchText`; `limit`, 1 to 50, 20 by
default; and `after`, the cursor of the page before. A `q` or a `class` that breaks its rule, or an
`after` that is not a canonical UUID, is a field of `VALIDATION_FAILED` (R5, R6). An instrument
answers `{ id, symbol, name, class, currency }` alone (R11).

## Use cases

Each holds its ports as public fields and has one `execute`. Every failure of the store is
`MARKETS_UNAVAILABLE`.

- `ListInstruments`: a page of the listed instruments that pass the filter, by name then id, with
  the cursor of the next page when there is one.
- `GetInstrument`: the listed instrument with an id. A delisted one answers `INSTRUMENT_NOT_FOUND`,
  as an id no instrument has does.

## Ports

- `InstrumentStore`: `page` and `listed`, each in one query, which answer listed instruments alone.
  `page` orders them by name, under Postgres's collation, then by id. Its text is found in the name
  or the symbol in any case, as a plain substring, with no accent folded. Its `after` is an
  instrument's id, listed or delisted, found before the filter: the page starts after that
  instrument's `(name, id)`, so that a list goes on after an instrument delisted since its last page,
  and an id of no instrument answers an empty page. It reads one instrument past the limit, which
  `instrument::page_of` turns into the kernel's `Page`, its cursor the last instrument's id.
  `listed` answers none for an id of no instrument or of a delisted one.

The fake, in memory and able to fail, is in `src/testing.rs`, behind the `testing` feature:
`FakeInstruments`, which keeps listed and delisted instruments and pages them as the adapter does,
by Rust's order of bytes where Postgres orders by its collation, so a test that pages by name gives
names on which the two agree; its `Outage`; and `sample`, an instrument under a new id.

## Domain

- `Instrument`: its id, the kernel's `InstrumentId`, its symbol, its name, its class and its
  currency, the kernel's `Currency`. Its fields are public: each holds its own rule, and no rule
  binds two of them.
- `Symbol`: 1 to 32 characters of `A-Z 0-9 . - _`, as `BTC-USD` or `PFCIBEST`, read as it is,
  neither trimmed nor put in upper case (BAR-32 spec §3.4).
- `InstrumentClass`, a catalog of the kernel's `FixedCode` (ADR-0042): `crypto` and `stocks`, held
  to its codes by the kernel's `assert_catalog`.
- `SearchText`: what a person types to find an instrument, trimmed, 1 to 64 characters, none of
  them a control character (R6).
- `InstrumentFilter`: an optional class and an optional text; the default keeps every instrument.
- `instrument::page_of`: the page that a store's read makes, with the cursor of the next when one
  instrument more was read.

## Errors

`MarketsError`, in `src/domain/errors.rs`: `INSTRUMENT_NOT_FOUND`, and the store's,
`MARKETS_UNAVAILABLE`.

A domain type's constructor returns its own error, with no code, naming the rule broken and never
the input: `Symbol`'s is `SymbolError`, and `SearchText`'s `SearchTextError`.

## Tables

It owns two, which the Postgres adapter reaches on the read pool, and which the migrations alone
write. It reads no other module's table:

- `barras.instruments`: one row per instrument, delisted ones included: its symbol, name, class and
  currency; the source that prices it and its symbol there, for a crypto alone (R3); its code in
  onboarding, for the five onboarding offers; and `delisted_at` once it leaves its source.
- `barras.instrument_aliases`: the names by which a headline may mention an instrument, which the
  news feed's matching will read (BAR-37). Nothing here reads them yet.
