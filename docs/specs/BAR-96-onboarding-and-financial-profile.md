# BAR-96: Onboarding and financial profile

Date: 2026-12-16. Status: approved by the owner on 2026-12-16. The owner answered §9 Q5, the phone number, and Q7, the greeting, and confirmed stock interest in the profile and a route per setting; Q1 to Q4 and Q6 stand as recommended, since the owner merged the spec and asked to go on (§9).

Ticket: BAR-96 (O-03), <https://trello.com/c/LpaV3KJW>. The spec of stage 2 of the [work plan](../backlog/work-plan.md), Onboarding and financial profile. It governs the contract of BAR-19 (O-01); BAR-20 (O-02), the app's screens, follows it once the stage's designs are ready. Design: [foundation design](2026-11-15-barras-foundation-design.md) §3, §4 and §8; [schema](../schema/barras-schema.md); ADR-0003, ADR-0005, ADR-0007, ADR-0008, ADR-0010, ADR-0022, ADR-0030; the owner's wireframe v4, steps 1 to 7 of the financial profile, its summary, its tours and its menu.

**Call** marks a decision of this spec that the owner did not confirm one by one: approving the spec accepted them.

## 1. Intent

Stage 1 left a person signed in with an account that holds their email, role and consent, and nothing else (`migrations/20261213141202_create_identity.sql:12-23`). The foundation design says onboarding builds a declared financial profile and ends with its summary, and leaves the settling to this spec (design line 86). It also says the steps set the first preferences, currency and language (design line 81). The work plan adds that Home and Capital read the profile to fill the first accounts and the first budget, and that it never becomes advice (`docs/backlog/work-plan.md:99`).

This spec settles:

- what each of the seven steps keeps, and what a skip means;
- the fixed codes of every list, which later stages adopt;
- the tables, `user_settings`, `financial_profiles` and `currencies`;
- where the name and the phone number go, since the user's row belongs to identity;
- the routes, their permissions and their error codes;
- what the profile never holds: a risk the server infers.

After this stage:

- A signed-in person goes through seven steps, skips any of them but the name, and resumes where they left off on any device.
- The server keeps each answer as given: amounts as money with their currency, choices as fixed codes.
- The person completes onboarding, and the app shows the summary, «Listo, {nombre}», with the first of their objectives.
- Their display currency and language are settings they change later from the menu.
- The app marks each first-visit tour as seen, so it is shown once per person, not once per device.

## 2. Scope

In scope, all in BAR-19 (O-01):

- the `settings` module, created with `just new-module settings`;
- the seven steps, saved one at a time, and the completion;
- the lists the steps offer, served by the server;
- the settings: display currency, language, and the tours seen;
- the name and the optional phone number on the user, and both in `Me`;
- the permissions `settings:read` and `settings:write`;
- the demo user's settings and profile in `seeds/`.

Out of scope:

- The app's screens, the summary and the tours (BAR-20), which wait for the stage's designs.
- The risk a user's answers imply: not computed, not stored, until the legal review (L-01, BAR-60) says otherwise (§3.10).
- The Pro trial at the end of onboarding: skipped until the billing stage (`docs/backlog/work-plan.md:94`).
- Notification preferences and device tokens (P-04, BAR-31), the menu's theme (P-05, BAR-97), and the period of Home's change (BAR-22, BAR-97) (§3.12).
- The time zone (§3.9).
- Converting money between currencies, the bolívar included (H-01, BAR-21).
- Editing the name, the phone number, a photo and the account from Perfil (P-01, BAR-28), and deleting the account with its settings and profile.
- The catalogs of banks and exchanges with their logos and countries (H-03, BAR-23), of instruments (T-02, BAR-33) and of expense categories (C-02, BAR-44): each adopts the codes of §3.6.

## 3. Decisions

### 3.1 The seven steps

The steps follow the wireframe's order. Each is saved on its own, as the person leaves it, so that onboarding resumes on any phone.

| # | Step | What it keeps | Where |
| --- | --- | --- | --- |
| 1 | `name` | The name the app greets the person by, and their phone number if they give it | `barras.users.name` and `barras.users.phone` (identity) |
| 2 | `preferences` | The display currency; the cryptos they hold; their interest in stocks | `user_settings.display_currency`; `financial_profiles` |
| 3 | `institutions` | The banks, digital banks and wallets, and exchanges and brokers they use | `financial_profiles` |
| 4 | `income` | Their net monthly income, and optionally the gross, in one currency | `financial_profiles` |
| 5 | `fixed_expenses` | The kinds of their fixed expenses, and their monthly total in one currency | `financial_profiles` |
| 6 | `budget_plan` | The plan that splits their income into spending, saving and investing | `financial_profiles` |
| 7 | `goals` | What they want from Barras, in their order: the first is the summary's «Tu primera meta» | `financial_profiles` |

- The phone number, which the wireframe offers on step 1 as optional, is kept, as the owner answered (§9 Q5): optional, never verified, and never a way to sign in or recover an account (§3.4).
- The language is not asked: the app follows the phone's (§3.7).
- The risk the answers imply is neither asked nor inferred (§3.10).

