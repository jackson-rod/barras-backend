# BAR-115 plan: an expense or an income that repeats every month

Ticket: BAR-115 (C-13), <https://trello.com/c/hnOvj8xF>. It carries out §3.17 of the [stage 6 spec](../specs/BAR-43-capital.md) and [ADR-0059](../adr/0059-what-a-person-asked-to-repeat-records-itself.md). The owner approved both on 2026-12-26.

## Goal

The rent is written once and recorded on its day of each month, once a month, whatever runs twice, late or beside it.

## Decisions (R)

- **R1. The calendar is pure,** in `domain/repetition.rs`: `RepetitionDay` (1 to 31), its day in a month, the first `next_on` after a transaction, the next one after a record, and the next one after a change of day. It works on dates in the person's zone and reads no clock. A change keeps the month of `next_on`, or takes the one after when the new day of it is before today; it never goes back to a month recorded.
- **R2. `next_on` is the only memory of what was recorded.** The step that adds the transaction moves it on, under the repetition's row lock. No query asks whether a transaction exists.
- **R3. Starting one is part of `record_first`'s step,** after the accounts and the category are locked, and after an advisory lock of the person's repetitions, under which the 50 are counted. `Content` gains the optional line `repeatsMonthly`, absent unless true, so that the digests of older apps stay. A repeat of the request makes nothing.
- **R4. The order of locks:** the person, the claim, the repetition's row, the accounts by id, the category. An archive of an account takes no lock of a repetition: that an account is archived is read, never stored.
- **R5. The job, `record_repetitions`, runs every hour.** The use case asks for the ids due, 1,000 a page after the last id, so that one it cannot record never holds the others back; each is then recorded in a step of its own. "Due" is decided in SQL with the zone of the person's settings joined in, Bogotá when they have none, a join no rule forbids: the store of settings joins `barras.sessions` the same way. The locked row is judged again before the record, so that a change since the page counts.
- **R6. A step records one month.** One that is several months late takes several steps in the run, oldest first.
- **R7. The id is the server's,** a UUID version 7 with no claim, as the seeds' are: a deletion gives it a deleted one (BAR-116 plan R7).
- **R8. What cannot be recorded stays due:** the limits and a balance out of range. The run succeeds and logs how many were recorded and how many were passed over. After `TRANSACTION_LIMIT_REACHED` that person's others are passed over without a step each, since each would count up to 100,000 rows; not after a balance out of range, since an expense may fit where an income does not. A step that fails otherwise holds no one back: the run goes on, and ends with the first of those errors, so that it is tried again. Five in a row end it at once, and so does a failure to read which are due.
- **R9. The category** may be archived in the job's step alone. That step does not lock it itself: the transaction's foreign key to it holds its row. By hand it must be active, as today; a change of a repetition that keeps its archived category is allowed.
- **R10. The role `barras_ingest`** gets on `transactions` INSERT of the columns the step writes, and SELECT of `id` and `user_id`, which the count and the insert's answer need; on `record_claims`, SELECT of `user_id` and `deleted_at`; on `categories`, nothing; on `repetitions`, SELECT, and UPDATE of `next_on` and `updated_at`; on `accounts`, SELECT, and UPDATE of the columns `store_account` writes (`name`, `institution`, `balance`, `opening_balance`, `updated_at`); on `user_settings`, what the default gives. It makes and deletes no repetition and no account, whose deletion would take its transactions. No lock of the step needs a right on a transaction or a claim. `int_roles` checks that it can run the job and can neither change nor delete a transaction nor read its amount or note, nor do more than that to a repetition or an account.

## Tasks

1. **The domain and the use cases,** with their fakes: the calendar, `Repetition`, the port `RepetitionStore`, starting one in `RecordTransaction`, `ListRepetitions`, `ChangeRepetition`, `StopRepetition`, `RecordRepetitions`.
2. **The store:** two migrations (`barras.repetitions`; `barras.transactions.repeated`), the repository, `int_` tests with the races of the spec §6, `int_cascade`, `int_purge_size`.
3. **The routes and the job:** the DTOs, `repeatsMonthly` and `repeated`, the three routes, the wiring, `apps/ingest/src/repetitions.rs`, the roles, e2e, `openapi.json`, a seed.
4. **The papers:** `capital.md`, `jobs.md`, `staging.md`, the glossary, the schema, the READMEs, the work plan.
5. **Close:** one review and one audit of the whole branch, `just quality` on what changed, the push through the hooks, the pull request.

## Where the build departs

What this plan left open, or said otherwise, as built:

- **A late change starts from today, unless the day stays.** R1 did not say what becomes of the months owed because the job was down. A change that keeps the day keeps them, with the new details. A new day, or an active account in place of an archived one, takes the first of its days from today on, and fills none.
- **The change reads the kind first, from the list.** The body has no kind, and the category is judged by that of the repetition. Nothing changes a kind, so it is read before the step, and the step refuses a category of another kind all the same.
- **A midnight that happens twice is the one Postgres takes.** Where the clocks go back over midnight, the transaction is dated at the one of the two that `AT TIME ZONE` gives, by the rule that starts a month, so that one of the 1st is never in the month before. That is the later of the two, not the first instant of the day. It happens on 23 days from 2026 to 2037, in Havana and the Azores only.
- **A zone Postgres does not know falls back to Bogotá.** Settings saves only a zone it knows, but a later release of the zones may drop one, and one such person would fail the whole page.
- **The line of the content is `repeats_monthly`,** and not the name of the body's field, `repeatsMonthly`.
- **The confirmation of a draft has a body of its own, `DraftConfirmation`:** it starts no repetition, so it refuses `repeatsMonthly` rather than ignore it.
- **The job's step clears no spent claim.** A record by hand clears up to 1,000 before it counts the deleted ones; the job's role may delete none, so it counts alone, those of the last 91 days as ever.
- **The insert answers the id alone,** by hand too, so that the role needs to read nothing else of a transaction.
- **The seeds bring back a demo repetition once both were stopped.** They write nothing while the demo person has any. A stopped one leaves no row, so with none left `just db-seed` starts the two again.
