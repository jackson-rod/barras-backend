# BAR-114 plan: transfers, credit cards and buys that move an account

Ticket: BAR-114 (C-12), <https://trello.com/c/bQMmKekX>, its backend part. It amends the [stage 6 spec](../specs/BAR-43-capital.md), whose §9 Q2 the owner answered anew on 2026-12-24, and goes before BAR-45.

## Goal

Money that moves between a person's own accounts, or that they owe on a card, shows as what it is: never as spending, and never twice in their capital.

## The rules the owner approved

- A buy asks which account the money came from, and a sale where it went: an account of the person, or none. Between two currencies the person writes the amount.
- A transfer counts as neither income nor expense.
- A credit card is an account whose balance below 0 is what is owed. A purchase with it is an expense; paying it is a transfer.

## Decisions (R)

- **R1. One decision moves balances.** `ledger` works on postings, an account and what is added to it, below 0 when it takes away. A transaction, a transfer and a movement each say their postings, and one pure function applies them to the locked accounts (ADR-0039). The balance's rule becomes ADR-0055, which supersedes ADR-0054: `balance = opening balance + income − expenses + transfers in − transfers out + what sales and withdrawals brought − what buys and deposits took`.
- **R2. A transfer is a row of its own table,** `barras.transfers`, so no month, category or budget can count it. It holds the account it leaves and the one it reaches, two different active accounts of the person, `sent` and `received`, each over 0 in its account's currency, `occurredAt` under the rule of a transaction's date, and an optional note.
- **R3. Two currencies need two amounts.** Within one currency, the second amount is what the first is, and the request leaves it out. Between two, the person writes it: Barras never converts it, since the bank's rate is not ours. An amount missing between two currencies, or sent within one, answers 422 `CONVERTED_AMOUNT_NOT_VALID`, decided on the locked accounts. A transfer's `received` and a movement's account amount share the rule.
- **R4. A transfer is recorded, listed and deleted, not edited,** as a movement is (BAR-22 spec §3.7). Deleting one whose accounts are not both active answers `ACCOUNT_NOT_FOUND`, as a transaction does.
- **R5. A movement may name an account** (the owner approved it on 2026-12-24, deposits and withdrawals included)**:** `buy` and `deposit` take from it, `sell` and `withdrawal` bring to it. A deposit into a CDT counts twice today just as a buy does, since it adds to the investment's value and leaves the account as it was. `price_update`, `interest` and `dividend` name none: the first two move no money out of the investment, and a dividend that reaches an account is recorded as income. The boundary refuses one there as a field.
- **R6. In the investment's own currency, what moves is the movement's worth:** its amount, or quantity times unit price under the one rounding (ADR-0043). It may be 0, for units received free. A fee is an expense of its own.
- **R7. Deleting a movement gives back what it moved.** If its account was archived since, the balance stays 0 and the opening balance moves instead, so the sum holds. Refusing would leave a mistaken buy in the investment for good, since no account is unarchived.
- **R8. The order of the locks:** the person, `FOR KEY SHARE`; then the transaction's, the transfer's or the investment's row; then the accounts by id; then the category. A movement's record and deletion hold the person too, always, since a deletion learns of the account only once it holds the investment. Nothing takes one of the middle rows after an account.
- **R9. A card is the account kind `credit_card`,** with an institution. The person writes its balance by hand with either sign, below 0 for what they owe, since a card has a debt the day it is added. Every other kind keeps 0 or more: a create refuses the field, and an update, whose request carries no kind, answers 422 `BALANCE_NOT_ALLOWED`, as `INSTITUTION_NOT_ALLOWED` does.
- **R10. Home shows transfers in its latest activity,** a third `item`, `transfer`, with both accounts' names and both amounts. A sixth statement reads the newest 10. A card counts in the class `bank`, as every account does, and lowers the capital by what is owed.
- **R11. A person keeps at most 100,000 transfers,** then 409 `TRANSFER_LIMIT_REACHED`, counted as the transactions are.
- **R12. The account preselected is the app's business.** Each movement answers the account it named, so the app can offer the last one used.

## Contract

