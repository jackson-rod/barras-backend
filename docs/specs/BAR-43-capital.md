# BAR-43: the rest of Capital

Date: 2026-12-23. Status: proposed. The owner answered §9 on 2026-12-24, all but question 5, and question 2 anew that day; merging it approves it.

Ticket: BAR-43 (C-01), <https://trello.com/c/VinTwWaP>. The spec of stage 6 of the [work plan](../backlog/work-plan.md), Capital. It governs the contract of BAR-44 (C-02), BAR-114 (C-12), BAR-45 (C-03), BAR-49 (C-07), BAR-98 (C-08), BAR-99 (C-09) and BAR-101 (C-11), their backend part. It builds on the [BAR-22 spec](BAR-22-home.md), which made accounts, investments and Home.

**Call** marks a decision of this spec that the owner did not confirm one by one: approving the spec accepts them.

## 1. Intent

A person records what comes in and what goes out in a few seconds, sees how the month is going, and sets a limit per category. A receipt, a bank statement or a wallet payment saves the typing, and never records anything on its own: the person confirms. What the person asked to repeat is the one thing that records itself (§3.17).

§3.1 to §3.9 are settled here. Statements (§3.11) and wallet payments (§3.12) fix only the flow and its limits: their spikes, BAR-98 and BAR-100, have not run, and each amends this spec before its ticket's code.

## 2. Scope

In scope, by ticket:

- **BAR-44.** Transactions, categories, the person's time zone, the balance that follows them, the month's summary, and the expenses and income in Home's latest activity.
- **BAR-114.** Transfers between a person's own accounts, credit cards, and the account that the money of a buy, a sale, a deposit or a withdrawal comes out of or goes into (§9 Q2; its [plan](../plans/BAR-114-transfers-and-cards.md)).
- **BAR-45.** The `budgets` module, a budget's progress, and the figures a first budget starts from.
- **BAR-49.** Drafts, and reading a receipt into one.
- **BAR-98.** The spike on the statements of Bancolombia, Davivienda and Nu.
- **BAR-99.** Importing a statement into drafts.
- **BAR-101.** The route that takes a wallet payment as a draft.
- **BAR-115.** An expense or an income that repeats every month (§3.17).

Out of scope:

- The app's screens (BAR-46 to BAR-48), which wait for the designs.
- Advice on a budget: the wireframe's «Sugerencia de Barras» speaks to one person about their own spending, which ADR-0022 forbids.
- Debts other than a credit card's.
- Repeating by the week or the fortnight, repeating a transfer or a movement, and a notification of what repeated (§9 Q5); and what the wireframe adds to a budget (§9 Q3).
- Unarchiving or deleting an account or an investment, and editing an investment's movement, which BAR-22 left to this stage: no card of it asks for them. A movement recorded by mistake is still deleted and recorded again.
- Rewriting snapshots: a back-dated transaction changes none, as a back-dated movement does not (BAR-22 spec §3.9).

## 3. Decisions

### 3.1 The cards against this spec

| Card | It says | This spec | Where |
| --- | --- | --- | --- |
| BAR-43 | waits for the spikes BAR-98 and BAR-100 | does not wait: transactions and budgets need neither | §1, §3.13 |
| BAR-44 | the balance is derived from the opening balance and the transactions | the same sum, stored and kept true by each write | §3.3 |
| BAR-44 | `categories` holds the system's defaults and the person's own | the defaults are fixed codes; the table holds the person's own | §3.4 |
| BAR-44 | realtime user events when something changes | none: the app knows what it wrote. The first user event comes with BAR-99, where the server finishes something later | §3.11 |
| BAR-45 | category, period, amount | the period is the month or the week | §3.6 |
| BAR-49 | the app uploads the photo, and a vision model behind a port reads it | the phone reads the photo and sends its text; the server's own rules read that | §3.10 |
| BAR-49 | a `receipts` table | one table of drafts for the three sources | §3.9 |

### 3.2 Transactions (BAR-44)

- A transaction is money that came into an account or went out of it. Its kind, `TransactionKind`: `income` or `expense`. It belongs to `capital`, under `capital:read` and `capital:write`.
- It holds an **account** of the person, an **amount** over 0 with at most 2 decimals, in the account's currency, a **category** of its kind (§3.4), **`occurredAt`**, and an optional **note** of at most 200 characters after trimming.
- `occurredAt` follows the rule of a movement's date: not in the future, 5 minutes of a fast clock forgiven, and not before 1900-01-01 (BAR-22 spec §3.7). Otherwise 422 `TRANSACTION_DATE_NOT_VALID`.
- Every field may be edited, its kind and its account included. A transaction may be deleted, for good.
- A person keeps at most 100,000 transactions; the next answers 409 `TRANSACTION_LIMIT_REACHED` (BAR-44 plan).
- An archived account's transactions still show in every list and count in every month. Recording one there, or changing or deleting one of its own, answers `ACCOUNT_NOT_FOUND`, as every write on an archived account does (BAR-22 spec §3.4): its balance is 0 and stays so.
- The list is newest first, by `occurredAt` then id, with a cursor, 20 a page unless asked and at most 50. It filters by month, kind, category and account.
- A note is the person's own words: never logged, and its `Debug` shows `******`.

