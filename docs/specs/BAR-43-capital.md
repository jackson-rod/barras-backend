# BAR-43: the rest of Capital

Date: 2026-12-23. Status: proposed, waiting for the owner's approval and answers (§9).

Ticket: BAR-43 (C-01), <https://trello.com/c/VinTwWaP>. The spec of stage 6 of the [work plan](../backlog/work-plan.md), Capital. It governs the contract of BAR-44 (C-02), BAR-45 (C-03), BAR-49 (C-07), BAR-98 (C-08), BAR-99 (C-09) and BAR-101 (C-11), their backend part. It builds on the [BAR-22 spec](BAR-22-home.md), which made accounts, investments and Home.

**Call** marks a decision of this spec that the owner did not confirm one by one: approving the spec accepts them.

## 1. Intent

A person records what comes in and what goes out in a few seconds, sees how the month is going, and sets a limit per category. A receipt, a bank statement or a wallet payment saves the typing, and never records anything on its own: the person confirms.

§3.1 to §3.9 are settled here. Statements (§3.11) and wallet payments (§3.12) fix only the flow and its limits: their spikes, BAR-98 and BAR-100, have not run, and each amends this spec before its ticket's code.

## 2. Scope

In scope, by ticket:

- **BAR-44.** Transactions, categories, the person's time zone, the balance that follows them, the month's summary, and the expenses and income in Home's latest activity.
- **BAR-45.** The `budgets` module, a budget's progress, and the figures a first budget starts from.
- **BAR-49.** Drafts, and reading a receipt into one.
- **BAR-98.** The spike on the statements of Bancolombia, Davivienda and Nu.
- **BAR-99.** Importing a statement into drafts.
- **BAR-101.** The route that takes a wallet payment as a draft.

Out of scope:

- The app's screens (BAR-46 to BAR-48), which wait for the designs.
- Advice on a budget: the wireframe's «Sugerencia de Barras» speaks to one person about their own spending, which ADR-0022 forbids.
- Credit cards and other debts, transfers between accounts, and a buy that takes money from an account (§9 Q2).
- Repeating a transaction every month (§9 Q5), and what the wireframe adds to a budget (§9 Q3).
- Unarchiving or deleting an account or an investment, and editing an investment's movement, which BAR-22 left to this stage: no card of it asks for them. A movement recorded by mistake is still deleted and recorded again.
- Rewriting snapshots: a back-dated transaction changes none, as a back-dated movement does not (BAR-22 spec §3.9).

## 3. Decisions

### 3.1 The cards against this spec

| Card | It says | This spec | Where |
| --- | --- | --- | --- |
| BAR-43 | waits for the spikes BAR-98 and BAR-100 | does not wait: transactions and budgets need neither | §1, §3.13 |
| BAR-44 | the balance is derived from the opening balance and the transactions | the same sum, stored and kept true by each write | §3.3 |
| BAR-44 | `categories` holds the system's defaults and the person's own | the defaults are fixed codes; the table holds the person's own | §3.4 |
| BAR-44 | realtime user events when something changes | none: the app knows what it wrote. The first user event comes with BAR-49, where the server finishes something later | §3.10 |
| BAR-45 | category, period, amount | the period is the month | §3.6, §9 Q3 |
| BAR-49 | a `receipts` table | one table of drafts for the three sources; no photo is stored | §3.9, §3.10 |

### 3.2 Transactions (BAR-44)

- A transaction is money that came into an account or went out of it. Its kind, `TransactionKind`: `income` or `expense`. It belongs to `capital`, under `capital:read` and `capital:write`.
- It holds an **account** of the person, an **amount** over 0 with at most 2 decimals, in the account's currency, a **category** of its kind (§3.4), **`occurredAt`**, and an optional **note** of at most 200 characters after trimming.
- `occurredAt` follows the rule of a movement's date: not in the future, 5 minutes of a fast clock forgiven, and not before 1900-01-01 (BAR-22 spec §3.7). Otherwise 422 `TRANSACTION_DATE_NOT_VALID`.
- Every field may be edited, its kind and its account included. A transaction may be deleted, for good.
- An archived account's transactions still show in every list and count in every month. Recording one there, or changing or deleting one of its own, answers `ACCOUNT_NOT_FOUND`, as every write on an archived account does (BAR-22 spec §3.4): its balance is 0 and stays so.
- The list is newest first, by `occurredAt` then id, with a cursor, 20 a page unless asked and at most 50. It filters by month, kind, category and account.
- A note is the person's own words: never logged, and its `Debug` shows `******`.

