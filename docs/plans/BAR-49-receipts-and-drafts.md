# BAR-49 plan: a receipt becomes a draft

Ticket: BAR-49 (C-07), <https://trello.com/c/f2F2heV5>. It carries out §3.9 and §3.10 of the [stage 6 spec](../specs/BAR-43-capital.md), with their parts of §3.14 to §3.16, §5 and §6, and [ADR-0057](../adr/0057-a-receipt-is-read-on-the-phone-and-by-our-own-rules.md). The backend alone: the camera and the reading on the phone come with the app.

## Goal

The text of a receipt becomes a draft with its merchant, date and total. The person confirms it as an expense or discards it, and nothing counts before.

## Decisions (R)

- **R1. The drafts come first, the rules after.** The table, the confirmation and the job do not depend on how a receipt reads. The rules wait for the test on real receipts, whose photos and texts never enter the repository; its tests use invented receipts in the shapes found.
- **R2. A confirmation takes the transaction's `id`** and claims it, as `POST /transactions` does (ADR-0056). Sent again, it answers 200 with what it recorded, so the app can tell a repeat from an error. A second confirmation under another id answers `DRAFT_NOT_FOUND`. This goes further than the spec's §3.9 and §3.16, which answered 404 to both; the spec is changed to say so. The locks go in this order: person, claim, draft, accounts by id, category.
- **R3. The fingerprint** is an HMAC-SHA256 under `API_DRAFT_KEY` of the person's id, the source and the text of the lines in their order, each delimited, without their corners. The module declares a port for it and the crypto adapter makes it. The key follows `API_RETENTION_KEY` in all: a secret, refused outside local when it is the example's.
- **R4. One table, `barras.transaction_drafts`,** for the three sources, with the states `ready`, `unreadable`, `confirmed`, `discarded` and `expired`. A CHECK holds that only a `ready` one keeps what was read. The transaction it became is a reference that turns null when that transaction is deleted, which is what lets the same receipt be read again.
- **R5. Bounds.** At most 100 open drafts a person, and 100,000 rows in all, since a fingerprint outlives its draft; past either, 409 `DRAFT_LIMIT_REACHED`. The same text again is never refused by them. Readings have a rate limit of 60 an hour a person, through the limiter that exists.
- **R6. `possibleDuplicate`** is computed on reading, never stored: the closest in time of the transactions of §3.9, one query for a page, among the 1,000 newest of those days.
- **R7. Expiry** is a daily job of `barras-ingest` that erases what `ready` drafts over 30 days old hold, in batches. Its role has only the columns that needs.
- **R8. The rules are a pure function** from lines with corners to a merchant, a date and a total. The receipt is straightened by its lines' corners and the pieces that share a row are joined first. Two amounts that could both be the total leave it empty. A reading with neither a total nor a date is `unreadable`.

## Tasks

1. **Drafts.** Domain, ports, fakes, migration, store, fingerprint, configuration, roles, and `GET /drafts`, `GET /drafts/{id}`, `POST /drafts/{id}/confirm`, `DELETE /drafts/{id}`, end to end.
2. **Expiry.** The job, its role and its tests.
3. **The test on real receipts,** outside the repository: how often each part comes out right. Its figures go in the pull request.
4. **The rules and `POST /receipts`,** end to end.
5. **The papers.** `capital.md`, `jobs.md`, `staging.md`, `configuration.md`, the spec where the build departs, the glossary, the schema, the READMEs, the lists that name tables, `int_purge_size` with the most drafts.
6. **Close.** One code review and one security audit of the whole branch, `just quality`, `just load-dashboard`, the push through the hooks, the pull request.

## Tests that decide it

- An open draft changes no balance, month or budget.
- Two confirmations at once record one transaction; a repeat answers it again; a confirmation refused by its account or its date leaves the draft open.
- The same text twice, and twice at once, makes one draft. After a discard or a deleted transaction it is read again on the same row; while its transaction exists it answers `RECEIPT_ALREADY_RECORDED`.
- Another person's draft answers as one that does not exist.
- A merchant and a line of a receipt appear in no log, `Debug`, error or panic.
- The total among a subtotal, a tax, the cash and the change; a date in each order; thousands with points and with commas; no total at all.

