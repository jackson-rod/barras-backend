# ADR-0055: A balance follows every move of money

Status: Accepted
Date: 2026-12-24

Supersedes ADR-0054. It keeps that decision and widens what moves a balance.

## Context

- ADR-0054 keeps an account's balance equal to its opening balance plus its income less its expenses. Two other things move an account's money: a transfer to another account of the person, and an investment bought from it or sold into it (BAR-114).
- Without them, a buy counts twice in the capital, once in the account and once in the investment, until the person corrects the balance by hand. A card's payment written as an expense counts the purchase twice in the month.
- A credit card is owed money from the day it is added.

## Decision

- **The balance is stored, and kept.** `balance = opening balance + income − expenses + transfers in − transfers out + what sales and withdrawals of investments brought − what their buys and deposits took`, at every moment. Each write changes the balances in the same database transaction, with the accounts' rows locked in the order of their ids, by one decision that is a pure function of the domain (ADR-0039). No read adds the sum up.
- **Transfers and buys are not transactions.** They live in rows of their own, so no month or budget counts them as income or expense.
- **Between two currencies the person writes both amounts.** Barras never converts a move of money: the rate is the bank's.
- **The opening balance is null until something first moves the account,** which stores it in the same step. Null reads as "nothing has moved it yet: the balance is the opening balance".
- **A correction by hand moves the opening balance** by the difference, and an update may leave the balance as it is, with `balance` as `null`.
- **A movement deleted after its account was archived** moves that account's opening balance, and its balance stays 0.
- **A balance may be below 0.** By hand, a person writes 0 or more, except on a credit card, whose balance below 0 is what is owed. The figures of Home and the sums of the snapshots follow the sign; an investment's value stays 0 or more.
- **Both balances stay between −10^18 and 10^18,** neither included, by a CHECK. A write that would pass a bound answers 409 `BALANCE_OUT_OF_RANGE` and changes nothing. A person whose snapshot's sum passes either bound is left out of that day whole, and the rest of the batch is written.
- **An account is archived only at exactly 0,** so that neither money nor a debt leaves a person's capital unseen.

## Consequences

- Home and the snapshots cost what they did: they read one column.
- The balance could drift if a write skipped the step. Every write goes through the one decision, and tests compare the stored balance with the sum.
- A write of an investment's movement may wait for a write of the account it names, and the other way round. The one order of the locks keeps them from waiting in a circle.
- A total, a class and a baseline may be below 0. There is no percent of change from 0 or less: the change shows its money alone.
- What an account held on a past day is still known only from its snapshots (ADR-0043).