### 3.2 A step saved, a step skipped (**Call**)

- Each step has its own route, `PUT /api/v1/onboarding/<step>` (§3.13), whose body holds the step's whole answer. Saving a step again replaces its answer: the person can go back.
- A save sends every field of its step: a field left out clears its answer. So the app sends a field the person did not change as `GET /api/v1/onboarding` answered it; on step 2 that keeps a display currency the menu set.
- A field that is absent or `null` was not answered. A list that is empty was answered with none: «No tengo cripto» is `cryptos: []`. So the server keeps the difference between "skipped" and "none", which Home and Capital need when they fill the first accounts and the first budget.
- A skip is a save with no field answered, the body `{}`. It moves the progress forward like any save, and it clears an answer the step had.
- Every step but the name can be skipped, as the BAR-20 card asks. The wireframe marks only steps 2 and 3 as optional; which steps the app lets the person skip is the app's choice, and the server accepts either (§9 Q3).
- Inside a step, a part that the step needs to mean anything is required when the step is answered: the net income on step 4, the monthly total on step 5, the plan on step 6. Answering only the gross income is refused.
- The progress is `lastStep`, the highest step saved, from 0 to 7. It only moves forward: saving step 2 after step 5 keeps 5. The app resumes at the step after it.
- Step 1 comes first: until it is saved, saving another step answers 409 `ONBOARDING_NAME_REQUIRED`. The steps after it may come in any order. So `lastStep` at 1 or more means the person has a name.
- A save of steps 2 to 7 is one port method, which the Postgres adapter runs in one transaction: the step's answer, the display currency of step 2, and the progress. Step 1 is the exception (§3.4).
- The steps stay writable after completion: the profile is what the person declares, and the menu of a later stage may let them correct it. A save after completion changes the answer and nothing else.

### 3.3 Completion (**Call**)

- `POST /api/v1/onboarding/complete` records the time onboarding ended, once. A second call answers the same time.
- It needs the name, and nothing else: `lastStep` at least 1 (§3.2), which no route lowers and no route clears the name behind. Without it, 409 `ONBOARDING_NAME_REQUIRED`. It reads no other module.
- It does not check that the person saw every step: the app can end onboarding early, and every answer it did not get stays `null`.
- After it, the app shows the summary, «Listo, {nombre}», with the first goal when there is one, then Home.
- The Pro trial the design offers at this point waits for the billing stage (`docs/backlog/work-plan.md:94`); the app keeps its place (BAR-20).

### 3.4 The name and the phone number belong to identity (**Call**; ADR-0003)

- The person's row belongs to identity, which owns `barras.users` (`migrations/20261213141202_create_identity.sql:12-23`), and Perfil will edit the name and the phone number there (P-01). So each is a column of `barras.users`, not of a settings table.
- Step 1 is still a route of the onboarding, so that the app saves every step the same way. The `settings` module declares a port, `AccountDetails`, whose one method sets a user's name and phone number together; the composition root of `barras-api` bridges it to a new identity use case, `SetAccountDetails`, which writes both in one statement. This is the bridge ADR-0003 names for a module that needs another.
- The name and the phone number are written first, then the progress. Each write is its own transaction: if the second fails, the request fails and the name and the phone number stay; saving step 1 again writes the same answer and moves the progress. No step needs the two at once.
- `PersonName` is a type of the kernel, since both modules hold it: identity keeps it and settings passes it on. Its rules:
  - leading and trailing white space is removed;
  - then 1 to 50 characters (Unicode scalar values);
  - no control character (`char::is_control`), so no line break.
- It is the name the app greets by, not a legal name: nothing checks it, and nothing but the app shows it.
- `PhoneNumber` is a type of the kernel too, for the same reason. Its rule is the shape of E.164: `+`, then 7 to 15 digits, the first not 0, as `+573001234567`; nothing else, so no space or dash. The app sends it in that shape from its country picker. Nothing checks it against a country's numbering plan, which would need a new crate.
- The phone number is optional, and the send-whole rule of §3.2 holds: step 1 without it, or with `null`, clears it. It is not unique, and nothing verifies it.
- It is never a way to sign in or recover an account, which go through the email and the passkeys (ADR-0038). Nothing in Barras calls it, texts it or sends it to another system; it is never logged, and no error message quotes it.
- `Me` gains `name`, `null` until step 1 is saved, and `phone`, `null` unless given. `Me` is the answer of `GET /api/v1/me` (`crates/adapters/http/src/identity/routes.rs:516-519`) and the account of every sign-in (`crates/adapters/http/src/identity/dto/me.rs:70`), so the app knows both from its first answer, and sends the phone number back when step 1 is saved again.

### 3.5 The answers

Every body is a JSON object, as every request body is (`CLAUDE.md`, Contract with the app). A field that is absent or `null` was not answered, so a skip's body is `{}`.

Step 1, `name`: `{ "name": "…", "phone": "…" }`, the name required, the phone number optional (§3.4).

Step 2, `preferences`: `{ displayCurrency, cryptos, stockInterest }`.