### 3.3 The balance follows every move of money

- An account gains an **opening balance**. At every moment `balance = opening balance + income − expenses + transfers in − transfers out + what sales and withdrawals brought − what buys and deposits took`, of that account (ADR-0055; the last two terms and the transfers since BAR-114). Existing accounts start with an opening balance equal to their balance.
- `balance` stays stored (**Call**; the card says derived). Home and the snapshots' job both read it (BAR-22 spec §3.9, §3.11), so a sum on each read would slow the one screen with an 80 ms budget.
- Recording, editing or deleting a transaction changes the balance in the same database transaction. An edit or a deletion locks the transaction's row first and decides from what it then holds, so two at once never undo one amount twice. Then it locks the accounts, both of them in the order of their ids when the edit moves it. The decision is a pure function of the domain, which the store calls inside its step (ADR-0039).
- **A balance corrected by hand** moves the opening balance by the difference, so the sum above still holds and no invented transaction enters the month.
- `PUT /api/v1/accounts/{id}` takes `balance` as `null` for "leave it". Without that, renaming an account from a phone that has not refreshed would undo the expenses recorded since.
- **Below zero** (§9 Q1): a balance may fall below 0 through what moves it. The person still enters a balance of 0 or more by hand, except a credit card's, which takes either sign: below 0 is what they owe (BAR-114 plan R9). `Balance::new`, which refuses an amount below 0 (`crates/modules/capital/src/domain/balance.rs:35`), and the CHECKs of `accounts.balance` (`migrations/20261218062541_create_accounts.sql:45`) and `capital_snapshots.amount` (`migrations/20261219191940_create_capital_snapshots.sql:22`), both 0 or more today, open to negatives, and Home's figures follow. Three places assume 0 or more today and change with it:
  - Home reads a snapshot's sum as a `Value` (`crates/adapters/postgres/src/capital/dashboard_repository.rs:242`), which refuses a negative, so one overdrawn night would fail Home for a month. It gets a signed type of its own; `Value` stays as it is for the investments.
  - The snapshots' job leaves out a person whose sum reaches 10^18 (`crates/adapters/postgres/src/capital/snapshot_repository.rs:93`). It checks the lower side too, or one person would stop their whole batch.
  - The words "0 or more" of the balance and of Home's figures in `openapi.json`.
- The balance and the opening balance each stay between −10^18 and 10^18, neither included, by a CHECK. A write that would pass it, a correction by hand included, answers 409 `BALANCE_OUT_OF_RANGE`.
- Archiving still needs a balance of exactly 0.

### 3.4 Categories (BAR-44)

- **The defaults are fixed codes** with no table, as ADR-0042 asks. The list is a **Call**. The app holds their words and icons.
  - Expenses: the 11 codes of onboarding's `ExpenseKind` (`crates/modules/settings/src/domain/expense_kind.rs:40-50`), plus `dining` and `leisure`. The wireframe's «Comida» holds both the market and eating out; two categories tell them apart. Its «Ocio» is `leisure`.
  - Income: `salary`, `freelance`, `sales`, `gift`, `other`.
- The 13 expense codes are a new enum of the kernel, `ExpenseCategory`, since capital and budgets both validate them (BAR-22 spec §3.3). `ExpenseKind` stays in settings, so onboarding does not change; a test of `apps/api` holds each of its 11 codes to one of the 13.
- **The person's own** live in `barras.categories`: a name of 1 to 64 characters and a kind, fixed once created. At most 30 active, and 200 ever made, the archived ones included (BAR-44 plan), else 409 `CATEGORY_LIMIT_REACHED`. Two active ones of a kind may not share a name, in any case: 409 `CATEGORY_NAME_TAKEN`.
- An own category is renamed or archived, never deleted: its transactions keep it. An archived one takes no new transaction or budget. Archiving one that has a budget removes no budget: the budget still shows, until the person deletes it.
- `GET /api/v1/categories` answers the default codes and the person's own, the archived ones marked, so that every category a transaction or a budget names can be shown.
- A request names a category as `{ "code": "groceries" }` or `{ "id": "0193…" }`, exactly one of the two.

### 3.5 The month and the time zone (BAR-44)

- A month is a calendar month in the **person's time zone**. An expense at 23:30 in Bogotá on the last day of the month counts in that month.
- `user_settings` gains `time_zone`, an IANA name, `America/Bogota` until the app says otherwise. The app sends the phone's, without asking (the owner's answer on the time zone).
- **Postgres judges the name** (**Call**; BAR-96 spec §3.9 left it open): the adapter looks it up in `pg_timezone_names` and groups with `AT TIME ZONE`. No crate is added, and the check and the grouping cannot disagree. Tried on the Postgres of `compose.yaml` (18.7): the lookup takes about 4 ms, only when the zone is saved, and 04:30 UTC on 1 January reads as 23:30 in December. A name it does not hold answers 422 `VALIDATION_FAILED`. `CET`, `EET`, `MET` and `WET` are among them: `AT TIME ZONE` would read them as abbreviations, with no summer time, and a test fails if an image ever holds such a zone.
- Capital reads the zone through a port it declares, `PersonZone`, bridged to settings. Budgets reads none: capital gives it the periods with their days (BAR-45 plan R2).
- A new zone regroups past months too: a transaction near midnight may change month. Transactions keep their instant, so nothing is lost.
- The month's two ends become instants first, and the query compares `occurred_at` with them, so it reads a range of the index.
- `GET /api/v1/months?month=2026-12` answers one month's income, expenses and what is left, and the expenses by category, in every offered currency that has a rate, as Home does. The month is in the query, since a path takes ids alone (`PathIds`). Each amount converts at the rate in force on its Bogotá day, the day every rate is of (BAR-22 spec §3.6), even when the person's zone is another. A currency without a rate is listed apart, as `unconverted` (BAR-22 spec §3.8).
- **One rounding for both** (ADR-0043). What is converted and rounded is the sum of a kind, a category, a currency and a Bogotá day. Every other figure adds those parts, so a month, a week and their budgets agree to the cent.
- **Which months** is a plan question (§9 Q4). The months to come are free, as the current one and the one before are (BAR-44 plan R9). The list of transactions is never cut by plan: it is the person's own data.

