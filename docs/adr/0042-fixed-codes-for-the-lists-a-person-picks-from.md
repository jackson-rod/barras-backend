# ADR-0042: Fixed codes for the lists a person picks from

Status: Proposed
Date: 2026-12-16

## Context

- Onboarding asks the person to pick from lists: cryptos, banks and wallets, expense kinds, budget plans, goals, and later the first-visit tours and the language (BAR-96 spec §3.6).
- Later stages build on those answers. Capital keys its banks and exchanges by them (H-03), Trends maps cryptos to instruments (T-02), and the first budget starts from the expense kinds (C-02).
- The app speaks Spanish first and English second, and it already shows its own text for each error code (ADR-0005). A label stored as text would hold one language, and renaming a label would break every answer that holds it.
- Each list needs one shape, or every stage would invent its own: an integer, a label, a table row with an id.

## Decision

- Every list a person picks from is a catalog of fixed codes.
- **The code.** 1 to 32 characters of lower-case ASCII letters, digits and `_`, starting with a letter.
  - It is public API, as an error code is (ADR-0006): it is never renamed and never given to another item.
  - An item Barras stops offering is retired. The lists stop offering it and a new save refuses it, but it stays in the catalog, so that an answer that holds it still reads. A code is never deleted.
- **The catalog lives in code.** It is an enum of the module that owns the list, in the order the app shows it. The boundary validates every code against it.
  - A catalog that two modules validate, such as the institutions that settings and capital both take, lives in the kernel, since no module depends on another (ADR-0003; BAR-22 spec §3.3).
- **The database guards it too.** A column holds the code as `text`, or a list of codes as `text[]`, with a CHECK that names the codes and a comment that says why. Adding a code changes the enum and adds a migration that widens the CHECK. An `int_` test writes every code of each catalog, and one outside it.
- **The words belong to the app.** The app shows its own words for each code, in each language, and hides a code it has no words for. The server serves only what no language changes: an institution's proper name, a crypto's ticker.
- **The lists are served from code.** A signed-in route answers every catalog in its order, with no database read.
- **Two exceptions:**
  - A currency keeps its ISO 4217 code, upper-case, as the kernel's `Currency` holds it. The offered currencies are a table written by a migration, kept equal to a list in code by an `int_` test.
  - A list that a person grows themselves, such as their own budget categories, is data, not a catalog: its rows have ids. It may start from a catalog's codes.

## Consequences

- A code added on the server reaches an older app without breaking it: the app hides it until it has words for it. An institution shows its name.
- Renaming a code is a breaking change of the API, so a code named badly stays. The owner reviews each catalog before its first merge.
- Every catalog is written twice, in the enum and in a CHECK. The `int_` tests keep the two equal.
- Validating a code reads no database, so a write's validation costs nothing extra (ADR-0014).
- Later stages that adopt a catalog extend it with a migration. They never write a second list of the same things.
