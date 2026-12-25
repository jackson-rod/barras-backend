# ADR-0056: A record is made once, under the id the app gives it

Status: Accepted
Date: 2026-12-24

## Context

- A phone that loses its signal does not know whether its request arrived. Sent again, it records the same expense, transfer or buy twice, and moves the balance twice. Until BAR-116 the contract told the app to read the list first, which cannot tell a repeat from a second, equal coffee.
- A record can change or go between the two tries: an edit, a deletion, an account archived. And the server may store a date other than the one sent, since it cuts one a little ahead of its clock back to the clock (`movement_date::recorded_at`).

## Decision

- **The app makes the id,** a UUID version 7 as every id is (ADR-0008), before it first sends the record, and sends the same one on every try. The id is a required field of the body. It covers an income or an expense, a transfer, a movement of an investment, an account and an investment.
- **The server claims the id first,** in the same database transaction as the record, before any limit, account or balance is looked at. The claim is a row of `barras.record_claims`: the id, unique among everyone's; the person; the kind; the SHA-256 of what was sent; and when the record was deleted, if it was.
- **What was sent is compared, not what was stored:** the parsed content, so `5` and `5.00` are equal, with the date as sent, before it is cut to the clock.
- **A repeat with the same content** answers 200 with the record and its accounts as they are now, and changes nothing. The first answers 201.
- **The same id with other content, or an id another person used,** answers 409 `RECORD_ID_TAKEN`, one code for both, so that it never tells whose it is.
- **An id whose record the person deleted** answers them 409 `RECORD_DELETED`, whatever the content, and nothing comes back. The deletion erases the digest: nothing of the content is kept.
- **An id is good for 90 days.** One whose own time is more than 90 days old, or more than a day ahead of the server's clock, is refused with 422 `VALIDATION_FAILED` unless it is claimed already. So the claim of a deleted record is needed no longer than that, 91 days, and a later record or deletion of the person clears the expired ones, at most 1,000 at a time.
- **A person deletes at most 100,000 records in those 91 days** before they make no other transaction, transfer or movement: a first try answers 409 with the limit code of its kind. A repeat still answers, and a deletion is never refused. Without it, a loop of records and deletions would leave claims without end, until that person could not be deleted.
- The choice between a first, a repeat and a refusal is a pure function of the domain, which the store and the fakes call (ADR-0039).

## Consequences

- The app may retry blindly, and may keep a record made without signal for up to 90 days.
- Two equal expenses with two ids are two expenses.
- Each record costs one more row, written in the same step. The largest person has some 550,000, 100,000 of them of deleted records, which the purge deletes with the rest.
- An edit leaves the digest as it is, that of what was first sent, for as long as the record lives: a late repeat must still match. So of a text the person changed, the digest of the first stays until they delete the record.
- Two tries at once are put in order by the unique key: the second waits for the first, then reads what it left.
- An app that made a new id on each try would lose the protection. The server cannot tell; the contract says it.
- Whoever creates a new kind of record that holds money gives it a claim.