## Where the build departs

Tasks 1 and 2, as built:

- **`possibleDuplicate` is the transaction itself,** not its id: no route reads one transaction by its id, and the app has to show it.
- **What counts as open (R5).** The 100 are the `ready` drafts, those the list shows. An `unreadable` one holds nothing: it counts among the 100,000 rows, and the job leaves it. The person may still read, confirm or discard it by its id.
- **A source read again meets neither bound,** a discarded one included, so a person may pass the 100 by reading again what they discarded. R5 asks it, and the 100,000 rows still bound them.
- **The deletion of a transaction locks its accounts before the draft it came from,** the reverse of a confirmation, since the draft's key turns null inside that `DELETE`. It is no cycle: that draft is confirmed, and no step locks an account while it holds one. `int_drafts` makes the two meet.
- **The currency of a draft is checked by its shape alone,** not against `barras.currencies`: a receipt may be in one no account may have.
- **A seed** gives the demo user two drafts, since no route makes one yet.
- **The job runs at 04:00 in Bogotá,** after those that prune. A restart of the machine at that hour only delays it: the runner runs a missed daily slot at its next start.
- **A date the table cannot hold,** before 1900 or past 9999, is kept as one that could not be told. One in the future is kept as read, and a confirmation refuses it.
- **The possible duplicate may be of either kind,** an income for an expense, since R6 names the amount, the currency, the days and the account alone.
- **A confirmation judges the date before it looks for the draft,** as every use case judges what it can before the store.
- **A person purged while their receipt is read** gets `CAPITAL_UNAVAILABLE` from the reading, whose row has no person left to belong to.

Task 4, as built:

- **A line comes with four corners, not a box.** The upright rectangle around a tilted text does not say its tilt, and at 3 degrees the total took the amount of another row. The direction of the receipt is a median of its lines', each weighed by its length, in whole numbers. A photo on its side or upside down reads too.
- **An amount that may belong to two rows leaves the total empty,** and the amount under a label alone is taken only when it says nothing else and stands clear of the rows around it.
- **Letters glued to an amount still leave it empty:** the recognizer puts them in the place of a digit too. An amount to pay that cannot be read leaves the total empty, whatever a plain total says.
- **Spaces around the separators of a date** are taken when its year has four digits.
- **The rules were first written on invented receipts,** before the test on real ones (task 3), which ran on five, not the ten or more first meant: the owner chose to go on with those. The first pass read the shop and the date of the first two and the total and the currency of one; two rules came of it, the starred total and the doubted `€`. The third left its total empty and gave the label `SUBTOTAL/TOTAL`. The fourth and the fifth read right at once, but for the time of one, printed twice a few seconds apart. Five receipts say little of how often the rules are right: more of them, and what people correct in their drafts, will.
- **`ReadReceipt` is a use case over `KeepReading`,** which stays apart for the statements and the wallet.
- **`DRAFT_LIMIT_REACHED` and `RATE_LIMITED`** join the codes the spec listed for the route.
- **A body that breaks a rule is refused before it is counted,** as in the sign-in routes.
- **A tip the shop only proposes leaves the total empty** when it changes it: nothing on the paper says whether it was paid. So does a plain total above the one to pay on a receipt with a tip, and a payment of the total and the tip together.
- **Two times beside one date keep the date** and drop the time, unless they are of the same minute: every time is cut to its minute, since a receipt may print the moment of the purchase and, seconds later, its own.
- **A letter alone before an amount spoils it,** as in `S45.900`, which may be `$45.900` or `545.900`. So does a minus, set apart or not.
- **The words of an authorization or of a due day** reach a date up to three rows below them, or before them on their own row. The authorization of a card payment does too, so a voucher that prints it just over its date may lose the date: none is better than another's.
- **`possibleDuplicate` is sought among the 1,000 newest transactions of its 6 days.** Without a bound, a page read all of them once for each draft. Past it only a hint is lost.
- **A year is from 2000 to 2099,** and one of two digits is only read last: `26/12/25` is 26 December 2025.
