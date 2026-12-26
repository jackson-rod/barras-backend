# BAR-117: an end to the investments a person makes

Ticket C-15. Its rule is that of the accounts, in the [spec of Home](../specs/BAR-22-home.md) §3.5.

## Why

A person holds at most 50 active investments, but could archive one and open another without end. An archived one stays, with up to 5,000 movements, and the deletion of the person deletes them all in one transaction of at most 30 seconds. So nothing bounded the time that deletion takes. The security audit of BAR-114 found it.

## Decisions

- **R1. 200 in all,** the archived ones included, as with the accounts: `INVESTMENT_TOTAL_LIMIT`. The next answers `INVESTMENT_LIMIT_REACHED`, the code of the 51st active one: the app needs no new text.
- **R2. One count, under the lock that is there.** `may_add_investment` takes both numbers, and the store reads them in one statement, after the person's lock on their investments. Two creates at once cannot both pass.
- **R3. No migration.** A person who holds more keeps them, and opens no other. A repeat of a create that was made still answers it, since the claim is judged before the limit.

## Tests

- The limit in the domain, the use case and the store, each with every investment archived.
- `int_purge_size` with 200 investments and their 1,000,000 movements: the deletion stays within its 5 seconds, which a sign-in and a snapshot batch wait for its lock. It runs alone, and its fill checks no key: with four times the movements, CI's two minutes for a test went in the fill.