### 3.3 The balance follows the transactions

- An account gains an **opening balance**. At every moment `balance = opening balance + income − expenses` of that account. Existing accounts start with an opening balance equal to their balance.
- `balance` stays stored (**Call**; the card says derived). Home and the snapshots' job both read it (BAR-22 spec §3.9, §3.11), so a sum on each read would slow the one screen with an 80 ms budget.
- Recording, editing or deleting a transaction changes the balance in the same database transaction. An edit or a deletion locks the transaction's row first and decides from what it then holds, so two at once never undo one amount twice. Then it locks the accounts, both of them in the order of their ids when the edit moves it. The decision is a pure function of the domain, which the store calls inside its step (ADR-0039).
- **A balance corrected by hand** moves the opening balance by the difference, so the sum above still holds and no invented transaction enters the month.
- `PUT /api/v1/accounts/{id}` takes `balance` as `null` for "leave it". Without that, renaming an account from a phone that has not refreshed would undo the expenses recorded since.
- **Below zero** (§9 Q1): a balance may fall below 0 through its transactions. The person still enters a balance of 0 or more by hand. `Balance::new`, which refuses an amount below 0 (`crates/modules/capital/src/domain/balance.rs:35`), and the CHECKs of `accounts.balance` (`migrations/20261218062541_create_accounts.sql:45`) and `capital_snapshots.amount` (`migrations/20261219191940_create_capital_snapshots.sql:22`), both 0 or more today, open to negatives, and Home's figures follow. Three places assume 0 or more today and change with it:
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
- **The person's own** live in `barras.categories`: a name of 1 to 64 characters and a kind, fixed once created. At most 30 active, else 409 `CATEGORY_LIMIT_REACHED`. Two active ones of a kind may not share a name, in any case: 409 `CATEGORY_NAME_TAKEN`.
- An own category is renamed or archived, never deleted: its transactions keep it. An archived one takes no new transaction or budget. Archiving one that has a budget removes no budget: the budget still shows, until the person deletes it.
- `GET /api/v1/categories` answers the default codes and the person's own, the archived ones marked, so that every category a transaction or a budget names can be shown.
- A request names a category as `{ "code": "groceries" }` or `{ "id": "0193…" }`, exactly one of the two.

### 3.5 The month and the time zone (BAR-44)

- A month is a calendar month in the **person's time zone**. An expense at 23:30 in Bogotá on the last day of the month counts in that month.
- `user_settings` gains `time_zone`, an IANA name, `America/Bogota` until the app says otherwise. The app sends the phone's, without asking (the owner's answer on the time zone).
- **Postgres judges the name** (**Call**; BAR-96 spec §3.9 left it open): the adapter looks it up in `pg_timezone_names` and groups with `AT TIME ZONE`. No crate is added, and the check and the grouping cannot disagree. Tried on the Postgres of `compose.yaml` (18.7): the lookup takes about 4 ms, only when the zone is saved, and 04:30 UTC on 1 January reads as 23:30 in December. A name it does not hold answers 422 `VALIDATION_FAILED`.
- Capital and budgets read the zone through a port each declares, `PersonZone`, bridged to settings.
- A new zone regroups past months too: a transaction near midnight may change month. Transactions keep their instant, so nothing is lost.
- The month's two ends become instants first, and the query compares `occurred_at` with them, so it reads a range of the index.
- `GET /api/v1/months?month=2026-12` answers one month's income, expenses and what is left, and the expenses by category, in every offered currency that has a rate, as Home does. The month is in the query, since a path takes ids alone (`PathIds`). Each amount converts at the rate in force on its Bogotá day, the day every rate is of (BAR-22 spec §3.6), even when the person's zone is another. A currency without a rate is listed apart, as `unconverted` (BAR-22 spec §3.8).
- **One rounding for both** (ADR-0043). What is converted and rounded is the sum of a kind, a category, a currency and a Bogotá day. Every other figure adds those parts, so a month and its budgets agree to the cent.
- **Which months** is a plan question (§9 Q4). The list of transactions is never cut by plan: it is the person's own data.

