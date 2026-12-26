# ADR-0058: Money for a goal is set aside, never moved

Status: Proposed
Date: 2026-12-25

## Context

- A goal says how much a person has saved and where that money is. The money already lies in an account or an investment that Barras knows, with a balance that follows every move of money (ADR-0055).
- If a contribution moved money, it would have to leave one account and enter another, and a goal is neither. The balance, the month and the budgets would each count it, as an expense that nobody made.
- A contribution is sent from a phone that may lose its signal, as an expense is (ADR-0056).

## Decision

- **A contribution says that part of what an account or an investment holds is for a goal.** It changes no balance, month, budget or figure of Home. Moving money between accounts is a transfer.
- **What is saved is what the person set aside,** never what an investment is worth that day.
- **Barras warns and refuses nothing when a place holds less than was set aside there.** An expense, a transfer or an archive never fails because of a goal.
- **Goals and contributions are made once, under the id the app gives them.** They join the records that ADR-0056 covers, under its one rule and its one limit of deleted records. This extends that decision and does not supersede it.

## Consequences

- A goal can be wrong: the person may spend the money and not say so. The answer shows, for each place, whether it still covers what was set aside.
- A goal kept in Bitcoin does not rise and fall with its price.
- The rule of the claims serves two modules, so it lives in the kernel, with one store of the claims.