- `displayCurrency`: a code of the currency list (§3.8). It is the same value as the setting of §3.7: answering it here sets the setting, and skipping it clears the setting.
- `cryptos`: a list of crypto codes; `[]` is «No tengo cripto».
- `stockInterest`: `already_invest`, `interested` or `not_now`.

Step 3, `institutions`: `{ institutions }`, a list of institution codes. The wireframe's three groups are one list, since each code knows its kind; one `other` stands for any institution the list lacks.

Step 4, `income`: `{ currency, net, gross }`.

- `currency`: a code of the currency list.
- `net`: required once any field of the step is answered.
- `gross`: optional, and at least `net`.

Both amounts are in the step's one currency, so the server compares them without converting. Each is money as the API sends it (ADR-0008): a string of 1 to 18 digits with at most two decimals (`crates/kernel/src/money.rs:36-44`), greater than zero.

Step 5, `fixed_expenses`: `{ kinds, currency, monthlyTotal }`. Once any field is answered, all three are required:

- `kinds`: a list of expense codes, which may be empty;
- `currency`: a code of the currency list;
- `monthlyTotal`: an amount greater than zero.

Step 6, `budget_plan`: `{ plan, spending, saving, investing }`, the plan and its split in whole percentages:

| Code | Wireframe | Split |
| --- | --- | --- |
| `balanced` | Equilibrado | 60 / 25 / 15 |
| `saver` | Ahorrador | 55 / 35 / 10 |
| `investor` | Inversionista | 55 / 15 / 30 |
| `custom` | A mi medida | the person's, each a multiple of 5 from 0 to 60, summing 100 |

- For the three fixed plans the body sends the plan alone, and the server keeps its split; a split sent with one is refused. `custom` requires the three.
- A split without a plan is refused.
- The split is stored with the answer, so a later change to a plan's split does not rewrite what the person chose.
- The label «El más elegido» on Equilibrado is the app's text. No count stands behind it, so it is not a fact the server states.

Step 7, `goals`: `{ goals }`, a list of 1 to 4 goal codes, in the person's order (§9 Q4).

Every list refuses a code twice and a code outside its catalog. Every rule of this section answers 422 `VALIDATION_FAILED` with its path in `error.fields`, as the BAR-19 card asks.

### 3.6 Fixed codes (**Call**; ADR-0042)

- Every list the person picks from is a catalog of fixed codes.
- **The code.** Each item has a code of 1 to 32 characters of lower-case ASCII letters, digits and `_`, which starts with a letter.
  - A code is public API, as an error code is (ADR-0006): it is never renamed and never given to another item.
  - An item Barras stops offering leaves the lists route, and a new save refuses it. Its code stays in the catalog, marked retired, so that an answer that holds it still reads: a code is never deleted.
- **The catalog lives in code.** Each catalog is an enum of the `settings` domain, with its items in the order the app shows them. The boundary validates every code against it.
- **The database guards it too.** Each column keeps the code as text, and a CHECK lists the codes, `<@ ARRAY[…]` for a list, so the database refuses what the code would.
  - Adding a code is a change of the enum and a migration that widens the CHECK.
  - An `int_` test writes every code of each catalog, and one outside it.
- **The app writes the words.** The app shows its own words for each code, in Spanish and English, as it does for an error code (ADR-0005).
  - The server serves only the proper names, which no language changes: an institution's name, a crypto's ticker.
  - The app hides a code it has no words for. So a code the server adds later reaches an older app without breaking it.
  - Institutions are the exception, since they carry their name: an older app shows a new bank by its name.
- **Later stages adopt these codes**:
  - H-03 (BAR-23) keys its banks and exchanges by the institution codes;
  - T-02 (BAR-33) maps the crypto codes to its instruments;
  - C-02 (BAR-44) starts a person's categories from the expense codes.
- A currency is the one exception: its code is ISO 4217's, upper-case, as the kernel's `Currency` holds it (`crates/kernel/src/currency.rs:7-14`), and its list is a table (§3.8).

The catalogs, each in the order the app shows it:

| Catalog | Codes | The server also serves |
| --- | --- | --- |
| Cryptos | `btc`, `eth`, `usdt`, `usdc`, `sol`, `other` | the ticker: BTC, ETH, USDT, USDC, SOL |
| Stock interest | `already_invest`, `interested`, `not_now` | |
| Institutions, kind `bank` | `bancolombia`, `davivienda`, `banco_de_bogota`, `bbva`, `scotiabank_colpatria` | the name: Bancolombia, Davivienda, Banco de Bogotá, BBVA, Scotiabank Colpatria |
| Institutions, kind `neobank_or_wallet` | `nu`, `nequi`, `daviplata`, `lulo_bank`, `rappipay` | the name: Nu, Nequi, Daviplata, Lulo Bank, RappiPay |
| Institutions, kind `exchange_or_broker` | `binance`, `bitso`, `buda`, `trii` | the name: Binance, Bitso, Buda, trii |
| Institutions, kind `other` | `other`, any institution the list lacks, whatever its kind | none: the app's word |
| Expense kinds | `housing`, `utilities`, `groceries`, `transport`, `internet_and_phone`, `health`, `education`, `debt`, `subscriptions`, `insurance`, `other` | |
| Budget plans | `balanced`, `saver`, `investor`, `custom` | the split of each fixed plan |
| Goals | `control_spending`, `save_for_goal`, `grow_money`, `get_out_of_debt` | |
| Languages | `es`, `en` | |
| Tours | `home`, `markets`, `indicators`, `news`, `capital`, `goals` | |

