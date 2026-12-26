# BAR-115 plan: an expense or an income that repeats every month

Ticket: BAR-115 (C-13), <https://trello.com/c/hnOvj8xF>. It carries out §3.17 of the [stage 6 spec](../specs/BAR-43-capital.md) and [ADR-0059](../adr/0059-what-a-person-asked-to-repeat-records-itself.md). The owner approved both on 2026-12-26.

## Goal

The rent is written once and recorded on its day of each month, once a month, whatever runs twice, late or beside it.

## Decisions (R)

- **R1. The calendar is pure,** in `domain/repetition.rs`: `RepetitionDay` (1 to 31), its day in a month, the first `next_on` after a transaction, the next one after a record, and the next one after a change of day. It works on dates in the person's zone and reads no clock. A change keeps the month of `next_on`, or takes the one after when the new day of it is before today; it never goes back to a month recorded.
- **R2. `next_on` is the only memory of what was recorded.** The step that adds the transaction moves it on, under the repetition's row lock. No query asks whether a transaction exists.
- **R3. Starting one is part of `record_first`'s step,** after the accounts and the category are locked, and after an advisory lock of the person's repetitions, under which the 50 are counted. `Content` gains the optional line `repeatsMonthly`, absent unless true, so that the digests of older apps stay. A repeat of the request makes nothing.
- **R4. The order of locks:** the person, the claim, the repetition's row, the accounts by id, the category. An archive of an account takes no lock of a repetition: that an account is archived is read, never stored.
- **R5. The job, `record_repetitions`, runs every hour.** The use case asks for the ids due, 1,000 a page after the last id, so that one it cannot record never holds the others back; each is then recorded in a step of its own. "Due" is decided in SQL with the zone of the person's settings joined in, Bogotá when they have none, if `data.md` and `modules.md` allow that join; otherwise the candidates come by the latest date on Earth, their zones through a port in one query, and the domain decides. The locked row is judged again before the record, so that a change since the page counts.
- **R6. A step records one month.** One that is several months late takes several steps in the run, oldest first.
- **R7. The id is the server's,** a UUID version 7 with no claim, as the seeds' are: a deletion gives it a deleted one (BAR-116 plan R7).
- **R8. What cannot be recorded stays due:** the limits and a balance out of range. The run succeeds and logs how many were recorded and how many were passed over. A failure of the store fails the run.
- **R9. The category** is locked but may be archived in the job's step alone. By hand it must be active, as today; a change of a repetition that keeps its archived category is allowed.
- **R10. The role `barras_ingest`** gets on `transactions` INSERT, and SELECT of the columns a count and the insert's answer need; on `categories` and `record_claims`, SELECT of the columns the step reads; on `accounts` and `repetitions`, what the default gives. A column that a lock needs is granted narrowly and said here. `int_roles` checks that it can run the job and can neither change nor delete a transaction nor read its amount or note.

## Tasks

1. **The domain and the use cases,** with their fakes: the calendar, `Repetition`, the port `RepetitionStore`, starting one in `RecordTransaction`, `ListRepetitions`, `ChangeRepetition`, `StopRepetition`, `RecordRepetitions`.
2. **The store:** two migrations (`barras.repetitions`; `barras.transactions.repeated`), the repository, `int_` tests with the races of the spec §6, `int_cascade`, `int_purge_size`.
3. **The routes and the job:** the DTOs, `repeatsMonthly` and `repeated`, the three routes, the wiring, `apps/ingest/src/repetitions.rs`, the roles, e2e, `openapi.json`, a seed.
4. **The papers:** `capital.md`, `jobs.md`, `staging.md`, the glossary, the schema, the READMEs, the work plan.
5. **Close:** one review and one audit of the whole branch, `just quality` on what changed, the push through the hooks, the pull request.
