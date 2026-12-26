# BAR-118: the deletion of the largest person

Date: 2026-12-26. Ticket: BAR-118 (C-16), <https://trello.com/c/KDAF93K9>. No spec of its own: it changes no contract with the app.

## What was found

`int_purge_size` failed in the CI of pull request 60: the largest person was purged in 5.22 s, against a limit of 5. The same test takes 3.4 s on a development machine. No index is missing. Almost half of the time goes in the 1,000,000 movements of their investments.

The 5 seconds came from two who wait for the purge's lock on the person (BAR-112 plan S7): a batch of the daily snapshots, which holds up to 1,000 people, and a sign-in of the same person.

## Decisions

- **R1. The batch passes over a person being purged.** It takes its people `FOR KEY SHARE SKIP LOCKED`. Only a purge takes a person `FOR UPDATE`, so only somebody being deleted is passed over, and one slow deletion no longer fails the day of 999 others. If that purge then rolls back, or finds the deletion cancelled in that same moment, that person has no snapshot of that day unless the job runs again: one point of a chart, against a whole batch.
- **R2. The test's limit is 10 seconds.** The one who still waits is the person being deleted, if they sign in at that moment: past 5 seconds their request fails, and asked again later it meets no lock. So 5 seconds is no longer a promise to others. The 10 are a guard, a third of the purge's own ceiling of 30, against an index that goes missing or a table that grows without a limit.
- **R3. The foreign key of `refresh_tokens.replaced_by` stays.** Its check is made for each of the 150,000 tokens. Without it the deletion took 16 to 26 % less in two rounds that varied as much as that between them, too little for the slower machine. And the key is what keeps a token whose successor is missing from being read as one whose successor is unused.
- **R4. The order of the deletes stays.** Deleting the movements, the investments or the transactions first, by the person, gained nothing clear, or cost more.

## Tasks

1. `int_identity`: a batch beside a purge ends while the purge still holds the person. Then the lock of the batch, and `.sqlx`.
2. `int_purge_size` at 10 seconds, and the documents that say 5 or that the batch waits.