The tours follow the wireframe's: Home, Mercados, Cifras oficiales, Noticias, Capital and Metas. Which items each list holds is the owner's (§9 Q6).

### 3.7 The settings (**Call**)

- One row per person in `user_settings`, made by the first write: a step saved, a setting changed, a tour seen. A read with no row answers what a new row would hold.
- **Display currency.** A code of the currency list, or `null` until the person chooses one, on step 2 or in the menu.
  - While it is `null`, the default applies: USD (§9 Q2).
  - `GET /api/v1/settings` answers the currency in force, never `null`.
  - The onboarding's step 2 answers the stored value, `null` included, so that a skipped choice reads as skipped.
- **Language.** `es`, `en` or `null`, which follows the phone's language, as the wireframe says.
  - The menu sets one, and setting `null` again follows the phone.
  - A text the server writes for the person in a later stage, such as a push notification (P-04), takes `es` while it is `null`.
- **Tours seen.** The codes of the first-visit tours the person has seen, so each tour shows once per person, not once per phone.
  - Marking one is idempotent, and nothing removes it.
  - Showing the tours again is a later stage's choice.
- Each setting has its own write, so that changing one never stores the other: `PUT /api/v1/settings/display-currency` takes `{ displayCurrency }`, and `PUT /api/v1/settings/language` takes `{ language }`. On either, an absent or `null` value goes back to the default: USD for the currency, the phone's language for the language.

### 3.8 The currency list (**Call**; ADR-0030)

- The currencies Barras offers are data, as the kernel's `Currency` says of itself (`crates/kernel/src/currency.rs:7-8`). So they are a table, `barras.currencies`, which `user_settings` and `financial_profiles` refer to.
- A migration writes the rows, never a seed: reference data that every environment needs comes from a migration (ADR-0030).
- The list is also in code, in the `settings` domain, so that a request is validated without reading the database. An `int_` test keeps the table and the code equal, as `int_permissions` does for the permissions (`crates/adapters/postgres/tests/int_permissions.rs:31`).
- **The list.** COP, USD, EUR and VES, in that order, as the wireframe offers them everywhere (§9 Q1). The kernel gains the constants `EUR` and `VES`, beside `COP` and `USD` (`crates/kernel/src/currency.rs:13-14`).
- **VES.** A person may choose the bolívar now, but nothing in this stage converts money.
  - H-01 (BAR-21) brings the rates, and with them the bolívar at the official rate of Venezuela's central bank, never the parallel rate (design line 109).
  - Until then, Home shows each amount in its own currency.
- The amounts of steps 4 and 5 take a currency of the list too.

### 3.9 No time zone yet (**Call**)

- The foundation puts a time zone in `user_settings` (design line 413), which applies only when presenting or grouping, such as a budget's month (design line 259).
- Nothing in this stage groups by a person's date, and no wireframe step asks for one.
- Validating a time-zone name needs a time-zone database. None of the crates a module may take holds one (`CLAUDE.md`, Dependency rule), so it would need a new dependency, or Postgres's list in the adapter.
- So the first stage that groups by the person's date adds the column and chooses that authority: the budgets of the Capital stage. Until then the app presents dates in the phone's time zone.

### 3.10 No risk profile (owner's decision; ADR-0022)

- The owner decided that no risk profile is asked, computed or stored before the legal review of L-01 (BAR-60).
- The wireframe v4 notes that the risk is inferred from the plan, the stocks, the cryptos, the goals and the budget, and "only stored". This spec supersedes that note: nothing infers it, and nothing stores it.
- No table has a column for it, and no answer has a field for it.
- No DTO has a field for it, and every DTO of this stage refuses a field it does not name, with `#[serde(deny_unknown_fields)]`, which no route's DTO takes today. Each body is a flat object, so such a field answers 400 `MALFORMED_REQUEST` (`crates/adapters/http/src/extract/validated_json.rs:49-51`). So an app that sends a `risk` is refused.
- The rule has a second reason: a field left out clears its answer (§3.2), so a misspelt field would clear an answer and answer 200. It costs no app: the server is deployed before any app that sends a new field.
- The profile serves budgets, goals and explanations, never a suggestion to buy or sell (`docs/backlog/work-plan.md:99`). Changing that needs L-01's review and a new ADR.

### 3.11 Permissions (BAR-17 plan)

- Two new permissions in the kernel's `Permission`, whose catalog holds `account:read` and `account:write` alone today (`crates/kernel/src/access.rs:12-30`):
  - `settings:read`, for the reads;
  - `settings:write`, for the writes, step 1 included, since it is a step of the onboarding.