### 3.6 Budgets (BAR-45)

- `just new-module budgets` creates the module, which owns `barras.budgets`, under two new permissions, `budgets:read` and `budgets:write`.
- A budget is a **limit per month or per week** (§9 Q3), over 0, in one offered currency, on one expense category or on all expenses together (`category: null`) (**Call**: onboarding gives one figure for all spending, §3.7). A week runs from Monday to Sunday in the person's time zone (**Call**).
- At most one budget per category and period, and one per period for the total, so a person may hold food to a month and to a week: 409 `BUDGET_EXISTS`. No other limit is needed, since categories are bounded. The category's name is the budget's name.
- The limit and the currency may be edited; the category and the period may not. A new limit applies to the current period at once.
- **Progress** is computed on read and never stored: `spent`, `remaining`, which is negative past the limit, and `percent`, with 2 decimals. The app chooses its colours from `percent`, except for whether the limit is passed, which the sign of `remaining` says: `percent` is rounded, so `100.00` may be just under the limit or just past it.
- Only the current month or week has progress, and the answer gives its first and last day. A past one against today's limit would tell the person something that was never true.
- An expense in another currency converts at the rate of its day. One without a rate is left out of `spent` and listed in `unconverted`. When the budget's own currency lacks a rate its period needs, `progress` is `null` (BAR-45 plan R4).
- A budget on one of the person's own categories is checked through budgets' port `ExpenseCategories`, bridged to capital; one that is archived, an income's or not theirs answers `CATEGORY_NOT_FOUND`.
- Budgets reads no table of capital's. It declares `Spending`, bridged to a use case of capital that answers the expenses by category of the current month and the current week in every offered currency at once, each period with the query of the month, and the rates once. An income is left out before the rates are asked for, so that one on a day without a rate takes no currency from the budgets. One query for both would round the sums at the edges of the week in other places than the month does (BAR-45 plan R3). So budgets in several currencies need one call.

### 3.7 Where a first budget starts (BAR-45)

- `GET /api/v1/budgets/start` answers what onboarding already knows: the monthly spending limit, net income times the plan's spending percentage, and the categories of the fixed expenses the person marked. It reads settings through a port, `DeclaredProfile`.
- The categories come **without an amount**: onboarding asked for the total of the fixed expenses, not for each one, and Barras does not invent the split.
- The server creates no budget from it. The app fills the form and the person saves, as the owner decided for accounts (BAR-22 spec §9 Q7).
- It is arithmetic on the person's own answers, not a suggestion about what to buy or sell (ADR-0022). What onboarding lacks is `null`, and so is a limit that comes to nothing.

### 3.8 Home

- The latest activity adds expenses, income and, since BAR-114, transfers to the investments' movements: still the 10 newest, taken from the 10 newest of each by index.
- Each item says what it is, `movement`, `transaction` or `transfer`. A transaction carries its category, its account's name, its kind and its amount, and a transfer both accounts' names and both amounts, never their notes. This changes the shape of `activity` in `openapi.json`, which no released app reads yet.
- `load_dashboard` fills each person with transactions and transfers, and Home's budget stays p95 ≤ 80 ms.

### 3.9 Drafts (BAR-49)

- A draft is a transaction that Barras read and the person has not confirmed. It counts nowhere: no balance, month or budget. One table, `barras.transaction_drafts`, serves the three sources: `receipt`, `statement`, `wallet`.
- Its state is `ready` or `unreadable`. A ready one holds what was read, each part `null` when it was not: kind, amount, currency, date, merchant and a proposed category. It also holds the account, when the person picked it before: always for a statement, and for a receipt when the app sends it.
- **Confirming** sends the whole transaction as the person left it. It records the transaction and closes the draft in one step, so confirming twice records once. The confirmation carries the transaction's `id` (§3.16): sent again, it answers 200 with what it recorded, and one under another id answers 404 `DRAFT_NOT_FOUND`. Discarding closes it and records nothing.
- **Duplicates.** Each draft carries a fingerprint of what it came from, unique per person, and it outlives the draft: the same payment or statement line sent twice makes one draft. A statement line's counts which one it is among the equal lines of its day, so two equal purchases stay two. Each ready draft also names a transaction already recorded in its account, or in any account in the draft's currency when it has none, with the same amount and within 3 days, as `possibleDuplicate`, so the person decides (**Call**). It is sought among the 1,000 newest of the person's transactions of those days: past them only the hint is lost.
- What a draft read is erased when it is confirmed or discarded, or after 30 days by a daily job of `barras-ingest`. Its fingerprint stays, and goes with the person's account. It is an HMAC of the person's id, the source and what identifies it, under `API_DRAFT_KEY` (§5), not a plain digest, since an amount, a day and a shop can be guessed.
- The merchant's name is personal data, as the name of an own category is: never logged, and their `Debug` shows `******`.