### 3.6 Budgets (BAR-45)

- `just new-module budgets` creates the module, which owns `barras.budgets`, under two new permissions, `budgets:read` and `budgets:write`.
- A budget is a **monthly limit** over 0, in one offered currency, on one expense category or on all expenses together (`category: null`) (**Call**: onboarding gives one figure for all spending, §3.7).
- At most one budget per category and one for the total: 409 `BUDGET_EXISTS`. No other limit is needed, since categories are bounded. The category's name is the budget's name.
- The limit and the currency may be edited; the category may not. A new limit applies to the current month at once.
- **Progress** is computed on read and never stored: `spent`, `remaining`, which is negative past the limit, and `percent`, with 2 decimals. The app chooses its colours from `percent`.
- Only the current month has progress. A past month against today's limit would tell the person something that was never true.
- An expense in another currency converts at the rate of its day. One without a rate is left out of `spent` and listed in `unconverted`.
- A budget on one of the person's own categories is checked through budgets' port `ExpenseCategories`, bridged to capital; one that is archived, an income's or not theirs answers `CATEGORY_NOT_FOUND`.
- Budgets reads no table of capital's. It declares `Spending`, bridged to a use case of capital that answers the month's expenses by category in every offered currency at once, in one query plus the rates. So budgets in several currencies need one call.

### 3.7 Where a first budget starts (BAR-45)

- `GET /api/v1/budgets/start` answers what onboarding already knows: the monthly spending limit, net income times the plan's spending percentage, and the categories of the fixed expenses the person marked. It reads settings through a port, `DeclaredProfile`.
- The categories come **without an amount**: onboarding asked for the total of the fixed expenses, not for each one, and Barras does not invent the split.
- The server creates no budget from it. The app fills the form and the person saves, as the owner decided for accounts (BAR-22 spec §9 Q7).
- It is arithmetic on the person's own answers, not a suggestion about what to buy or sell (ADR-0022). What onboarding lacks is `null`.

### 3.8 Home

- The latest activity adds expenses and income to the investments' movements: still the 10 newest, taken from the 10 newest of each by index.
- Each item says what it is, `movement` or `transaction`. A transaction carries its category, its account's name, its kind and its amount, never its note. This changes the shape of `activity` in `openapi.json`, which no released app reads yet.
- `load_dashboard` fills each person with transactions, and Home's budget stays p95 ≤ 80 ms.

### 3.9 Drafts (BAR-49)

- A draft is a transaction that Barras read and the person has not confirmed. It counts nowhere: no balance, month or budget. One table, `barras.transaction_drafts`, serves the three sources: `receipt`, `statement`, `wallet`.
- Its state is `reading`, `ready` or `unreadable`. A ready one holds what was read, each part `null` when it was not: kind, amount, currency, date, merchant and a proposed category. It also holds the account, when the person picked it before: always for a statement, and for a receipt when the app sends it.
- **Confirming** sends the whole transaction as the person left it. It records the transaction and closes the draft in one step, so confirming twice records once; the second answers 404 `DRAFT_NOT_FOUND`. Discarding closes it and records nothing.
- **Duplicates.** Each draft carries a fingerprint of what it came from, unique per person, and it outlives the draft: the same payment or statement line sent twice makes one draft. A statement line's counts which one it is among the equal lines of its day, so two equal purchases stay two. Each ready draft also names a transaction already recorded in its account, or in any account in the draft's currency when it has none, with the same amount and within 3 days, as `possibleDuplicate`, so the person decides (**Call**).
- What a draft read is erased when it is confirmed or discarded, or after 30 days by a daily job of `barras-ingest`. Its fingerprint stays, and goes with the person's account. It is an HMAC of the person's id, the source and what identifies it, under `API_DRAFT_KEY` (§5), not a plain digest, since an amount, a day and a shop can be guessed.
- The merchant's name is personal data, as the name of an own category is: never logged, and their `Debug` shows `******`.

### 3.10 Reading a receipt (BAR-49)

