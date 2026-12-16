# settings

The module `barras-settings`: a person's onboarding and the settings of the menu (BAR-96 spec
§3.5 to §3.7; BAR-19 plan). Onboarding is seven steps: the name and the phone number, which
identity keeps, then the preferences, the institutions, the income, the fixed expenses, the budget
plan and the goals, each answered or skipped. The menu sets the display currency, the language and
the first-visit tours seen.

## Routes

None yet: Tasks 7 and 8 of the BAR-19 plan add them.

## Use cases

- `GetExample`: the example of `just new-module`; Task 4 of the BAR-19 plan replaces it.

## Ports

- `ExampleSource`: the example of `just new-module`; Task 4 of the BAR-19 plan replaces it.

## Domain

- The catalogs of fixed codes, each an enum that implements `FixedCode` (ADR-0042): `Crypto`,
  `StockInterest`, `Institution`, `InstitutionGroup`, `ExpenseKind`, `BudgetPlan`, `Goal`,
  `Language` and `Tour`. A code is public API, 1 to 32 characters of `a-z 0-9 _`, the first a
  letter. `read` takes any code of a catalog, a retired one included, as a stored answer is read;
  `choose` refuses a retired one too, as a save does; `offered` lists those not retired, in the
  catalog's order. No code is retired yet.
- `CURRENCIES`, COP, USD, EUR and VES, the currencies a person may show their money in, read with
  `listed`; `DEFAULT_DISPLAY_CURRENCY`, USD, is shown until the person picks one. Their codes are
  ISO 4217's, so they are a list, not a catalog.
- The answers to steps 2 to 7, `StepAnswer`: `Picks`, codes without repeats; `Goals`, one to
  four; `Income`, `FixedExpenses` and `PlanChoice`, whose split is a fixed plan's own or the
  person's, in shares of 5 from 0 to 60 that add up to 100.
- `Progress`, the highest step saved and the time onboarding was finished, which `advance` and
  `complete` move: every step waits for the name, the step never moves back, and a second finish
  keeps the first time.
- `Settings`: the display currency, the language, the tours seen in the order marked, and the
  progress.

## Errors

`SettingsError`, in `src/domain/errors.rs`: `ONBOARDING_NAME_REQUIRED`, a step or the finish before
the name is saved, and `SETTINGS_UNAVAILABLE`. A domain type's constructor returns its own error,
with no code, naming the rule broken and never the input: `CodeError`, `NotListed`, `PicksError`,
`GoalsError`, `IncomeError`, `FixedExpensesError`, `PlanChoiceError` and `ProgressError`.

## Tables

It owns none and reads none yet: Tasks 5 and 6 of the BAR-19 plan add them.