### 3.10 Reading a receipt (BAR-49)

- **The phone reads the photo** (the owner, 2026-12-24: the cheapest way, or free). Text recognition runs on the phone, so a reading costs nothing and **the photo never leaves it**. The app sends the text it found.
- `POST /api/v1/receipts` takes `{ accountId, lines }`: the account `null` when none was picked, and at most 300 lines of at most 200 characters, each with its corners on the photo, since a total and its amount are often two pieces of text on one row.
- **The body, exactly:** `lines` holds 1 to 300 of `{ text, corners }`, in the order the phone found them. A text has 1 to 200 characters, counted as Unicode code points. `corners` is exactly four `{ x, y }`, clockwise from the top left of the text as it is read, whichever way the photo is turned: whole pixels of the photo, `x` to the right and `y` down, each from -100,000 to 100,000, since a corner may fall outside it, all of one photo at one scale. Corners that hold no area are not refused: nothing is read from their line. The texts in their order are what makes two receipts the same; the corners are not.
- **A tilted photo is straightened first:** one direction is taken from all the lines, the long ones weighing more, and each is placed along and across it. A line that runs another way, such as one in the margin, is left out. An amount about as near to the row of another label leaves the total empty.
- **A person sends at most 60 receipts an hour,** 429 `RATE_LIMITED` past them with `Retry-After`. A body that breaks a rule is not counted. While Valkey, which counts them, does not answer, the route answers 503 `CAPITAL_UNAVAILABLE`.
- **The server finds the merchant, the date and the total**, with rules in capital's domain: a pure function, so a better rule reaches everyone without a new version of the app. It answers in the same request, 201 with a draft, `ready` or `unreadable`.
- What the rules cannot tell stays `null`, never a guess: two amounts that could both be the total leave it empty. The draft proposes no category.
- **What the rules hold to.** The total is the amount of a row labelled as what is to be paid, or of the row right below when the label is alone; a label that says so outright, `TOTAL A PAGAR`, outweighs a plain `TOTAL`, or a `SUBTOTAL/TOTAL` with its slash, which is as good as one, and one that holds the tip outweighs both. With no label at all, it is the amount printed alone between stars, `**** $ 45.900 ****`, when a row of the payment says it too. A figure that another word follows is a count, unless the word names a currency, a way to pay or what usually comes after a total. A tip that is only proposed leaves the total empty when the totals differ, and so does a payment of the total and the tip together, unless a total says that it holds the tip. A date in figures is day first, unless another on the receipt can only be month first; those of the invoicing authorization and of a due day are passed over, whether the words that say so come up to three rows before the date or after it on its row. Its time is Bogotá's, to the minute, since the foot of a receipt may be printed some seconds after its head, and a date without one is the start of its day, so a receipt of today is never in the future. The currency is the one named beside the total; one other than `COP` only when the receipt names no second one. One named elsewhere may be that of an exchange rate, so when it is not `COP` it leaves the currency empty if a total was read or the receipt prints a NIT. When none is named, a receipt with a NIT is in pesos; `IVA` says nothing, since Mexico and Spain print it too, and `PESOS` says `COP` only beside a NIT. A `$` alone says none, and a `€` counts only with neither a `$` nor a NIT, since a phone may read a `%` as one. The merchant is the first row near the top that reads as a name, never the customer's.
- An unreadable receipt leaves the app on the manual form.
- A receipt in another currency than the account's keeps its own in the draft; the person writes the amount in the account's currency when confirming.
- The lines are outside data: never stored, never logged. A receipt can print a name or an identity number, and the draft keeps none but the merchant, at most 64 characters with no control character.
- **The same text again** answers 200 with its draft while that is `ready`. After `unreadable`, a discard or a deleted transaction, it is read again on the same row. A confirmed one answers 409 `RECEIPT_ALREADY_RECORDED` while its transaction exists. A second photo of the same receipt may read differently: `possibleDuplicate` is what catches it (§3.9).
- BAR-49 starts with a short test on real Colombian receipts, which never enter the repository: how often the merchant, the date and the total come out right. The documentation of one such library says its processing happens on the phone and that it sends neither the image nor the text to its maker, only usage figures; that it reads our receipts well, and its terms of price, are checked there. An outside model is reconsidered only if the test fails, and only with the owner's yes.

### 3.11 Statements (BAR-98, then BAR-99)

Not verified: what each bank gives today. The published guides disagree, and no real statement has been opened. BAR-98 opens them, on samples the owner provides with their data removed, which never enter the repository, nor do real receipts; its fixtures are invented, and answers yes or no per bank. Fixed already:

- The person picks the account and sends the file. Reading it can pass the 5 seconds of a request (ADR-0031), so it is never read inside one: the import has a state of its own, `reading`, `done` or `unreadable`, and its end sends the person a user event with its id alone. It is the first user event of the product: `EventLog::append` (`crates/adapters/redis/src/event_log.rs:309`) has no caller in production yet. A lost event delays only the refresh.
- What waits to be read is bounded by its total bytes, with one file in flight per person. A restart loses it, and the import then answers `unreadable`.
- A file has caps on its size, its bytes once decompressed, its pages, its lines and its time. A small PDF can grow without end, so it is read where it can be killed, apart from the process that holds the signing keys and the websockets. BAR-98 proves how.
- A statement never goes to a model.
- The file is never stored. A PDF's password, which may be the person's identity number, lives in a type that prints nothing, is dropped after the read, and is never stored or logged. The reader library's own log lines are dropped, and its panics are logged without their text, which could quote the document.
- Every line becomes a draft with §3.9's fingerprint, so importing the same statement twice creates nothing new.
- One reader per bank and layout. A file no reader knows is refused whole: never a partial guess.
- A reader is written here or taken under a licence `deny.toml` allows. The PDF library is chosen in BAR-98 under the same rule.

### 3.12 Wallet payments (BAR-100, then BAR-101)

- On iPhone, the way that seems open is an automation the person builds in Shortcuts, which hands the app a payment. On Android no official way was found. BAR-100 checks both on real phones.
- The backend's part is one route that takes what the phone learned and makes a draft. BAR-101 amends this section with its body.

### 3.13 The order of the work

BAR-44, BAR-114, BAR-45, BAR-116, BAR-49, BAR-98, BAR-99, BAR-101. BAR-114 goes before the budgets, so that a transfer or the payment of a card never counts as spending in one. BAR-116 comes right after them: the same money is never recorded twice when the signal is lost. BAR-98 may run earlier, as soon as the samples exist. BAR-101 waits for BAR-100, which needs the app.

### 3.14 The routes

Every route is signed in. Those of capital also answer `CAPITAL_UNAVAILABLE`, and those of budgets `BUDGETS_UNAVAILABLE`, both 503. Those that take a body or a query also answer `VALIDATION_FAILED`.

| Route | Access | Answer | Its own codes |
| --- | --- | --- | --- |
| `GET /api/v1/transactions` | `capital:read` | `Page<Transaction>` | |
| `POST /api/v1/transactions` | `capital:write` | `TransactionRecorded`, 201 | `ACCOUNT_NOT_FOUND`, `CATEGORY_NOT_FOUND`, `TRANSACTION_DATE_NOT_VALID`, `TRANSACTION_LIMIT_REACHED`, `BALANCE_OUT_OF_RANGE`, `REPETITION_LIMIT_REACHED` |
| `PUT /api/v1/transactions/{id}` | `capital:write` | `TransactionRecorded` | the same but the last, and `TRANSACTION_NOT_FOUND` |
| `DELETE /api/v1/transactions/{id}` | `capital:write` | `Account` | `TRANSACTION_NOT_FOUND`, `ACCOUNT_NOT_FOUND`, `BALANCE_OUT_OF_RANGE` |
| `GET /api/v1/repetitions` | `capital:read` | `Repetitions`, the at most 50 of the person (§3.17) | |
| `PUT /api/v1/repetitions/{id}` | `capital:write` | `Repetition` | `REPETITION_NOT_FOUND`, `ACCOUNT_NOT_FOUND`, `CATEGORY_NOT_FOUND` |
| `DELETE /api/v1/repetitions/{id}` | `capital:write` | `NoData` | `REPETITION_NOT_FOUND` |
| `GET /api/v1/transfers` | `capital:read` | `Page<Transfer>`, by `account` if asked | `ACCOUNT_NOT_FOUND` |
| `POST /api/v1/transfers` | `capital:write` | `TransferRecorded`, 201 | `ACCOUNT_NOT_FOUND`, `CONVERTED_AMOUNT_NOT_VALID`, `TRANSACTION_DATE_NOT_VALID`, `TRANSFER_LIMIT_REACHED`, `BALANCE_OUT_OF_RANGE` |
| `DELETE /api/v1/transfers/{id}` | `capital:write` | both accounts | `TRANSFER_NOT_FOUND`, `ACCOUNT_NOT_FOUND`, `BALANCE_OUT_OF_RANGE` |
| `GET /api/v1/categories` | `capital:read` | `Categories`, the defaults and the person's own | |
| `POST /api/v1/categories` | `capital:write` | `Category`, 201 | `CATEGORY_LIMIT_REACHED`, `CATEGORY_NAME_TAKEN` |
| `PUT /api/v1/categories/{id}` | `capital:write` | `Category` | `CATEGORY_NOT_FOUND`, `CATEGORY_NAME_TAKEN` |
| `POST /api/v1/categories/{id}/archive` | `capital:write` | `NoData` | `CATEGORY_NOT_FOUND` |
| `GET /api/v1/months` | `capital:read` | `MonthSummary` | `PLAN_REQUIRED` (§9 Q4) |
| `GET /api/v1/budgets` | `budgets:read` | `Budgets`, with progress | |
| `GET /api/v1/budgets/start` | `budgets:read` | `BudgetStart` | |
| `POST /api/v1/budgets` | `budgets:write` | `Budget`, 201 | `CATEGORY_NOT_FOUND`, `BUDGET_EXISTS` |
| `PUT /api/v1/budgets/{id}` | `budgets:write` | `Budget` | `BUDGET_NOT_FOUND` |
| `DELETE /api/v1/budgets/{id}` | `budgets:write` | `NoData` | `BUDGET_NOT_FOUND` |
| `POST /api/v1/receipts` | `capital:write` | `Draft`, 201 or 200 | `ACCOUNT_NOT_FOUND`, `RECEIPT_ALREADY_RECORDED`, `DRAFT_LIMIT_REACHED`, `RATE_LIMITED` |
| `GET /api/v1/drafts` | `capital:read` | `Page<Draft>` | |
| `GET /api/v1/drafts/{id}` | `capital:read` | `Draft` | `DRAFT_NOT_FOUND` |
| `POST /api/v1/drafts/{id}/confirm` | `capital:write` | `TransactionRecorded`, 201 | those of recording a transaction but `REPETITION_LIMIT_REACHED`, since a confirmation starts none, and `DRAFT_NOT_FOUND` |
| `DELETE /api/v1/drafts/{id}` | `capital:write` | `NoData` | `DRAFT_NOT_FOUND` |