- `POST /api/v1/receipts` takes `{ image, accountId }`, the account `null` when none was picked and the image a JPEG or PNG in base64, checked by its first bytes. The app shrinks the photo first, to 1,500 pixels on its long side and about 300 KB, so it fits the 1 MiB of a JSON body (ADR-0029), needs no new way in, and arrives within the request's 5 seconds on a slow connection.
- **The request does not wait for the reading.** A model takes seconds, and a write has a p95 of 200 ms and a hard limit of 5 seconds (ADR-0014, ADR-0031). The route answers 201 with a draft in `reading`; a worker inside `barras-api` reads it, as the queue of emails does (`QueuedMailer`, `apps/api/src/mail_queue.rs:47`). Its queue is bounded by its total bytes, not its count, well inside the 1 GB of staging's `api`, with one file in flight per person. A full queue answers 503 `RECEIPT_READER_UNAVAILABLE`.
- **The photo is never stored**: it lives in memory until it is read. A restart loses it, and a draft still in `reading` after 2 minutes answers `unreadable`.
- **What leaves the server.** The server strips the image's metadata, where a phone writes its location, and sends the image and the default category codes alone: no id, no name, no own category. The picture itself may show a name or an identity number, which nothing can remove for certain, so:
  - a provider qualifies only when it states that it does not train on what it gets, and how long it keeps it;
  - the first time, the person accepts a consent that names the provider. Without it the route answers 403 `RECEIPT_CONSENT_REQUIRED`. Capital reads it through a port bridged to identity, which keeps the consents.
- When it ends, the person gets a user event, `draft.updated`, with the draft's id alone. It is the first user event of the product: `EventLog::append` (`crates/adapters/redis/src/event_log.rs:309`) has no caller in production yet. A lost event delays nothing but the refresh: the app also asks for the draft.
- An unreadable receipt leaves the app on the manual form. It counts toward the month's readings, since it was paid for.
- A receipt in another currency than the account's keeps its own in the draft; the person writes the amount in the account's currency when confirming.
- **The reader is a port**, `ReceiptReader`, with an adapter over a vision model (ADR-0012), and a contract test on recorded answers. Its answer is outside data and only ever a draft: the model gets no tools and a ceiling on its answer, the amount and the date follow a transaction's rules, and the merchant is at most 64 characters with no control character. Text on a receipt that tries to instruct the model can at worst fill a draft wrongly.
- BAR-49 starts with a short test of two models on real Colombian receipts, for accuracy and cost. The owner was told the reader would be chosen in this spec after that test; it needs a key and receipts that only the owner can give, so it moves there (§9 Q6). A dedicated text-extraction service was considered: its published documentation supports receipts in English only.
- **The same photo again** answers 200 with its draft while that is `reading` or `ready`, and uses no reading. After `unreadable`, a discard or a deleted transaction, it is read again on the same row, which uses one. A confirmed one answers 409 `RECEIPT_ALREADY_RECORDED` while its transaction exists.
- Each person may read 30 receipts a month (§9 Q6): 429 `RECEIPT_LIMIT_REACHED`. The reading is taken before the model is called, in one step, and discarding gives none back.
- **A ceiling for everyone together**, a number of readings a day set in the configuration, holds the bill when many accounts are made to spend it. Past it the route answers `RECEIPT_READER_UNAVAILABLE`. The server also reads the image's size from its header and refuses one over 1,600 pixels a side, so no photo costs more than was counted.

### 3.11 Statements (BAR-98, then BAR-99)

Not verified: what each bank gives today. The published guides disagree, and no real statement has been opened. BAR-98 opens them, on samples the owner provides with their data removed, which never enter the repository, nor do real receipts; its fixtures are invented, and answers yes or no per bank. Fixed already:

- The person picks the account and sends the file. It is never read inside the request.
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

BAR-44, BAR-45, BAR-49, BAR-98, BAR-99, BAR-101. BAR-98 may run earlier, as soon as the samples exist. BAR-101 waits for BAR-100, which needs the app.

### 3.14 The routes

Every route is signed in. Those of capital also answer `CAPITAL_UNAVAILABLE`, and those of budgets `BUDGETS_UNAVAILABLE`, both 503. Those that take a body or a query also answer `VALIDATION_FAILED`.

