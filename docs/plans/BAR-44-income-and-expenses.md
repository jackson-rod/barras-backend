# BAR-44 plan: income, expenses and categories

Ticket: BAR-44 (C-02), <https://trello.com/c/tB5s0sST>. It carries out §3.2 to §3.5 and §3.8 of the [stage 6 spec](../specs/BAR-43-capital.md), with its parts of §3.14, §3.15 and §6.

## Goal

A person records an income or an expense, and the account's balance, the month and Home follow at once.

## Decisions (R)

- **R1. `opening_balance` is null until the account's first transaction.** Null reads as "no transaction yet: the balance is the opening balance". So the migration rewrites no row, and the code before this one, which writes `balance` alone, stays right on every account, since it cannot record a transaction. The first transaction stores the opening balance in the same step; from then on every write keeps both. No contract migration follows. The gap is the code before this one, in the seconds of a deploy or after a rollback: a balance it corrects on an account that has a transaction leaves `opening_balance` as it was, and it cannot read a balance below 0. `infra/README.md`, The rollback, says so and holds the statement that repairs the opening balances.
- **R2. Two types for a balance.** `Balance` becomes signed, between −10^18 and 10^18, neither included. What the person writes by hand keeps today's rule, 0 or more, in a type of its own at the boundary. `Value` does not change: investments stay at 0 or more. A snapshot's sum, `DaySum.amount`, takes a signed type.
- **R3. One pure function decides a write.** Given the locked transaction as it stands, the locked accounts and the change, it answers each account's new balance or the error. The store calls it inside its step, and so does the fake (ADR-0039).
- **R4. The order of the locks:** the person, `FOR KEY SHARE`, then the transaction's row, then the accounts by id. Correcting a balance and archiving lock the account's row alone, as today. No step takes a transaction's row after an account's, so two writes never wait for each other in a circle.
- **R5. A write on a transaction whose account is archived answers `ACCOUNT_NOT_FOUND`,** its old account as well as its new one.
- **R6. The time zone is a kernel type, `TimeZone`:** 1 to 64 characters of `A-Z a-z 0-9 _ + - /`. Settings, capital and, later, budgets use it. Only a save asks Postgres whether the name exists; a name it does not hold is a field of `VALIDATION_FAILED`.
- **R7. The month is a kernel type, `Month`,** `YYYY-MM`, which budgets will use too. Its two ends become instants in SQL, `AT TIME ZONE`, before the query compares them with `occurred_at`.
- **R8. The month's query answers sums** by kind, category, currency and Bogotá day, one statement on the read pool. The use case asks `ExchangeRates` for those days once, then converts each sum in every offered currency and adds.
- **R9. The plan's limit on months lives in the use case,** as the chart's does: the current month in the person's zone, the one before and those to come are free; an older one needs `FullHistory`, else `PLAN_REQUIRED`. The answer about Lite (spec §9) is about how far back it sees, and a month to come answers zeros, since no transaction is dated in the future.
- **R10. Home reads the newest 10 of each kind,** by two statements in the same moment, and the domain merges them into 10, by `occurredAt` then id. The dashboard then has five statements.
- **R11. A category in the database** is `category_code` or `category_id`, exactly one. The kind of an own category must be the transaction's; the store reads it in the same step. Archiving a category locks its row, so no transaction takes one while it is being archived.
- **R12. Another person's account or category cannot be stored:** `barras.accounts` and `barras.categories` gain `UNIQUE (id, user_id)`, and the references are composite.

## Where the build departs from the spec

- **`transactions` has no key to `users`**, though the spec's §3.15 gives one to each `user_id`. Its keys are the pairs `(account_id, user_id)` and `(category_id, user_id)`, which hold the account and the category to the same person, and a person's transactions go by the cascade through their accounts. A key to `users` would add only a check on every insert.
- **A person makes at most 200 categories, archived ones included,** beside the spec's 30 active (§3.4). An archived category is kept for good and `GET /api/v1/categories` answers them all without a cursor, so a person who created and archived in turn would make the list grow without end. The 201st answers `CATEGORY_LIMIT_REACHED` too.
- **A person makes at most 200 accounts, archived ones included,** beside the 50 active of the BAR-22 spec (§3.4): the deletion of a person goes account by account. The 201st answers `ACCOUNT_LIMIT_REACHED` too.
- **A person keeps at most 100,000 transactions,** some 27 a day for ten years, where the spec sets no limit; a deletion makes room. The next answers 409 `TRANSACTION_LIMIT_REACHED`. The record counts them in its step, from the index alone, and takes no lock for it, so records at once may leave a few over the limit, which does no harm.

## A write and the purge

The purge holds the person `FOR UPDATE`, then reaches the accounts and the transactions by the cascade. A write that locked a transaction first would meet it in a circle, so each write holds the person first, `FOR KEY SHARE`, as a passkey's sign-in does. The purge passes over a person a write holds, and its next run deletes them. A write that finds the person held by the purge waits, holding nothing the purge reaches, and then answers `ACCOUNT_NOT_FOUND` or `TRANSACTION_NOT_FOUND`. It closes no other circle: whoever else locks a person's row while holding rows of theirs does so by a foreign key, `FOR KEY SHARE` too, which waits for no write here.

## Contract

The routes of the spec's §3.14 for transactions, categories and months, and:

- `PUT /api/v1/settings/time-zone`, `settings:write`, takes `{ timeZone }` and answers the settings, which gain `timeZone`, `America/Bogota` until one is saved.
- `PUT /api/v1/accounts/{id}`: `balance` may be `null`, "leave it"; it adds `BALANCE_OUT_OF_RANGE`.
- `Dashboard.activity`: each item is a `movement` or a `transaction`, told apart by `item`.

## Tasks

Each task ends with its own tests green and one commit through the hooks. One writer at a time.

1. **The time zone.** `TimeZone` in the kernel; the column; settings' use case, store and route; e2e with a name Postgres does not hold.
2. **A balance below zero.** The migration of the CHECKs, `opening_balance` and `UNIQUE (id, user_id)`; the types of R2; the snapshots' job on both bounds; `balance: null`; Home on the days after an overdrawn night; ADR-0054.
3. **Categories.** `ExpenseCategory` and the income codes; the table; list, create, rename, archive; the limit and the name taken, under a lock.
4. **Transactions.** The table; the decision of R3; record, edit, delete, list with its cursor and filters. The property test of the balance; the races of the spec's §6.
5. **The month.** `Month`; the query; the summary in every currency; the plan's limit; 23:30 in Bogotá on the last day, a zone changed, February and the turn of the year.
6. **Home.** The activity of both kinds; the seeds; `load_dashboard` with transactions, run once.
7. **The papers.** Capital's and settings' README, `capital.md`, the glossary, the schema, `roles.sql`, with `barras_ingest` holding no right on the two new tables, and the row of BAR-115 in the work plan.
8. **Close.** One code review and one security audit of the whole branch, `just quality` on what changed, the push through the hooks, the pull request.

`roles.sql` goes with the task that creates each table, since `int_` tests hold it to the schema.

## Risks

- **The balance drifts.** R3 and R4, the property test, and an `int_` test that adds the stored transactions and compares.
- **The change of `activity` breaks a reader.** No released app reads it.
- **Home slows down.** The new statement reads 10 rows by index; `load_dashboard` says.