- `PUT /api/v1/accounts/{id}` also answers `BALANCE_OUT_OF_RANGE` (§3.3), and `BALANCE_NOT_ALLOWED` for a balance below 0 of an account that is no credit card.
- `POST /api/v1/investments/{id}/movements` takes and answers the account the money came out of or went into, and adds `ACCOUNT_NOT_FOUND`, `CONVERTED_AMOUNT_NOT_VALID` and `BALANCE_OUT_OF_RANGE`; the deletion of a movement answers the investment and that account (BAR-114 plan, Contract).
- The body of `POST /drafts/{id}/confirm` is `DraftConfirmation`: that of `POST /transactions` without `repeatsMonthly`, which it refuses with `MALFORMED_REQUEST`, as any field it does not know. `PUT /transactions/{id}` refuses it the same way, and `PUT /repetitions/{id}` a `kind`.
- The five routes of §3.16 take `id`, answer 200 to a repeat, and add `RECORD_ID_TAKEN` and `RECORD_DELETED`.
- `TransactionRecorded` holds the transaction and each account it changed, so the app needs no second request.
- An id of another person's answers the same 404 as one that does not exist, in the path, a filter or the body: an account or a category of a transaction, a budget, a receipt or a confirmation.
- The route that saves the time zone is settings'; the BAR-44 plan places it among them.

### 3.15 The tables

Each `user_id` references `barras.users (id)` with `ON DELETE CASCADE`, but those of `transactions`, `repetitions` and `transfers`, which have no key to it and cascade through the person's accounts. So all of it goes with the person. Amounts are `numeric(20,2)`. A reference to an account or an own category carries the `user_id` too, a composite foreign key, so the database itself refuses another person's row.

- **`barras.transactions`**: `id`, `user_id`, `account_id`, `kind`, `amount` over 0, `category_code` or `category_id`, exactly one by a CHECK, `occurred_at`, `note`, `created_at`, `updated_at`. An index on `(user_id, occurred_at DESC, id DESC)` serves the list, the month and Home; one on each key's pair serves the cascade (BAR-44 plan). The currency is the account's, which never changes.
- **`barras.repetitions`** (BAR-115): `id`, `user_id`, `account_id`, `kind`, `amount` over 0, `category_code` or `category_id`, exactly one, `note`, `day` from 1 to 31, `next_on`, `created_at`, `updated_at`. An index on `next_on` serves the job, one on `(user_id, created_at, id)` the list, and one on each key's pair the cascades. `barras.transactions` gains `repeated`, false for every one made by hand.
- **`barras.transfers`** (BAR-114): `id`, `user_id`, `from_account_id`, `to_account_id`, never the same, `sent` and `received`, each over 0 in its account's currency, `occurred_at`, `note`, `created_at`. Indexed as the transactions are, with one for each account's key.
- **`barras.investment_movements`** gains `account_id` and `account_amount` (BAR-114), both or neither, on a buy, a sale, a deposit or a withdrawal alone.
- **`barras.categories`**: `id`, `user_id`, `kind`, `name`, `archived_at`, `created_at`, `updated_at`; unique by person, kind and lower-case name while active.
- **`barras.budgets`**: `id`, `user_id`, `category_code` or `category_id` or neither, `period`, `amount` over 0, `currency`, `created_at`, `updated_at`; unique by person, category and period, the total included.
- **`barras.transaction_drafts`**: `id`, `user_id`, `account_id` or null, `source`, `state`, what was read, `fingerprint`, the transaction it became, `closed_at`, `created_at`; unique by person and fingerprint.
- **`barras.accounts`** gains `opening_balance`, and the kind `credit_card` (BAR-114); **`barras.user_settings`** gains `time_zone`.
- **`barras.record_claims`** (BAR-116): `id`, the record's, `user_id`, `kind`, and `digest` or `deleted_at`, exactly one by a CHECK. An index on `user_id` serves the cascade, and a partial one on `(user_id, deleted_at)` the clearing and the count of the deleted ones (§3.16).
- `infra/staging/sql/roles.sql`: `barras-ingest` neither reads nor writes `transfers`, `categories`, `budgets` and, since BAR-114, `investment_movements`; nor, until BAR-115, `transactions` and `record_claims`. On the drafts it has only the columns that erasing the old ones needs. Since BAR-115 it may add a transaction, and read only what counts a person's: `id` and `user_id` of `transactions`, `user_id` and `deleted_at` of `record_claims`. It still changes and deletes none, and reads no amount or note of them. On `repetitions` it reads all and changes only `next_on` and `updated_at`; on `accounts` it reads all and changes only `name`, `institution`, `balance`, `opening_balance` and `updated_at`; it makes and deletes none of either. On `user_settings` it has the default rights. What each right is comes with its plan, and `int_roles` checks it.
- The migrations expand first: the running code keeps working until the new one replaces it (ADR-0030). The code before BAR-44 sets `balance` alone, so BAR-44's plan says how `opening_balance` stays true across that deploy.

