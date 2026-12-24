# BAR-45 plan: budgets

Ticket: BAR-45 (C-03), <https://trello.com/c/rGv8lF1s>. It carries out §3.6 and §3.7 of the [stage 6 spec](../specs/BAR-43-capital.md), with its parts of §3.14, §3.15 and §6.

## Goal

A person sets a limit for the month or the week, on one expense category or on all their spending, and sees how it is going.

## Decisions (R)

- **R1. The module `budgets`** owns `barras.budgets`, under `budgets:read` and `budgets:write`, which the role Trader gains. No plan limits it: the spec asks for none.
- **R2. What was spent comes from capital.** Budgets declares the port `Spending`; its bridge calls a use case of capital, `GetSpending`, which reads the person's zone and the clock once, then answers the current month and the current week, each with its first and last day and its `CashFlows`. It asks for the rates of both once.
- **R3. The month and the week are two reads at once** of the query the month already uses, over two ranges of the same index. The spec says one query. One that told both apart would split the sums at the edges of the week and round them in other places than `GET /api/v1/months` does, by a cent.
- **R4. Progress is a pure function** of a budget and the flows of its period: `spent`, `remaining`, `percent` with 2 decimals under the one rounding (ADR-0043), and `unconverted`, the expenses of the budget's category by currency without a rate. When the budget's own currency lacks a rate that its period needs, `progress` is `null`, since a part would be missing.
- **R5. One budget per category and period,** held by a unique index with `NULLS NOT DISTINCT`, so the total has one too. The insert says `ON CONFLICT DO NOTHING` and answers `BUDGET_EXISTS` when nothing was written: no error reaches Postgres's log, and two at once make one.
- **R6. The category is asked for before the write,** through the port `ExpenseCategories`: a default code is always good, an own one must be the person's, of expenses and active, else `CATEGORY_NOT_FOUND`. One archived between the question and the write leaves a budget on an archived category, which §3.4 of the spec already allows.
- **R7. A create holds the person first,** `FOR KEY SHARE`, as capital's writes do, so that its two references never meet the purge in a circle.
- **R8. The start is arithmetic on onboarding's answers,** read through the port `DeclaredProfile`. What onboarding lacks is `null`, and the categories come without an amount.

## Contract

| Route | Access | Answer | Its own codes |
| --- | --- | --- | --- |
| `GET /api/v1/budgets` | `budgets:read` | `Budgets` | |
| `GET /api/v1/budgets/start` | `budgets:read` | `BudgetStart` | |
| `POST /api/v1/budgets` | `budgets:write` | `Budget`, 201 | `CATEGORY_NOT_FOUND`, `BUDGET_EXISTS` |
| `PUT /api/v1/budgets/{id}` | `budgets:write` | `Budget` | `BUDGET_NOT_FOUND` |
| `DELETE /api/v1/budgets/{id}` | `budgets:write` | `NoData` | `BUDGET_NOT_FOUND` |

- `Budgets` holds `month` and `week`, each `{ first, last }`, the budgets oldest first, and the `sources` of the rates.
- `Budget` holds `id`, `category` (`{ code, id }`, one of the two `null`, or `null`), `period` (`month` or `week`), `limit`, `currency` and `progress`. A write answers it with its progress, computed as the list does.
- `BudgetStart` holds `monthlyLimit`, `{ limit, currency }` or `null`, and `categories`, each as a budget's, or `null`.
- `POST` takes `category`, `period`, `limit` and `currency`; `PUT` takes `limit` and `currency`.
- Every route may answer 503 `BUDGETS_UNAVAILABLE`.

## The table

`barras.budgets`: `id`, `user_id`, `category_code` or `category_id` or neither, `period`, `amount` over 0, `currency`, `created_at`, `updated_at`. `user_id` references `barras.users`, and `(category_id, user_id)` the person's category, both cascading, each with an index led by it. `barras-ingest` gets no right on it.

## Where the build departs from the spec

What the spec and this plan left open, or said otherwise, as built:

- **`Figure`, the sum of money, moved to the kernel** from capital, since both modules add figures up and a module depends on no other.
- **Budgets declares no `PersonZone`.** The spec's §3.5 said each module does; capital's `GetSpending` reads the zone and gives each period its days (R2). And the spending is two reads, not one query (R3). The spec's §3.5 and §3.6 now say both.
- **Only the expenses reach the rates.** `GetSpending` drops the incomes before it asks for them, since one on a day without a rate would leave its budget's currency without progress. `GET /months` counts both, so there a currency may be missing that a budget shows; where both show it, the expenses are the same to the cent.
- **A `category` left out of a `POST`** means the same as `null`: all expenses.
- **A category in an answer** has the shape a transaction's has, `{ code, id }` with the other `null`.
- **`progress` is also `null`** when one of its numbers is past what a figure holds, such as the percent of a limit of 0.01 against a very large sum.
- **`percent` is rounded,** so `100.00` may be just under the limit or just past it. The sign of `remaining` says which.
- **A write reads what was spent, and the category, before it writes,** so that an outage leaves no budget behind an error.
- **A create of a person deleted meanwhile** answers `BUDGETS_UNAVAILABLE`, its cause in the log.
- **`monthlyLimit` is `null` when it comes to nothing,** as with an own plan that spends 0 %, since a limit is over 0. It is in the income's currency.
- **The demo user's budgets** are written only while they have none.

## Tasks

Each task ends with its own tests green and one commit through the hooks. One writer at a time.

1. **What was spent.** The week in `DaysInZone`; capital's `GetSpending`; the month's figures and this one's equal to the cent; a week across two months and two years; 23:30 in Bogotá on the last day.
2. **Budgets.** The module, the permissions, the table, the store and its fake, progress, the use cases, the bridges, the routes. e2e of create, update, delete and progress; the limit exactly met and passed; an expense in another currency, one without a rate, one edited out of the category; two creates at once; another person's budget and category; a create beside the purge.
3. **The start.** `DeclaredProfile`, its bridge and its route.
4. **The papers.** The spec where the build departs from it; the module's README, `.claude/rules/budgets.md` with its row in `CLAUDE.md`, the glossary, the schema, `roles.sql`, a budget in the seeds.
5. **Close.** One code review and one security audit of the whole branch, `just quality` on what changed, the push through the hooks, the pull request.