| Route | Access | Answer | Its own codes |
| --- | --- | --- | --- |
| `GET /api/v1/transactions` | `capital:read` | `Page<Transaction>` | |
| `POST /api/v1/transactions` | `capital:write` | `TransactionRecorded`, 201 | `ACCOUNT_NOT_FOUND`, `CATEGORY_NOT_FOUND`, `TRANSACTION_DATE_NOT_VALID`, `BALANCE_OUT_OF_RANGE` |
| `PUT /api/v1/transactions/{id}` | `capital:write` | `TransactionRecorded` | the same, and `TRANSACTION_NOT_FOUND` |
| `DELETE /api/v1/transactions/{id}` | `capital:write` | `Account` | `TRANSACTION_NOT_FOUND`, `ACCOUNT_NOT_FOUND`, `BALANCE_OUT_OF_RANGE` |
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
| `POST /api/v1/receipts` | `capital:write` | `Draft`, 201 or 200 | `ACCOUNT_NOT_FOUND`, `RECEIPT_CONSENT_REQUIRED`, `RECEIPT_ALREADY_RECORDED`, `RECEIPT_LIMIT_REACHED`, `RECEIPT_READER_UNAVAILABLE` |
| `GET /api/v1/drafts` | `capital:read` | `Page<Draft>` | |
| `GET /api/v1/drafts/{id}` | `capital:read` | `Draft` | `DRAFT_NOT_FOUND` |
| `POST /api/v1/drafts/{id}/confirm` | `capital:write` | `TransactionRecorded`, 201 | those of recording a transaction, and `DRAFT_NOT_FOUND` |
| `DELETE /api/v1/drafts/{id}` | `capital:write` | `NoData` | `DRAFT_NOT_FOUND` |

- `PUT /api/v1/accounts/{id}` also answers `BALANCE_OUT_OF_RANGE` (§3.3).
- `TransactionRecorded` holds the transaction and each account it changed, so the app needs no second request.
- An id of another person's answers the same 404 as one that does not exist, in the path, a filter or the body: an account or a category of a transaction, a budget, a receipt or a confirmation.
- The route that saves the time zone is settings'; the BAR-44 plan places it among them.

### 3.15 The tables

Each `user_id` references `barras.users (id)` with `ON DELETE CASCADE`, so all of it goes with the account. Amounts are `numeric(20,2)`. A reference to an account or an own category carries the `user_id` too, a composite foreign key, so the database itself refuses another person's row.

- **`barras.transactions`**: `id`, `user_id`, `account_id`, `kind`, `amount` over 0, `category_code` or `category_id`, exactly one by a CHECK, `occurred_at`, `note`, `created_at`, `updated_at`. An index on `(user_id, occurred_at DESC, id DESC)` serves the list, the month and Home. The currency is the account's, which never changes.
- **`barras.categories`**: `id`, `user_id`, `kind`, `name`, `archived_at`, `created_at`, `updated_at`; unique by person, kind and lower-case name while active.
- **`barras.budgets`**: `id`, `user_id`, `category_code` or `category_id` or neither, `amount` over 0, `currency`, `created_at`, `updated_at`; unique by person and category, the total included.
- **`barras.transaction_drafts`**: `id`, `user_id`, `account_id` or null, `source`, `state`, what was read, `fingerprint`, the transaction it became, `closed_at`, `created_at`; unique by person and fingerprint.
- **`barras.accounts`** gains `opening_balance`; **`barras.user_settings`** gains `time_zone`.
- `infra/staging/sql/roles.sql`: `barras-ingest` neither reads nor writes `transactions`, `categories` and `budgets`. On the drafts it has only the columns that erasing the old ones needs.
- The migrations expand first: the running code keeps working until the new one replaces it (ADR-0030). The code before BAR-44 sets `balance` alone, so BAR-44's plan says how `opening_balance` stays true across that deploy.

## 4. Changes by crate

- `kernel`: `ExpenseCategory` and the two permissions of budgets.
- `modules/capital`: transactions, categories, the month, drafts, and the ports `PersonZone` and `ReceiptReader`. `modules/budgets`: new. `modules/settings`: the time zone.
- `adapters/postgres`, `adapters/http`: the repositories, routes and DTOs. `adapters/providers`: the receipt reader. `adapters/redis`: the user event.
- `apps/api`: the bridges and the receipts' worker. `apps/ingest`: the job that erases old drafts.