### 3.16 A record is made once (BAR-116)

A phone that loses its signal sends the same request again. The money is recorded once (ADR-0056).

- The app makes the `id`, a UUID version 7, before it first sends the record, and repeats it on every try. The field is required in the body of `POST /transactions`, `/transfers`, `/investments/{id}/movements`, `/accounts` and `/investments`.
- The first try answers 201. A repeat with the same content answers 200 with the record and its accounts as they are now, and moves nothing. It does so even when the account was archived since, or a limit was reached.
- The same id with other content, or another person's, answers 409 `RECORD_ID_TAKEN`. One whose record was deleted answers 409 `RECORD_DELETED`, and the record stays gone.
- Two equal expenses with different ids are two.
- An id is good for 90 days, which is how long the app may keep a record made without signal.
- A person who deleted 100,000 records within 91 days, of any kind, makes no other transaction, transfer or movement until those expire: a first try answers 409 with its kind's limit code, `TRANSACTION_LIMIT_REACHED`, `TRANSFER_LIMIT_REACHED` or `MOVEMENT_LIMIT_REACHED`. A repeat still answers, and a deletion is never refused. The deleted ones never add to the live ones: a person with 100,000 transactions who deletes one may record another.
- Movements dated at one instant count in the order their ids were made, now by the phone's clock, so an app dates each with an instant of its own.
- The confirmation of a draft (§3.9) takes the `id` too, and records one transaction per draft.

### 3.17 What repeats every month (BAR-115)

The person writes the rent or the salary once, turns on «Repetir cada mes», and Barras records it on its day of each month without asking. That is a **repetition**.

**Starting one**

- `POST /transactions` takes an optional `repeatsMonthly`. When true, the transaction and its repetition are made in one database transaction, so neither exists without the other, and a request sent again makes neither twice (§3.16). Only recording starts one.
- That transaction is its month's. The repetition's day is the day of `occurredAt` in the person's time zone (§3.5), 1 to 31.
- A month without that day takes its last one: a repetition of the 31st records on 28 February, then on 31 March. The day kept is always the chosen one.
- The first one falls on the first month after the transaction's whose day is today or later. An expense back-dated by three months fills none of the months between.

**Recording**

- A job of `barras-ingest` runs every hour and records each repetition whose day has come in its person's time zone, from 01:00 there. In Bogotá and the zones west of it, the snapshot of the day before is written by then; east of it, the money and the snapshot still fall on the same day of Bogotá, so no figure is wrong. It is dated at the start of its day, however late the job runs; where midnight happens twice, at the later of the two, as Postgres takes it. Every month missed while the job was down is recorded on its own day.
- The repetition's row says which day comes next. The step that records moves it on, under that row's lock, so a run done twice, late or beside another records each month once. Deleting what was recorded does not bring it back.
- It goes through the one step that records a transaction by hand: the balance follows, and the month, the budgets and Home count it. It says `repeated: true`, and the person may edit or delete it as any other.
- A person at the limit of transactions, or whose account cannot hold the result, is passed over and tried again at each run; the others are recorded. A step that fails for another reason holds no one back either: the run goes on, and ends as failed, to be tried again. Five in a row end it. The log carries counts, never who.
- A category of the person's that was archived since does not stop it: it records under that category, as the older ones keep it.

**Changing and stopping**

- `GET /repetitions` lists them with the day each records next. The account, the amount, the category, the note and the day may change; the kind may not. A change touches nothing recorded.
- A month recorded stays the only one of its month. With a new day, the next one falls on that day of the month that was next, or of the month after when that day has passed. When months are owed because the job was down, a change that keeps the day keeps them, with the new details; a new day, or another account in place of an archived one, starts from today and fills none.
- Repetitions go on while a deletion of the account is pending, since its person may still cancel it.
- Stopping deletes the repetition, and what it recorded stays. Starting again is recording another.
- **An archived account stops its repetitions.** They stay in the list with `state: "account_archived"` and `nextOn: null`, and record nothing, until the person gives them another account or stops them. That is read from the account and never stored, so an archive takes no other lock.
- A person has at most 50 in that list, on Lite and Pro alike; the next answers 409 `REPETITION_LIMIT_REACHED`, and nothing is recorded. A stopped one leaves no row, so nothing else needs a limit.