- `Role::permissions` grants both to `trader` (`crates/kernel/src/auth.rs:26-28`).
- A migration adds their rows to `barras.permissions` and `barras.role_permissions`, as `migrations/20261214033758_create_permissions.sql` did. `int_permissions` then holds the tables equal to the code (`crates/adapters/postgres/tests/int_permissions.rs:31`).
- No route names a plan feature: onboarding and the settings are the same on Lite and Pro.

### 3.12 What waits for other stages

The wireframe's menu shows settings this stage does not build:

- **Notification preferences**, the four kinds of the menu with the price alerts of Pro: P-04 (BAR-31), with the device tokens it needs.
- **The theme**, dark, light or the system's: P-05 (BAR-97). The recommendation is that it stays on the phone, since it says how that phone shows the app.
- **The period of Home's change**, 24 hours, 7 days or 30 days: the Home spec (BAR-22) sets the period the dashboard computes by default, and the menu spec (BAR-97) lets the person choose one, which then joins `user_settings`.
- **Editing the name, a photo and the account, and deleting the account**: P-01 (BAR-28). The tables of this stage go with the account whichever way P-01 deletes it (§3.15).

### 3.13 The routes

Every route is signed in. The access codes are those `ApiRouter::route` adds: `UNAUTHENTICATED`, `TOKEN_EXPIRED` and `PERMISSION_DENIED`.

| Route | Access | Answer | Its own codes |
| --- | --- | --- | --- |
| `GET /api/v1/onboarding` | `settings:read` | `Onboarding`: the progress and the answers of steps 2 to 7, `null` where not answered | `SETTINGS_UNAVAILABLE` |
| `PUT /api/v1/onboarding/name` | `settings:write` | `OnboardingProgress` | `VALIDATION_FAILED`, `SETTINGS_UNAVAILABLE` |
| `PUT /api/v1/onboarding/preferences` | `settings:write` | `OnboardingProgress` | `VALIDATION_FAILED`, `ONBOARDING_NAME_REQUIRED`, `SETTINGS_UNAVAILABLE` |
| `PUT /api/v1/onboarding/institutions` | `settings:write` | the same | the same |
| `PUT /api/v1/onboarding/income` | `settings:write` | the same | the same |
| `PUT /api/v1/onboarding/fixed-expenses` | `settings:write` | the same | the same |
| `PUT /api/v1/onboarding/budget-plan` | `settings:write` | the same | the same |
| `PUT /api/v1/onboarding/goals` | `settings:write` | the same | the same |
| `POST /api/v1/onboarding/complete` | `settings:write` | `OnboardingProgress` | `ONBOARDING_NAME_REQUIRED`, `SETTINGS_UNAVAILABLE` |
| `GET /api/v1/settings` | `settings:read` | `Settings` | `SETTINGS_UNAVAILABLE` |
| `PUT /api/v1/settings/display-currency` | `settings:write` | `Settings` | `VALIDATION_FAILED`, `SETTINGS_UNAVAILABLE` |
| `PUT /api/v1/settings/language` | `settings:write` | `Settings` | `VALIDATION_FAILED`, `SETTINGS_UNAVAILABLE` |
| `POST /api/v1/settings/tours-seen` | `settings:write` | `NoData` | `VALIDATION_FAILED`, `SETTINGS_UNAVAILABLE` |
| `GET /api/v1/options` | `settings:read` | `Options`: every catalog of §3.6, the currency list and the default display currency | none |

- A step's path is its code with `-` for `_`.
- **The answers' shapes:**
  - `OnboardingProgress` is `{ lastStep, completedAt }`, `completedAt` `null` until completion.
  - `Settings` is `{ displayCurrency, language, toursSeen, onboarding }`, the last an `OnboardingProgress`. After sign-in the app needs one read to choose between the onboarding and Home.
  - `POST /api/v1/settings/tours-seen` takes `{ tour }`, so that an unknown tour answers 422 with its field, as every unknown code does.
- **`GET /api/v1/options` reads no database.** Its catalogs are in code, the currency list included (§3.8), so it answers the same to every person. It is signed in because only a signed-in person needs it.
- **Step 1's answer is the name and the phone number in `Me`**, which the app holds from its sign-in: `barras.users` belongs to identity, so no settings query reads it (§3.4).
- **Reads take one query each.** `GET /api/v1/onboarding` reads `user_settings` and `financial_profiles` in one query, and `GET /api/v1/settings` reads `user_settings` alone (ADR-0014).

### 3.14 The error codes

The `settings` module's, besides the HTTP adapter's (`VALIDATION_FAILED`) and the access codes:

| `error.code` | Status | When |
| --- | --- | --- |
| `ONBOARDING_NAME_REQUIRED` | 409 | A step after the first, or the completion, before step 1 is saved |
| `SETTINGS_UNAVAILABLE` | 503 | Postgres did not answer, or the identity use case behind step 1 answered that it was unavailable |

- Every route that can answer `SETTINGS_UNAVAILABLE` documents its 503, since a route's own code at that status needs its status documented (`CLAUDE.md`, Contract with the app).

