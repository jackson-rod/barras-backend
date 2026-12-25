# BAR-116 plan: the same money is never recorded twice

Ticket: BAR-116 (C-14), <https://trello.com/c/pnZ0PILm>. It carries out §3.16 of the [stage 6 spec](../specs/BAR-43-capital.md), which it adds, and [ADR-0056](../adr/0056-a-record-is-made-once-under-the-id-the-app-gives-it.md). The owner approved both on 2026-12-24, with accounts and investments included.

## Goal

A request sent twice, one after the other or at once, leaves one record and one change of each balance.

## Decisions (R)

- **R1. One table, `barras.record_claims`:** `id uuid` primary key, `user_id` with a cascade, `kind`, `digest bytea` (32 bytes, null once deleted), `deleted_at`. A CHECK holds that exactly one of `digest` and `deleted_at` is null. A partial index on `(user_id, deleted_at)` of the deleted ones serves their clearing, and one led by `user_id` serves the cascade.
- **R2. The claim is the first write of the step,** after the person's `FOR KEY SHARE` and before any limit or lock of a row: `INSERT … ON CONFLICT (id) DO NOTHING`. That lock is shared, so the unique key is what orders two tries at once. The loser waits, then reads the claim among the person's own; none found means it is another person's. A refusal drops the step, and the claim with it: the same id may be sent again once the cause is gone.
- **R3. The decision is pure:** `claim::decide(found, sent)` answers replay, taken or deleted. Store and fake share it.
- **R4. What was sent becomes one canonical text,** built in the domain from the parsed values: kind, investment if any, and each field, with every field delimited so that no two contents make one text. The date is the one sent, in UTC and cut to the microsecond, before `recorded_at` clamps it. The store has Postgres hash it (`sha256`), so no crate is added. A test pins the text of each kind: a change to it would refuse honest repeats across a deploy.
- **R5. A repeat is read by the id,** with its accounts, archived or not, and its investment. It checks neither limits nor categories.
- **R6. A record inserted with no claim,** as those from before this change and the seeds' are, still holds its primary key. The insert says `ON CONFLICT (id) DO NOTHING`, and no row means `RECORD_ID_TAKEN`. No backfill: those ids were the server's, and no app has them to retry.
- **R7. The deletion** of a transaction, a transfer or a movement marks its claim, erases the digest and clears the person's claims deleted more than 91 days ago: the 90 days and the day ahead. A record without a claim gets a deleted one, so its id stays spent. Accounts and investments are archived, never deleted, so their claims stay.
- **R8. The id's age** is checked by the use case with its clock, but refuses only an id that has no claim: a late repeat of what was recorded still answers.
- **R9. `id` is required.** The app calls none of these routes yet, so nothing breaks.

## Where the build departs

What this plan left open, or said otherwise, as built:

- **The use case hands the store its verdict.** `Attempt` holds the id, what was sent and `judged`, the record or the refusal of the date, of the id's age or of the link. The store reads it for a first try alone, so that R8's rule holds for every check made before the store, the catalog's outage included.
- **A deletion marks the claim right after it holds the person,** not at its end. Marked last, it would wait, its accounts locked, for a repeat that waits for them.
- **`RECORD_DELETED` is an answer of all five routes.** An account or an investment is never deleted, but one sent under the id of a transaction the person deleted finds that claim.
- **The id's age answers `VALIDATION_FAILED` on the field `id`,** as any field that breaks its rule; the module has the error, and the HTTP adapter names the field.
- **`POST /transactions` has a body of its own, `NewTransaction`:** an edit takes no `id`.
- **The write of a person whom the purge took claims nothing,** since the claim's key would have no row. It goes on and answers as it did: `ACCOUNT_NOT_FOUND` or `INVESTMENT_NOT_FOUND`, and `CAPITAL_UNAVAILABLE` for a create of an account or an investment.
- **The table came whole in task 1,** its five kinds, its roles and the tests that list the tables, since the hooks run those lists.
- **The deleted claims are bounded.** A loop of records and deletions left claims without end. A person with 100,000 deleted within the 91 days makes no other of the three kinds, by the code of its limit, and each step clears at most 1,000 spent ones, the oldest first. A create of the three clears them too, not a deletion alone. Only those within the 91 days are counted: counting the spent ones left by a clearing of 1,000 would refuse, and so undo the clearing, for ever.
- **Movements of one instant count by the phone's clock.** They count in the order of their ids, which the server made and the app makes now. A phone whose clock was set back between a buy and its sale, both dated at one instant, gives the sale the earlier id: it counts first, and is refused with `HOLDING_WOULD_BE_NEGATIVE`. The contract tells the app to date each movement with an instant of its own.
- **The kernel gained `uuid_at`,** a test's id made at the time its clock says, in the order of its making.

## Tasks

1. **Domain and ports.** The claim, its decision, the canonical text, the id's window, the errors, and the ports that take them, with the fakes. Migration, store and roles for the transaction, whole: route, e2e, OpenAPI.
2. **Transfers and movements,** the same way.
3. **Accounts and investments,** the same way.
4. **The papers.** `capital.md`, `staging.md`, `roles.sql`, the glossary, the schema, the READMEs, the old "sent twice is recorded twice" warnings, `int_reset`, `int_cascade`, and `int_purge_size` at its limits, 450,000 claims and still within 5 seconds. `just load-dashboard` must keep its times.
5. **Close.** One code review and one security audit of the whole branch, `just quality`, the push through the hooks, the pull request.

## Tests that decide it

- For each kind: the same request twice in a row, and two at once, leave one record and one change of the balance; the second answers 200.
- A repeat after an edit, after the account was archived, at the limit, and with a date a second ahead of the server's clock.
- A repeat after the deletion answers `RECORD_DELETED` and changes nothing.
- Other content, another person's id and an id of another kind answer the same `RECORD_ID_TAKEN`.
- A refused first try leaves no claim.
- Two equal expenses with two ids are two.