## 4. Changes by crate

- `kernel`: `ExpenseCategory`, `Figure`, moved from capital by BAR-45, and the two permissions of budgets.
- `modules/capital`: transactions, categories, the month, drafts, the rules that read a receipt, and the port `PersonZone`. `modules/budgets`: new. `modules/settings`: the time zone.
- `adapters/postgres`, `adapters/http`: the repositories, routes and DTOs. `adapters/redis`: the user event of an import, and the limit on reading receipts.
- `apps/api`: the bridges. `apps/ingest`: the jobs that erase old drafts and record what repeats.

## 5. Configuration

BAR-49 adds `API_DRAFT_KEY` to `barras-api`, a `Secret`, which makes the drafts' fingerprints. It never changes: a new one would let old sources in again. Nothing is bought, and no outside service is added.

## 6. Tests

Besides the definition of done:

- **Balance:** a property test runs random records, edits, moves and deletions over accounts in several currencies, then compares each balance with the sum. An `int_` test runs two writes at once on one account, two edits that cross two accounts, and an edit beside another edit and beside a deletion of the same transaction. Another writes the snapshots of a person below zero and reads their Home on the days after.
- **Month and week:** 23:30 in Bogotá on the last day; a zone changed; February; the turn of the year.
- **Budgets:** the limit exactly met and passed; an expense in another currency; one without a rate; an expense edited out of the category.
- **Privacy:** another person's account, category, budget, draft and transaction each answer 404, by the path and by the body, on recording, editing, confirming and budgeting. No log line holds a note, a merchant or a password.
- **Drafts:** confirming twice at once records once; the same source twice makes one draft.
- **Receipts:** the rules on invented receipts, in the shapes the test of BAR-49 finds: the total among a subtotal, a tax and the change; a date in each order; thousands with points and with commas; no total at all.
- **Repetitions:** the 31st through February and a leap year; the turn of the year; a zone changed; a run twice, late, and two at once; this month's deleted, then a run; a day changed before and after this month's; an account archived; a person at a limit beside one who is not.
- **Home:** `load_dashboard` within its budget with transactions.

## 7. Done when

- Each card's done-when holds, as §3.1 changes it.
- The app can record an expense and show its new balance, month and budget from this contract alone.

## 8. Decisions to record

- **ADR, with BAR-44:** a balance stored and kept equal to its opening balance and its transactions, which may be negative.
- **ADR, with BAR-114:** the balance follows transfers and movements too (ADR-0055, which supersedes the one of BAR-44).
- **ADR, with BAR-49:** receipts read on the phone and by our own rules.
- **ADR, with BAR-99:** statements read outside the request, in memory and never stored.
- **ADR, with BAR-115:** what a person asked to repeat is recorded without asking again.
- **Glossary:** repetition, transaction, category, opening balance, transfer, credit card, budget, draft, statement, each in the pull request that builds it.
- **Schema and design:** the tables of §3.15, and the row of capital in the design's schema.

## 9. The owner's answers

Given on 2026-12-24:

1. **May an account go below zero?** Yes.
2. **Transfers, credit cards, and buys that take money from an account?** First answer: later. **Answered anew on 2026-12-24: now, in BAR-114 (C-12), before the budgets.** A buy asks which account the money came from and a sale where it went, an account of the person or none, and so do a deposit and a withdrawal; between two currencies the person writes the amount. A transfer counts as neither income nor expense. A credit card is an account whose balance below 0 is what is owed: a purchase with it is an expense, and paying it is a transfer.
3. **Budgets?** Monthly and weekly, over all accounts. Periods of two weeks, a push alert near the limit, choosing accounts and carrying over what is left wait. The app marks a budget near its limit on screen.
4. **Which months does Lite see?** The summary of the current month and the one before; Pro sees all, under the plan feature `FullHistory` (`crates/kernel/src/entitlements.rs:43`). Everyone can list all their own transactions.
5. **«Repetir cada mes»**, by which an expense such as the rent records itself each month? First answer: later. **Answered on 2026-12-26, in BAR-115:** it records itself on its day, without asking; a month without that day takes its last one; monthly alone for now; it may be changed or stopped, and what was recorded stays; an archived account stops it, and the app shows so; no notification for now; at most 50 a person, on Lite and Pro.
6. **Reading receipts?** The cheapest way, or free: on the phone and with our own rules (§3.10).

## 10. Left to the plans

The exact shape of each answer, the rate limits, the bytes that may wait to be read, a ceiling on open drafts, the rules that read a receipt, the route of the time zone, and how `opening_balance` stays true across the deploy.

## 11. Risks

- **The balance drifts from what moved it.** One write path, locked rows and the property test guard it.
- **The banks change their statements.** A file no reader knows is refused, never guessed.
- **A receipt is read wrong.** The rules leave empty what they doubt, and nothing is recorded without the person, who sees each field. Phones read crumpled or faded paper badly: the manual form is always there.
- **Personal data grows.** Spending says a lot about a person. It is never logged, goes with the account, and no part of it leaves the server.