### 3.15 The tables (ADR-0007, ADR-0008)

- **`barras.users`** gains `name text NULL`, with a CHECK of 1 to 50 characters, and `phone text NULL`, with a CHECK of the E.164 shape, not unique. The domain types hold the other rules (§3.4).
- **`barras.currencies`**:
  - `code text PRIMARY KEY`, with a CHECK of three upper-case letters;
  - `position smallint NOT NULL UNIQUE`, the order of the list;
  - its four rows, written by the migration.
- **`barras.user_settings`**, one row per person:
  - `user_id uuid PRIMARY KEY REFERENCES barras.users (id) ON DELETE CASCADE`;
  - `display_currency text NULL REFERENCES barras.currencies (code)`;
  - `language text NULL`, CHECK `es` or `en`;
  - `onboarding_last_step smallint NOT NULL DEFAULT 0`, CHECK from 0 to 7;
  - `onboarding_completed_at timestamptz NULL`, CHECK only when the last step is 1 or more;
  - `tours_seen text[] NOT NULL DEFAULT '{}'`, CHECK within the tours' codes;
  - `created_at` and `updated_at`, `timestamptz NOT NULL`.
- **`barras.financial_profiles`**, one row per person:
  - `user_id uuid PRIMARY KEY REFERENCES barras.users (id) ON DELETE CASCADE`;
  - `cryptos text[] NULL`, `stock_interest text NULL`, `institutions text[] NULL`, each with the CHECK of its catalog;
  - `income_currency text NULL REFERENCES barras.currencies (code)`, `net_income numeric(20,2) NULL` and `gross_income numeric(20,2) NULL`. A CHECK: the currency and the net come together; the gross comes only with them; the net is above zero; the gross is at least the net;
  - `fixed_expense_kinds text[] NULL`, `fixed_expenses_currency text NULL REFERENCES barras.currencies (code)` and `fixed_expenses_total numeric(20,2) NULL`. A CHECK: the three come together; the total is above zero;
  - `budget_plan text NULL`, `spending_percent`, `saving_percent` and `investing_percent`, each `smallint NULL`. A CHECK: the four come together; each is a multiple of 5 from 0 to 60; they sum 100;
  - `goals text[] NULL`. A CHECK: within the goals' codes, with 1 to 4 items;
  - `created_at` and `updated_at`, `timestamptz NOT NULL`.
- Each CHECK carries a comment that says why (ADR-0007). A repeated code in a list is refused by the domain, not by the database.
- **`ON DELETE CASCADE`** (**Call**): settings and a profile mean nothing without their account. So whichever way P-01 deletes an account, these rows go with it, and settings never blocks the deletion.
- **The seeds**: the demo user (`seeds/20261213144851_demo_user.sql`) gains a name, a phone number, settings and a whole profile, with onboarding completed, so that a local run lands on Home.

### 3.16 The order of the work

- BAR-19 is the one backend ticket. Its plan, `docs/plans/BAR-19-<topic>.md`, cites this spec and orders its commits. The likely order:
  1. the kernel's types;
  2. the migrations;
  3. the module;
  4. identity's `SetAccountDetails`;
  5. the adapters;
  6. the routes;
  7. the seeds.
- BAR-20, the app's screens, follows when the stage's designs are ready. Its frontend spec, in `barras-frontend`, links this one.

## 4. Changes by crate

Every change is BAR-19's.

| Crate | Change |
| --- | --- |
| `crates/kernel` | `PersonName` and `PhoneNumber` (§3.4); the currencies `EUR` and `VES` (§3.8); `settings:read` and `settings:write`, granted to `trader` (§3.11) |
| `crates/modules/settings` | New, from `just new-module settings`. The catalogs of §3.6, the steps' answers and their rules, the progress, the settings; the ports `OnboardingStore`, `SettingsStore` and `AccountDetails`; one use case per route; `SettingsError`; its `README.md` |
| `crates/modules/identity` | The use case `SetAccountDetails`; `name` and `phone` in `Me` (`crates/modules/identity/src/domain/sign_in.rs:32`) and in the repository's read of an account; its `README.md` |
| `crates/adapters/postgres` | The migrations of §3.11 and §3.15; the settings repositories and their mappers; `barras.users.name` and `phone` in identity's repository |
| `crates/adapters/http` | `crates/adapters/http/src/settings/`, with `routes.rs` and a DTO per action (§3.13); `name` and `phone` in the `Me` DTO (`crates/adapters/http/src/identity/dto/me.rs:10-35`) |
| `apps/api` | The bridge from `AccountDetails` to `SetAccountDetails`, and the wiring of the settings use cases beside identity's (`apps/api/src/identity.rs:52`, `:89`), offline ones included |
| `seeds/` | The demo user's name, phone number, settings and whole profile, written only where the seed writes the user (§3.15) |
| `openapi.json` | The routes of §3.13, and `name` and `phone` in `Me`, from `just openapi` |
| `.sqlx/` | The new queries, from `just db-prepare` |

## 5. Configuration

None. No variable is added: the catalogs and the currency list are in code and in migrations.

