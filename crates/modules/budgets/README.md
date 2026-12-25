# budgets

The module `barras-budgets`: a person's limits on what they spend (BAR-43 spec §3.6; BAR-45 plan). A
budget is a limit for each month or for each week, from Monday to Sunday in the person's time zone,
on one category of expenses or on all of them together. A person has at most one per category and
period, and one per period for the total. No plan limits it.

Only the limit is kept. How a budget is going, its progress, is added up on every read, for the
current period alone, and it agrees to the cent with what `GET /api/v1/months` answers.

## Routes

| Route | Permission | Use case | Codes besides the common ones |
| --- | --- | --- | --- |
| `GET /api/v1/budgets` | `budgets:read` | `ListBudgets` | `BUDGETS_UNAVAILABLE` |
| `GET /api/v1/budgets/start` | `budgets:read` | `GetStart` | `BUDGETS_UNAVAILABLE` |
| `POST /api/v1/budgets` | `budgets:write` | `CreateBudget` | `BUDGETS_UNAVAILABLE`, `BUDGET_EXISTS`, `CATEGORY_NOT_FOUND`, `VALIDATION_FAILED` |
| `PUT /api/v1/budgets/{id}` | `budgets:write` | `UpdateBudget` | `BUDGETS_UNAVAILABLE`, `BUDGET_NOT_FOUND`, `VALIDATION_FAILED` |
| `DELETE /api/v1/budgets/{id}` | `budgets:write` | `DeleteBudget` | `BUDGETS_UNAVAILABLE`, `BUDGET_NOT_FOUND` |

Each is signed in, so each also answers the bearer guard's codes. An id of another person's answers
as one that does not exist. A `category` that is `null` or left out means all expenses together.

## Use cases

Each holds its ports as public fields and has one `execute`.

- `ListBudgets`: the person's budgets, oldest first, each with its progress, the first and the last
  day of the current month and week, and whom the rates are owed to. It reads the budgets and what
  was spent at once.
- `GetStart`: what a first budget may start from, by arithmetic on what the person said at the
  onboarding, never on what others spend. It creates nothing.
- `CreateBudget`: a budget on a category everyone has, on an active one of expenses of the person's
  own, or on all expenses. It asks for the category and for what was spent before it writes, so that
  an outage leaves no budget behind an error.
- `UpdateBudget`: another limit and currency, which count for the current period at once. The
  category and the period never change.
- `DeleteBudget`: the budget gone for good, whatever became of its category.

## Ports

- `BudgetStore`: `list`, `create`, `update` and `delete`, each with the person's id beside the
  budget's. A create on a category and period that have one answers `BUDGET_EXISTS`, two at once
  included.
- `Spending`: `current`, what the person spent in the current month and week, by category and in
  every offered currency at once. Capital knows it, so the composition root bridges it to capital's
  `GetSpending`, in `apps/api/src/spending.rs`, which reads the person's zone and the clock.
- `ExpenseCategories`: `takes_budget`, whether an id is an active category of expenses of the
  person's own. The composition root bridges it to capital's `ListCategories`, in
  `apps/api/src/expense_categories.rs`.
- `DeclaredProfile`: `of`, the income, the part of it the plan spends and the categories of the fixed
  expenses a person gave at the onboarding. Settings keeps them, so the composition root bridges it
  to settings' `GetOnboarding`, in `apps/api/src/declared_profile.rs`.

The fakes, in memory and able to fail, are in `src/testing.rs`, behind the `testing` feature.

## Domain

- `Budget`: its category, `None` for all expenses, its `Period`, its `Limit` and its currency.
- `Limit`: an amount over 0, at two places, whose `Debug` hides it.
- `Progress`: what was spent, what remains, below 0 past the limit, the percent, and
  `unconverted`, the budget's expenses in a currency without a rate on their day, which the rest does
  not count. The percent is rounded, so only the sign of what remains says whether the limit is
  passed. A budget whose own currency lacks a rate its period needs has none, rather than one with a
  part missing (R4), nor has one whose `remaining` or `percent` no figure holds.
- `BudgetStart`: the monthly limit, the net income times the part of it the plan spends, in the
  income's currency, and the categories of the fixed expenses, without an amount. Each is `None` when
  the onboarding lacks what it needs, and the limit also when it comes to nothing.

## Tables

It owns `barras.budgets`, in `crates/adapters/postgres/src/budgets/`, and reads no other. A unique
index with `NULLS NOT DISTINCT` holds one budget per category and period. A create holds the person
first, `FOR KEY SHARE`, so that it never meets the purge in a circle (R7). A budget goes with its
person, and with its category, which only the deletion of the person deletes.

`seeds/20261224230000_demo_budgets.sql` gives the demo user four: for the month, all expenses,
groceries and the category they made; for the week, dining.