## 5. Configuration

BAR-49 adds the receipt reader's URL, model, key and daily ceiling to `barras-api`, the key a `Secret`, and `API_DRAFT_KEY`, another `Secret`, which makes the drafts' fingerprints. It never changes: a new one would let old sources in again. The owner creates the key, and nothing is bought without their yes.

## 6. Tests

Besides the definition of done:

- **Balance:** a property test runs random records, edits, moves and deletions over accounts in several currencies, then compares each balance with the sum. An `int_` test runs two writes at once on one account, two edits that cross two accounts, and an edit beside another edit and beside a deletion of the same transaction. Another writes the snapshots of a person below zero and reads their Home on the days after.
- **Month:** 23:30 in Bogotá on the last day; a zone changed; February; the turn of the year.
- **Budgets:** the limit exactly met and passed; an expense in another currency; one without a rate; an expense edited out of the category.
- **Privacy:** another person's account, category, budget, draft and transaction each answer 404, by the path and by the body, on recording, editing, confirming and budgeting. No log line holds a note, a merchant or a password.
- **Drafts:** confirming twice at once records once; the same source twice makes one draft; the worker full, failing and restarted.
- **Home:** `load_dashboard` within its budget with transactions.

## 7. Done when

- Each card's done-when holds, as §3.1 changes it.
- The app can record an expense and show its new balance, month and budget from this contract alone.

## 8. Decisions to record

- **ADR, with BAR-44:** a balance stored and kept equal to its opening balance and its transactions, which may be negative.
- **ADR, with BAR-49:** documents read outside the request, in memory and never stored.
- **Glossary:** transaction, category, opening balance, budget, draft, statement, each in the pull request that builds it.
- **Schema and design:** the tables of §3.15, and the row of capital in the design's schema.

## 9. Questions for the owner

Each has a recommendation; "as you recommend" answers them all.

1. **May an account go below zero?** Recommended: yes. Someone who records an expense before their salary is not stopped, and an imported statement is not refused halfway. The app shows it in red.
2. **Transfers, credit cards, and buys that take money from an account?** Recommended: not in this version. The person corrects the balance by hand, and discards the draft of a transfer. A credit card is a debt, which would change what Home calls capital, so it deserves its own ticket.
3. **What of a budget in the wireframe?** Recommended: monthly budgets over all accounts first. Weekly and biweekly periods, the push alert at 80, 90 or 100%, choosing accounts, and carrying over what is left go to a later ticket. The app still marks a budget near its limit on screen.
4. **Which months does Lite see?** Recommended: the summary of the current month and the one before; Pro sees all, under the plan feature `FullHistory` (`crates/kernel/src/entitlements.rs:43`). Everyone can list all their own transactions.
5. **«Repetir cada mes»?** Recommended: a later ticket. The app hides that switch until then.
6. **Reading receipts: for whom, and may the photo go to an outside model?** Recommended: Lite and Pro alike, 30 a month each. The cost is an estimate from published prices, not a measurement: from about 0.0005 to 0.009 US dollars a receipt, by model. At the worst, 10,000 people using all 30, that is from about 130 to 2,700 dollars a month. BAR-49 measures it before anything is chosen, and the limit can go down. The photo goes to the model's provider, so the app asks first and the privacy policy must name it (BAR-60). A daily ceiling for everyone holds the bill below what you choose.

## 10. Left to the plans

The exact shape of each answer, the rate limits, the queue's bytes, a ceiling on open drafts, the events of a statement, the route of the time zone, the category a model may propose, and how `opening_balance` stays true across the deploy.

## 11. Risks

- **The balance drifts from its transactions.** One write path, locked rows and the property test guard it.
- **The banks change their statements.** A file no reader knows is refused, never guessed.
- **A model reads a wrong amount.** Nothing is recorded without the person, who sees each field.
- **Personal data grows.** Spending says a lot about a person. It is never logged, goes with the account, and only the receipt leaves the server, after the person accepts it.