## 6. Tests

By layer (ADR-0017):

- **Domain.**
  - `PersonName`: trimmed, 1 and 50 characters, 51 refused, a line break refused, a name of emoji counted by scalar values.
  - Each catalog: every code reads back as itself, a code outside it is refused, a retired code reads but is refused on a save.
  - Each step's rules: a code twice, the gross under the net, an amount of zero, a split with a plan that has one, a custom split off by 5 or over 60, one goal and five goals.
  - The progress moves only forward.
- **Use cases, with fake ports.**
  - Each step saves and replaces, and a skip, `{}`, clears.
  - Step 2 saved with the display currency as read keeps the menu's choice; saved without it, clears it.
  - Before step 1 every other step and the completion answer `ONBOARDING_NAME_REQUIRED`, and nothing is written.
  - The completion answers the same time twice.
  - A read with no row answers a new person's settings, the default currency in force.
  - A tour marked twice is kept once.
  - A store that fails answers `SETTINGS_UNAVAILABLE`.
  - The account's port failing leaves the progress where it was.
  - `PhoneNumber`: 7 and 15 digits, 6 and 16 refused, a leading 0 refused, a space or a dash refused.
- **Identity:** `SetAccountDetails` with a fake repository, a phone number left out clearing the one kept; `Me` carries the name and the phone number.
- **Mappers.** A round trip in both directions for `user_settings` and `financial_profiles`, every `null` included.
- **`int_` tests, against a Postgres container:**
  - the repositories: each step's write, the progress kept at its highest when an earlier step is saved last, two saves of one step at once;
  - each CHECK: every code of each catalog is accepted and one outside it refused, and the database refuses what the domain refuses;
  - `barras.currencies` equals the code's list, as `int_permissions` holds the permissions;
  - `int_permissions` itself, which then expects the two new permissions;
  - deleting a user deletes their settings and profile;
  - the seeds: the demo user keeps a profile, and a demo user who signed up before the seeds ran keeps theirs, as `crates/adapters/postgres/tests/int_identity.rs:352` holds for the account.
- **`e2e_` tests, through `TestClient`:**
  - the whole flow, from step 1 to the completion, then `GET /api/v1/onboarding`, `GET /api/v1/settings` and `GET /api/v1/me` with the name and the phone number;
  - every route without a token, 401;
  - every field rule, 422 with its path in `error.fields`;
  - a body with `risk`, or with a misspelt field, refused with 400 `MALFORMED_REQUEST`, the stored answer unchanged (§3.10);
  - a step before the name, 409;
  - each setting's write leaves the other setting as it was;
  - the store down, 503;
  - `GET /api/v1/options` answers every catalog in its order, without a database.
- `metadata_problems` and `just openapi-check` hold the document.

## 7. Done when

- A person signed in through the app's routes saves the seven steps, skips any but the name, completes onboarding and reads back each answer, their settings, and their name and phone number in `Me`.
- The demo user lands with a completed onboarding after `just db-reset`.
- No column, field or code holds a risk.
- The code follows ADR-0042, or a change of it is in the same pull request.
- `openapi.json`, `docs/schema/barras-schema.md`, the glossary, the `settings` and identity `README.md` files and `CLAUDE.md` are current.
- `just verify` and `just test-int` are green.

## 8. Decisions to record

In this pull request, with the spec:

- **ADR-0042, Fixed codes for the lists a person picks from**, `Proposed`: §3.6. It is the one pattern of this stage that later stages share, so it is an ADR, not a line of a spec.
- `docs/schema/barras-schema.md`: the columns of §3.15, `barras.users.name` and `barras.users.phone`, and the settings section without the time zone and the notification preferences, which wait for their stages (§3.9, §3.12).
- `docs/glossary.md`:
  - financial profile, onboarding, onboarding draft, display currency and the `settings` module, as §3 settles them;
  - new terms: fixed code, onboarding progress, first-visit tour.
- The foundation design, each line marked as changed by this spec:
  - line 81: the language is not asked, the app follows the phone (§3.7);
  - line 89: the tours are those of §3.6;
  - line 109: the currency list is the table of a migration, not a seed, with the list §9 Q1 settles;
  - line 413: `user_settings` as §3.15 has it;
  - line 424: the currency list, the permission catalog and the role were never seeds (ADR-0030), and the banks and exchanges wait for H-03.

With BAR-19:

- `CLAUDE.md`: the fixed codes, the settings module's routes and permissions, and `Me`'s name and phone number.
- The `settings` module's `README.md`, and identity's.

## 9. Questions for the owner

Product choices only; the rest is decided above. Each has a recommendation, which the spec already follows.

The owner answered on 2026-12-16: Q5, the phone number is kept, against the recommendation; Q7, the greeting does not say a gender, as recommended. The owner did not answer Q1 to Q4 and Q6 one by one, merged the spec and asked to go on, so each stands as recommended; a code of Q6 can still change until BAR-19 merges, and only retires after. The owner also confirmed that the interest in stocks belongs to the profile (§3.5) and that each setting has its own route (§3.7).