| Route | Access | Answer | Its own codes |
| --- | --- | --- | --- |
| `GET /api/v1/transfers` | `capital:read` | `Page<Transfer>`, newest first, by `account` if asked | `ACCOUNT_NOT_FOUND` |
| `POST /api/v1/transfers` | `capital:write` | `TransferRecorded`, 201: the transfer and both accounts | `ACCOUNT_NOT_FOUND`, `CONVERTED_AMOUNT_NOT_VALID`, `TRANSACTION_DATE_NOT_VALID`, `TRANSFER_LIMIT_REACHED`, `BALANCE_OUT_OF_RANGE` |
| `DELETE /api/v1/transfers/{id}` | `capital:write` | both accounts | `TRANSFER_NOT_FOUND`, `ACCOUNT_NOT_FOUND`, `BALANCE_OUT_OF_RANGE` |

- `POST /api/v1/investments/{id}/movements` takes `account`, `{ id, amount }` or `null`, `amount` only between two currencies. Its answer gains `account`, the account after it, or `null`. It adds `ACCOUNT_NOT_FOUND`, `CONVERTED_AMOUNT_NOT_VALID` and `BALANCE_OUT_OF_RANGE`.
- A movement answers `account`, `{ id, amount }` or `null`.
- `DELETE /api/v1/investments/{id}/movements/{movementId}` answers the investment and the account it changed, or `null`. That changes its shape; no app reads it yet.

## The tables

- `barras.transfers`: `id`, `user_id`, `from_account_id`, `to_account_id`, `sent`, `received`, `occurred_at`, `note`, `created_at`. The keys are the pairs with `user_id`, cascading through the accounts, each with an index led by the account, and an index on `(user_id, occurred_at DESC, id DESC)`. No key to `users`, as for the transactions.
- `barras.investment_movements` gains `account_id` and `account_amount`, both or neither, only on the four kinds of R5, with the composite key and an index of the rows that have one.
- `barras.accounts`: the CHECK of `kind` gains `credit_card`.
- `barras-ingest` gets no right on `transfers`, and loses those it had on `investment_movements`, which no job reads.

The code before this one cannot read a card, and deletes a movement without giving its money back. `infra/README.md`, The rollback, says so, and its repair adds the new terms to the sum.

## Where the build departs from the spec

What the spec and this plan left open, as built:

- **A transfer's JSON** is `fromAccountId`, `toAccountId`, `sent`, `sentCurrency`, `received`, `receivedCurrency`, `occurredAt` and `note`. Recording one answers `{ transfer, from, to }`, and deleting it `{ from, to }`. One account on both sides is refused at the field `toAccountId`.
- **Deleting a movement whose account was archived since** answers that account, at `0.00`, not `null`: its opening balance did change.
- **An account named by a kind that takes none** is refused at the boundary, at the field `account`. The domain's own answer, `MOVEMENT_KIND_NOT_ALLOWED`, is out of HTTP's reach.
- **Between two currencies the movement's worth is not looked at,** since the person's amount is what moves: a trade worth more than a balance holds is accepted there.
- **Home's `transfer`** carries `fromAccountName` and `toAccountName` beside the fields of a transfer, and no note.
- **The demo user's shares** are a new investment, not a buy of one they had, whose figures a local database may have moved since. What the card owes is what the shares are worth, so Home's total stays the one the seeded snapshots lead to.
- **The repair after a rollback** lists what each account is away from its sum before it sets the opening balances: the only trace of the money of a movement that the older code deleted. It does not add it to the balance, which the person may have corrected by hand since, and it skips and lists an account whose opening balance would pass the bounds (`infra/README.md`).

## Tasks

Each task ends with its own tests green and one commit through the hooks. One writer at a time.

1. **The ledger on postings,** with no change of behaviour; ADR-0055.
2. **Credit cards.** The kind, the migration, the balance by hand of either sign; Home of a person who owes more than they have.
3. **Transfers.** The table, the store and its fake, the use cases, the routes. The property test of the balance gains transfers; `int_` races of two transfers that cross, and of one beside an expense and beside the purge.
4. **Movements with an account.** The columns, the record and the deletion, two currencies, an account archived since. The property test gains movements; races of two buys from one account and of a buy beside the purge.
5. **Home.** The activity, the seeds with a card, a payment and a buy; `load_dashboard` with transfers, run once.
6. **The papers.** The spec's §2, §3.3, §3.13 to §3.15 and §9 Q2; a dated note in the BAR-22 spec §3.7; the work plan's row; README, `capital.md`, glossary, schema, `roles.sql`, the rollback and its repair with the test that runs it.
7. **Close.** One code review and one security audit of the whole branch, `just quality` on what changed, the push through the hooks, the pull request.
