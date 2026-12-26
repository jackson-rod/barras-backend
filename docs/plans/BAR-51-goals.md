# BAR-51 plan: goals and contributions

Ticket: BAR-51 (G-02), <https://trello.com/c/SieY61uH>. It carries out the [stage 7 spec](../specs/BAR-50-goals.md), which holds the contract: its routes, codes, tables and tests are not repeated here.

## Goal

A person saves toward a goal, sees how far they are and where that money is, and closes it.

## Decisions (R)

- **R1. The rule of the claims moves to the kernel,** as `barras_kernel::claim`: `ClaimId`, `RecordKind`, `Content` with its writer public, `Attempt`, `Made`, `Claim`, `decide`, the age of an id, `spent_before` and the limit of deleted records. It refuses with `ClaimError`, which each module maps to its codes. Capital's `domain::claim` names the kernel's again, so its callers keep their paths, and its `domain::content` keeps only what writes capital's own records. No text of a content changes: the tests that pin them stay as they are.
- **R2. `adapters/postgres` keeps one `claims`,** at its root. It refuses with an error of its own, which capital's and goals' stores turn into theirs. `claiming` and `deleting` take one id or several: they hold the person once, claim by id, and a try is a repeat only when every id is.
- **R3. What a goal has in each place is read from the contributions** on every read, by one grouped query. Nothing is kept beside them, so nothing can drift.
- **R4. The rules are pure functions of the goal and what it holds,** `domain::ledger`: it takes the goal, what it has in each place and the write, and gives the goal after it or the refusal. The store calls it inside the step, under the goal's lock, and the fakes call the same one (ADR-0039).
- **R5. The places come from capital in one call,** `GetPlaces`: the active and the archived accounts and investments of the person among the ids asked for, each with its currency, its kind, what it holds and whether it is archived. An investment is valued as `ListInvestments` values it. The use case asks before the write, as a budget asks for its category, and hands any refusal to the store in the attempt. A place archived between the question and the write leaves a contribution on an archived place, which the spec already allows.
- **R6. The conversion of the summary is capital's too.** Its `DayRates` is the one conversion (ADR-0043), and a copy of it would round in a second place. The port `Conversion` takes sums by currency and the currency to show, and answers each converted, or none for one without a rate, with whom the rates are owed to.
- **R7. The zone and the display currency are one port,** `Person`, bridged to settings: one read gives both. A person who chose no currency has the default one, `display_currency_in_force`.
- **R8. The lock of a person's goals** is a new `Namespace::Goals`, taken after the claims by a create, an edit and the deletion of a contribution.
- **R9. The limit of 10,000 contributions** is counted without a lock, as the transactions' is: a few at once may pass it by a few.
- **R10. `GET /goals`** makes one query for the page of goals, one for what they hold, one for the summary by currency, one for what every active and achieved goal set aside in the places shown, and then one call for the places and one for the rates. None is per goal.

- **R11. A repeat answers before any refusal** (ADR-0056). What the use case has against a try goes in the attempt's `judged`, and what the ledger refuses is found after the claim, so a repeat is 200 though the goal was achieved or closed since, or its place archived. Only a body that breaks a rule is refused first.

## Tasks

1. The claims in the kernel and one `claims` in `adapters/postgres`, in a commit of its own. No behaviour changes.
2. The module `goals`: domain, ports, use cases and fakes. The two permissions, in the kernel and by a migration. The two new kinds of record.
3. The tables, the CHECK of `record_claims.kind`, the repository, the rights in `roles.sql` and every pinned list of tables. The seed.
4. Capital's `GetPlaces` and its conversion, the bridges, the routes, the DTOs, `openapi.json` and the e2e tests.
5. `goals.md` in `.claude/rules/`, the glossary, the schema and the READMEs.

## Tests that decide it

- Those of §6 of the spec.
- Task 1: every test of capital's claims, contents and stores passes with its cases as they were.
- Sent twice, the second try answers 200: the contribution that achieves its goal; one whose goal was closed since; one whose place was archived since; one whose first answer failed after the write because the prices could not be read.

## Where the build departs

- The spec names a port for the rates and one each for the zone and the display currency. R6 and R7 give them other shapes, so that one conversion serves both modules and settings is read once.
- The 10,000 contributions may be passed by a few sent at once (R9).
- Of a move's two ids, one that belongs to a deleted record answers `RECORD_DELETED`, as it does alone. Any other mix is `RECORD_ID_TAKEN`.
