---
paths:
  - "crates/modules/budgets/**"
  - "**/src/budgets/**"
  - "**/src/budgets.rs"
  - "**/tests/**/*budgets*.rs"
  - "apps/api/src/{spending,expense_categories,declared_profile}.rs"
---

# Budgets

- A budget is a limit for each month or each week, on one category of expenses or on all of them, at most one per category and period and one per period for the total: `BUDGET_EXISTS`. The unique index of `barras.budgets` holds it, `NULLS NOT DISTINCT`, and the insert says `ON CONFLICT DO NOTHING`, so that no error reaches Postgres's log. No plan limits budgets (BAR-43 spec §3.6; BAR-45 plan R1, R5).
- Only the limit and the currency change; the category and the period never do (BAR-43 spec §3.6).
- Progress is computed on every read, by `Progress`, and never stored. It is for the current month or week alone, in the person's time zone, a week from Monday to Sunday (BAR-43 spec §3.6).
- What was spent comes from capital, through the port `Spending`, bridged to `GetSpending`: budgets reads no table of capital's, no zone and no rate. It counts expenses alone from before the rates are asked for: an income without a rate must not blank a budget. The month and the week are two reads of the query `GET /api/v1/months` runs, so that they agree with it to the cent: never one query that splits the sums at the edges of the week (BAR-45 plan R2, R3).
- An expense without a rate on its day is left out of `spent` and listed in `unconverted`. When the budget's own currency lacks a rate its period needs, `progress` is `null`: never a figure with a part missing (BAR-45 plan R4).
- A create or a change reads what was spent before it writes, so that an outage leaves nothing behind an error.
- An own category is asked for before the write, through `ExpenseCategories`: active, of expenses and the person's, else `CATEGORY_NOT_FOUND`. A budget whose category is archived later stays, and counts (BAR-45 plan R6).
- A create holds the person first, `FOR KEY SHARE`, with `person_lock`, as capital's writes do: that is what keeps it and the purge from waiting for each other (BAR-45 plan R7).
- `GET /api/v1/budgets/start` is arithmetic on the person's own onboarding answers, never on what others spend, and creates nothing. The categories carry no amount, since onboarding asked for the total alone; do not invent a split (BAR-43 spec §3.7; ADR-0022).
- `barras-ingest` has no right on `barras.budgets` (`infra/staging/sql/roles.sql`).