1. **The currency list.** The wireframe offers COP, USD, EUR and VES everywhere; the design lists GBP, MXN and BRL too (design line 109). Each currency on the list is a rate that H-01 must find a source for. Recommended: the wireframe's four.
2. **The default display currency.** The wireframe says USD, which the person sees until they choose. Barras is for people in Colombia, who earn in pesos. Recommended: USD, as the wireframe says, since step 2 asks for it first and most people choose.
3. **Which steps can be skipped.** The BAR-20 card says every step but the name; the wireframe marks only steps 2 and 3 as optional. The server accepts either. Recommended: every step but the name, so that no one leaves at a question they do not want to answer.
4. **One goal or several.** The wireframe v4 takes several, in order. Recommended: 1 to 4, in order, as v4 does; the first is the summary's «Tu primera meta».
5. **The phone number on step 1.** The wireframe offers it as optional, and Perfil edits it. Nothing in Barras uses it: sign-in and recovery go through the email and the passkeys (ADR-0038). Recommended: not kept. A phone number kept later would be unverified, and never a way to sign in or recover an account. **Answered: kept**, optional, on step 1 and in Perfil, unverified and never a way to sign in or recover an account (§3.4).
6. **What each list holds.** The institutions, the cryptos, the expense kinds and the goals of §3.6. A code is never renamed, so this is the cheap moment to change them. One institution `other` stands for any the list lacks, bank, wallet or exchange; an `other` per group would say which. Recommended: the lists of §3.6, with one `other`.
7. **The greeting.** «Bienvenido, {nombre}» says the person's gender, which Barras does not ask. Recommended: a form that does not, such as «Hola, {nombre}» or «Te damos la bienvenida, {nombre}». It is the app's text (BAR-20); the server keeps no gender. **Answered: a form that says no gender**, its words chosen with BAR-20.

## 10. Left to the plan

- The DTOs' names, and `#[schema(as = …)]` where a name meets another module's.
- The ports' exact methods, and whether one repository serves both tables.
- The migrations' order and names: the permissions, the currencies, `users.name` and `users.phone`, then the two tables.
- How `GET /api/v1/onboarding` reads both tables in its one query.
- The seed's values, written only where the seed writes the demo user (`crates/adapters/postgres/tests/int_identity.rs:352`).
- The `SettingsError` variants behind each code, and the errors of identity's `SetAccountDetails`.

## 11. Risks

- **A code is forever.** A code named badly now stays public. §9 Q6 is the moment to change one; after BAR-19 merges, a code only retires.
- **Two writes for step 1.** The name and the phone number, then the progress, are separate transactions (§3.4). If the second fails, the name and the phone number stay and the progress does not move; the request answers 503 and saving the step again repairs it.
- **Two phones at once.** Two saves of one step: the last one wins, as with any edit. The progress keeps the highest step, whatever the order.
- **USD before rates.** A person who chooses USD or VES sees their amounts in their own currency until H-01 brings the rates (§3.8).
- **The phone number is personal data**, and no feature uses it yet. It is never logged, quoted in an error, sent to another system or used to sign in (§3.4); the legal text of L-01 (BAR-60) must name it and why Barras keeps it.
- **Personal data.** Income and expenses are personal data under Ley 1581 de 2012. The consent the person gives at sign-up, `draft-1`, covers what they record in the app (`migrations/20261213141203_publish_consent_draft_1.sql:10-11`); the legal text of L-01 (BAR-60) must name the financial profile. Deleting the account deletes the profile (§3.15).
- **The wireframe's risk note.** A later stage may read the wireframe and infer a risk. §3.10 forbids it until L-01 says otherwise, no table has a place for it, and the DTOs refuse the field.
- **An app without a code's words.** An older app hides a code it does not know, so the person may not see a new expense kind until they update. Institutions show their name.

## Sources

- [ADR-0003](../adr/0003-hexagonal-layers-enforced-by-crates.md), [ADR-0005](../adr/0005-http-contract.md), [ADR-0006](../adr/0006-errors-as-typed-results.md), [ADR-0007](../adr/0007-data-access.md), [ADR-0008](../adr/0008-money-time-and-ids.md), [ADR-0010](../adr/0010-authorisation-and-entitlements.md), [ADR-0014](../adr/0014-performance-budgets.md), [ADR-0017](../adr/0017-definition-of-done.md), [ADR-0022](../adr/0022-informational-suggestions.md), [ADR-0030](../adr/0030-database-foundation.md), [ADR-0038](../adr/0038-sign-in-without-passwords.md).
- The [foundation design](2026-11-15-barras-foundation-design.md), lines 81, 86, 89, 108, 109, 259, 413 and 424; the [work plan](../backlog/work-plan.md), lines 94, 99 and 107 to 115; the [schema](../schema/barras-schema.md), the settings section.
- The Trello cards of BAR-96, BAR-19 and BAR-20, read on 2026-12-16.
- The owner's wireframe v4: steps 1 to 7 of the financial profile, the summary, the tours, the menu and Perfil.
- Ley 1581 de 2012, art. 3.
