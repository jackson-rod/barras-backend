# ADR-0054: A balance kept with its transactions

Status: Superseded by ADR-0055
Date: 2026-12-24

## Context

- An account's balance was what its person last wrote by hand, 0 or more (BAR-22 spec §3.4). Stage 6 brings income and expenses, and each one changes the balance of its account (BAR-43 spec §3.2).
- Home and the job of the capital snapshots read every balance. Home has 80 ms at p95 (ADR-0014), and an account may gather thousands of transactions.
- An expense may be larger than what the account is said to hold: a real overdraft, or a balance the person never brought up to date. Refusing it would lose the expense, and stopping the balance at 0 would hide what is owed.
- A person corrects a balance by hand when it no longer matches their bank.

## Decision

- **The balance is stored, and kept.** `balance = opening balance + income − expenses` of the account, at every moment. A write of a transaction changes the balance in the same database transaction, with the account's row locked, by a decision that is a pure function of the domain (ADR-0039). No read adds the transactions up.
- **The opening balance is null until the first transaction,** which stores it in the same step. Null reads as "no transaction yet: the balance is the opening balance". So no row is rewritten, and code that writes the balance alone stays right on an account without transactions.
- **A correction by hand moves the opening balance** by the difference. No transaction is made up for it, so no month shows money that never moved.
- **An update may leave the balance as it is,** with `balance` as `null`, so that a new name sent from a phone that has not refreshed undoes no expense.
- **A balance may be below 0** through its transactions. What a person writes by hand stays 0 or more. The figures of Home and the sums of the snapshots follow the sign; an investment's value stays 0 or more.
- **Both balances stay between −10^18 and 10^18,** neither included, by a CHECK. A write that would pass a bound answers 409 `BALANCE_OUT_OF_RANGE` and changes nothing. A person whose snapshot's sum passes either bound is left out of that day whole, and the rest of the batch is written.
- **An account is archived only at exactly 0,** as before, so that neither money nor a debt leaves a person's capital unseen.

## Consequences

- Home and the snapshots cost what they did: they read one column.
- The balance could drift from its transactions if a write skipped the step. Every such write goes through the one decision, and tests compare the stored balance with the sum.
- Two writes on one account wait for each other.
- A total, a class and a baseline may be below 0. There is no percent of change from 0 or less: the change shows its money alone.
- What an account held on a past day is still known only from its snapshots (ADR-0043): a correction moves the opening balance, and does not say when the difference arose.
