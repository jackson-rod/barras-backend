# BAR-19: onboarding and settings, implementation plan

Date: 2026-12-16. Spec: [BAR-96 spec](../specs/BAR-96-onboarding-and-financial-profile.md), approved.

The spec says what BAR-19 builds:
- the seven steps, their saves and skips, and the completion of §3.1 to §3.3 (`:55-92`);
- the name and the phone number in identity, through `AccountDetails` and `SetAccountDetails` (§3.4, `:94-107`);
- the answers and their rules (§3.5, `:109-153`), on the fixed codes of §3.6 (`:155-191`);
- the settings (§3.7, `:193-206`) and the currency list (§3.8, `:208-217`);
- the two permissions (§3.11, `:235-242`), the fourteen routes (§3.13, `:253-281`) and the two error codes (§3.14, `:283-292`);
- the tables and the seeds (§3.15, `:294-319`), in the order of §3.16 (`:321-331`);
- the changes by crate (§4, `:333-347`), the tests (§6, `:353-390`) and the "done when" (§7, `:392-399`);
- the docs left to BAR-19 (§8, `:417-420`), the points left to the plan (§10, `:436-443`) and the risks (§11, `:445-454`).

ADR-0042 sets the fixed codes (`docs/adr/0042-fixed-codes-for-the-lists-a-person-picks-from.md`). This plan says how: the files, the types, the order, the tests. "Refinements of the spec" says where the code made a statement of the spec incomplete, or where the plan reads it one way of two.

BAR-19 adds five migrations: the two permissions, `barras.users.name` and `phone`, and the tables `barras.currencies`, `barras.user_settings` and `barras.financial_profiles`. It adds no variable (§5, `:349-351`) and no dependency outside the workspace.

## How the work runs

- **One pull request**, `feat/BAR-19-onboarding-and-settings`, from `develop` at the merge of the spec (`2809ef3`). It is green alone under `just verify` and `just test-int`.
- **One task at a time, test first.** Each task's tests are written and seen to fail before its code (`ub-mode`). Errors are asserted by `code`, never by message (ADR-0017).
- **Every commit compiles and passes the hooks:** `cargo check --workspace --all-targets` passes after it, and so does `just lint`, which fails on a workspace dependency that no member takes. So `barras-settings` enters `[workspace.dependencies]` in the task whose crate first takes it, followed by `just hakari`; a port gains a method only in a task that gives every implementor that method; a query's `.sqlx/` file is committed with it (`just db-prepare`); every file under `src/domain/` and `src/application/` holds its `#[cfg(test)]` from its first commit (`check-structure`); and every task that changes a route runs `just openapi`.
- **Each migration enters with the code that reads it and the test that holds it**, so that no commit has a table its tests do not cover (R1).
- **Docs move with the code.** Each task names the lines it makes false or adds: `CLAUDE.md`, identity's `README.md`, the new `settings` `README.md`, `docs/schema/barras-schema.md` where the code differs from it, and `docs/glossary.md` for any new term. ADR-0042, the glossary's terms and the schema's sections came with the spec.
- **No new ADR.** ADR-0042, `Proposed`, holds the one new pattern.
- **The card** went to `EN PROCESO` when this plan started, and goes to `EN PRUEBA` when the branch is pushed (ADR-0025).

## Refinements of the spec

**R1. Each migration lands with its code, so the order of §3.16 changes.** §3.16 puts the migrations second (`:325`), and §10 leaves their order to the plan (`:440`). Run first, they would be tables that no test of their commit reads. So:
- the permissions' rows come with the kernel's two permissions, which `int_permissions` holds equal (Task 1);
- `barras.users.name` and `phone` come with identity's read of them (Task 2);
- `barras.currencies` and `barras.user_settings` come with the settings repository (Task 5), whose test holds the table equal to the code's list;
- `barras.financial_profiles` comes with the onboarding repository (Task 6).

The migrations run in that order: permissions, users, currencies, settings, profiles. No table refers to one that comes after it.

**R2. The card asked for more than the spec builds.** The newest word wins. The card's description dates from 2026-12-13; the wireframe v4 (2026-12-14), its notes (2026-12-16) and the approved spec, with the owner's answers of the same day, came after it. The BAR-19 card puts a time zone, the notification preferences and the interest in stocks in `user_settings`. The approved spec supersedes it:
- the time zone waits for the Capital stage's budgets (§3.9, `:219-224`);
- the notification preferences wait for P-04 (§3.12, `:248`);
- the interest in stocks is a field of the profile, as the owner confirmed (`:119`, `:426`).

The card's "done when" holds as written: the e2e tests save a step, resume, complete and set each setting, and an unknown currency, language or code answers 422 (Task 8). The pull request's description names the difference; the card's text is the owner's to change.

**R3. Step 4's currency is required once any field is answered.** §3.5 lists `currency` without saying so (`:125`), while the table's CHECK makes the currency and the net come together (`:312`). So once any of the three fields is answered, the currency and the net are both required; the gross stays optional.

**R4. The six steps after the name share one use case.** §4 says "one use case per route" (`:340`). The routes of steps 2 to 7 do one thing with six answers: refuse before the name, then save the answer and the progress in one port call. Six copies of it would be six copies of one rule. So they share `SaveStep`, whose input is the step's answer, and each of the other eight routes has its own use case (S7).

**R5. The kernel reads an amount without its currency.** Steps 4 and 5 send an amount and its currency as separate fields, and a 422 names every field that breaks a rule at once. `Money::parse` reads the two together (`crates/kernel/src/money.rs:38-44`), and the check of the wire form is private (`:108`). So the kernel gains `Money::parse_amount(&str) -> Result<Decimal, KernelError>`, which reads the wire form and answers the amount at two places, a zero without its sign, as `Money::parse(..).amount()` does; `parse` then calls it. An amount in the wrong form is named even when the currency is missing or not on the list.

**R6. A retired code is tested on a catalog of the tests.** §6 asks each catalog to show that "a retired code reads but is refused on a save" (`:359`). No code of this stage is retired, so no catalog of the product can show it. The rule lives once, in the generic `read` and `choose` of the fixed codes (S3), and its test runs them on a catalog that exists only under `#[cfg(test)]`, with one retired code. Each product catalog's own test holds that every code reads back as itself and one outside it is refused.

**R7. The field rules are tested in the HTTP adapter.** §6 lists "every field rule, 422 with its path" with the `e2e_` tests (`:384`). Each rule needs only the DTO and a use case, so its tests go where identity's are, `crates/adapters/http/src/tests/identity.rs`, through `TestClient` on the module's fakes, with no container. The `e2e_` tests of `barras-api` keep the flow against Postgres, one 422 per route, and a body with `risk` answered 400 with the stored answer unchanged (`:385`), so the real app proves that the rules are wired.

**R8. The table refuses a repeated code too.** §3.15 leaves a repeated code in a list to the domain (`:317`). But `OnboardingStore::read` serves every onboarding screen, and its mapper reads each list through `Picks`, which refuses a repeat: a row the table took with one would answer 503 to its person for good, as a name the table took and `PersonName` refused would have locked its person out of every sign-in. So each CHECK of `financial_profiles` holds the whole rule of its domain type: a list of one dimension, each code at most once, so no NULL element either; and the mapper reads a stored split as stored, whatever the plan (spec `:148`), so the split's CHECK holds the general split rule alone, and every row it takes reads. The domain still refuses a repeat first, naming its index (Task 6).

**R9. A name refuses the characters that break or reorder it.** §3.4 refuses a control character, `char::is_control`, "so no line break" (`:102`). But `is_control` misses the line and paragraph separators, U+2028 and U+2029, which break a line all the same, and the bidirectional embeddings, overrides and isolates, U+202A to U+202E and U+2066 to U+2069, which would show the name, and the text around it, reordered on every other screen that shows it. So `PersonName::parse` refuses those too, as `PersonNameError::ForbiddenCharacter`, the name of the variant that `ControlCharacter` was, and the name's CHECK holds the same rule, so that the table still holds the whole rule its type keeps (R8). The zero-width joiner and non-joiner, U+200D and U+200C, stay: Persian and Indic names and emoji need them.

## Settled points

The points §10 leaves to the plan (`:436-443`), and the others the code needs.

**S1. The kernel's two types**, each in a file of its own beside `currency.rs`, on the model of identity's `EmailAddress` (`crates/modules/identity/src/domain/email_address.rs`): a newtype with a private field, `parse(&str)`, `as_str()`, and an error of its own with no code that names the rule broken, never the input.
- `PersonName::parse` trims, then refuses `PersonNameError::Empty`, `TooLong` (over 50 scalar values) and `ForbiddenCharacter`: a control character, a line or paragraph separator, or a bidirectional control (R9).
- `PhoneNumber::parse` trims nothing and refuses `PhoneNumberError::Form`: anything but `+`, then 7 to 15 ASCII digits, the first not 0.
- Both have a `Debug` that prints `******`, as `EmailAddress` does, so that neither reaches a log through a struct that derives `Debug` (§3.4, `:106`).

**S2. The permissions.** `Permission::SettingsRead` and `SettingsWrite`, with the codes `settings:read` and `settings:write`, join `Permission::ALL` (`crates/kernel/src/access.rs:11-29`), and `Role::Trader` grants them (`crates/kernel/src/auth.rs:26-28`). The migration `grant_settings_permissions` inserts their rows in `barras.permissions` and `barras.role_permissions`, as `migrations/20261214033758_create_permissions.sql` does. `int_permissions` then holds the tables equal to the code, unchanged.

**S3. The fixed codes, in the `settings` domain** (ADR-0042):
- A trait `FixedCode: Copy + 'static` with `const ALL: &'static [Self]`, in display order; `fn code(self) -> &'static str`; and `fn retired(self) -> bool`, which answers `false` for every code of this stage.
- Generic functions over it:
  - `read::<T>(code)` answers any code of the catalog, a retired one included, as a stored answer is read;
  - `choose::<T>(code)` refuses a retired one too, as a save does;
  - `offered::<T>()` lists the codes that are not retired, as `/options` does.
- The errors are `CodeError::Unknown` and `CodeError::Retired`.
- One enum per catalog of §3.6, `Crypto`, `StockInterest`, `Institution`, `InstitutionGroup`, `ExpenseKind`, `BudgetPlan`, `Goal`, `Language` and `Tour`, each with what §3.6 serves beside its codes:
  - `Crypto::ticker()`;
  - `Institution::group()` and `Institution::name()`, `None` for `other`;
  - `BudgetPlan::split()`, `None` for `custom`.
- The currency list is `CURRENCIES`, COP, USD, EUR and VES in that order, with `DEFAULT_DISPLAY_CURRENCY`, USD, and `listed(&str) -> Result<Currency, NotListed>`. Its codes are ISO 4217's, not fixed codes, so it is a list, not a `FixedCode`. The list only chooses: a save and the options take it, while a stored currency reads with the kernel's `Currency::new`, by its shape alone, so one the table lists and the list lacks still reads, as R8 asks of every stored value.

**S4. The answers in the domain.** Each step's answer is a type whose fields are `Option`, `None` where not answered. A value that is there has passed its rules.
- `Picks<T>` is a list of codes without repeats. `Picks::new(Vec<T>)` refuses `Repeated { index }`, the later of the two, so that the key names a position and never a value.
- `Goals` is `Picks<Goal>` of 1 to 4: `GoalsError::Count` or `Repeated { index }`.
- `Income::new(currency, net, gross)` refuses `IncomeError::NetNotPositive` and `GrossBelowNet`.
- `FixedExpenses::new(kinds, currency, total)` refuses `FixedExpensesError::TotalNotPositive`.
- `PlanChoice::new(plan, spending, saving, investing)`, the shares each `Option<u8>`, refuses:
  - `PlanChoiceError::SplitWithFixedPlan(Shares)`, the shares sent;
  - `ShareMissing(Shares)`, those a custom plan lacks;
  - `NotAStep(Shares)`, those not a multiple of 5 from 0 to 60;
  - `NotWhole`, a sum other than 100.
  
  A fixed plan stores its own split, so the database holds the four together (`:314`).
- Each constructor answers its first broken rule. Each error names the fields it concerns, and the DTO turns them into keys (S10).
- `StepAnswer` is one variant per step from 2 to 7, `Preferences`, `Institutions`, `Income`, `FixedExpenses`, `BudgetPlan` and `Goals`. `step()` answers its `Step`, the seven steps numbered 1 to 7.

**S5. The progress is decided by pure functions**, which the Postgres adapter calls inside its transaction and the fakes call too, as `rotation::decide` is (`CLAUDE.md`, Ports and wiring).
- `Progress` is `{ last_step, completed_at }`. Its constructor refuses a step outside 0 to 7, and a completion at step 0, so a row that breaks them reads as unreadable.
- `progress::advance(last_step, step) -> Result<u8, SettingsError>` answers the higher of the two. Before step 1 it refuses every other step with `NameRequired`.
- `progress::complete(progress, now) -> Result<Progress, SettingsError>` keeps a time already recorded and refuses step 0 with `NameRequired`.

**S6. The settings.** `Settings` is `{ display_currency, language, tours_seen, progress }`.
- `Settings::new_person()` is what a read with no row answers.
- `display_currency_in_force()` answers USD while the currency is `None` (§3.7, `:197-198`).
- `tours_seen` keeps the order in which the tours were marked.

**S7. The ports and the use cases.** Each port method is one statement or one transaction. Every write takes `now`, the time its use case read from the kernel's `Clock`, and binds it: a person's first write sets `created_at` and `updated_at` to it, and a later write moves `updated_at` alone. No SQL reads the database's `now()`, as identity's repositories read none.

| Port | Method | What it does |
| --- | --- | --- |
| `OnboardingStore` | `read(user) -> Onboarding` | the progress, the display currency as stored and the answers of steps 2 to 7, in one query |
| | `save_step(user, StepAnswer, now) -> Progress` | one transaction: `SELECT … FOR UPDATE` of the progress, `progress::advance`, the answer's columns, the display currency for step 2, and the progress |
| | `mark_named(user, now) -> Progress` | one transaction: the row, inserted when the person has none, `SELECT … FOR UPDATE`, `progress::advance` with `Step::Name`, the update |
| | `complete(user, now) -> Progress` | one transaction: `SELECT … FOR UPDATE`, `progress::complete`, the update |
| `SettingsStore` | `read(user) -> Settings` | one query; no row answers `Settings::new_person()` |
| | `set_display_currency(user, Option<Currency>, now) -> Settings` | one upsert, `RETURNING` the row |
| | `set_language(user, Option<Language>, now) -> Settings` | the same |
| | `mark_tour_seen(user, Tour, now)` | one upsert that appends the tour unless the list holds it, which then changes nothing, `updated_at` included |
| `AccountDetails` | `set(user, PersonName, Option<PhoneNumber>)` | the bridge to identity's `SetAccountDetails` |

- **The use cases**, one per route but the six steps after the name (R4): `GetOnboarding`, `SaveName`, `SaveStep`, `CompleteOnboarding`, `GetSettings`, `SetDisplayCurrency`, `SetLanguage`, `MarkTourSeen` and `ListOptions`.
- `SaveName` calls `AccountDetails::set`, then `OnboardingStore::mark_named`: two transactions, as §3.4 says (`:98`). When the first fails, it never calls the second.
- Every use case that writes, `SaveName`, `SaveStep`, `CompleteOnboarding`, `SetDisplayCurrency`, `SetLanguage` and `MarkTourSeen`, reads its time from the kernel's `Clock`, once, and hands it to the store.
- `ListOptions` takes no port: it answers the catalogs.

**S8. The errors.** `SettingsError` has two variants:
- `NameRequired`, code `ONBOARDING_NAME_REQUIRED`, kind `Conflict`, so 409;
- `Unavailable(Cause)`, code `SETTINGS_UNAVAILABLE`, kind `Unavailable`, so 503, with its source.

Identity's `SetAccountDetails` answers identity's `Unavailable`, `IDENTITY_UNAVAILABLE`, as every account write does. A user the token names whom the table lacks is `StoreError::NoAccount`, which maps to the same. The bridge turns any identity error into `SETTINGS_UNAVAILABLE` with it as its source, so the settings routes answer the codes of §3.14 alone.

**S9. The repositories, one per port.**
- `SettingsRepository` holds `barras.user_settings`.
- `OnboardingRepository` holds the progress and the display currency in `barras.user_settings` and the answers in `barras.financial_profiles`, since one transaction writes both.
- Each has its row type and a mapper in both directions. A stored code outside its catalog, or a row that breaks a domain rule, reads as `Unreadable { table }` and answers `SETTINGS_UNAVAILABLE`.
- Both take the primary pool. Every read of this stage can follow the person's own write within a second: the app saves a step and then resumes on another phone, or completes and then reads the settings to choose Home. A replica's lag would show them the onboarding again.
- `GET /api/v1/onboarding` reads `FROM (SELECT $1::uuid AS user_id) AS me`, with a `LEFT JOIN` of each table, so one query answers a person with neither row, with one, or with both. Each joined column is marked nullable with sqlx's `"column?"`.

**S10. The DTOs validate by hand.**
- Each body DTO derives `Validate` with its fields `#[garde(skip)]`, and `#[serde(deny_unknown_fields)]`, so `risk` or a misspelt field answers 400 `MALFORMED_REQUEST` (`crates/adapters/http/src/extract/validated_json.rs:49-51`): each body is a flat object, so the refusal is at its root..
- Its `into_input` collects every broken rule into one `FieldErrors`. It runs the domain's constructor only when each field has passed its own rules. This is identity's `field` helper made to collect (`crates/adapters/http/src/identity/dto/mod.rs:48`). A collector in `crates/adapters/http/src/settings/dto/mod.rs` holds it.
- No garde rule holds them: most rules cross fields, such as the gross against the net or the three shares, and one `FieldErrors` must name every field that breaks one at once.
- **The keys:**

  | What breaks | Key |
  | --- | --- |
  | A code outside its catalog, or retired | its field, or `cryptos[i]` for a list item |
  | A code twice in a list | the later one, `cryptos[i]` |
  | A list longer than its catalog, retired codes included | the list alone, `cryptos`, before its items |
  | An amount in the wrong form, or not above 0 | its field |
  | Step 4: the currency or the net missing once any field is answered (R3) | `currency`, `net` |
  | Step 4: the gross under the net | `gross` |
  | Step 5: any of the three missing once any is answered | each one missing |
  | Step 6: a split sent with a fixed plan | each share sent |
  | Step 6: shares sent without a plan | `plan` |
  | Step 6: a share missing from `custom`, or off the steps of 5 | that share |
  | Step 6: a sum other than 100 | the three shares |
  | Step 7: no goal, or more than 4 | `goals`, before its items, so it beats an unknown code and a repeat |
  | Step 1: the name missing or broken, the phone number broken | `name`, `phone` |

- **A list's length is read before its items.** A list longer than its catalog repeats a code or holds one outside it, so it is refused at its own key: one key per item would let a body of 1 MiB, about 200,000 empty strings, answer megabytes. Each list's schema carries `maxItems`, its catalog's length, or `Goals::MAX` for the goals; a test holds each to it.

- **The messages** are `IS_REQUIRED` for a missing field, `IS_NOT_ACCEPTED` for a code outside its catalog or the currency list, and `IS_NOT_VALID` for any other rule (`crates/adapters/http/src/extract/mod.rs:43-51`). Every key names a member sent, or a field missing from the object sent, which `TestClient`'s guard requires.

**S11. The names in `openapi.json`.**
- The answers keep the spec's names: `Onboarding`, `OnboardingProgress`, `Settings` and `Options`.
- Each step has one DTO, used as its `PUT` body and as its part of `Onboarding`, so that the app sends back what it reads: `OnboardingName` (a body alone), `OnboardingPreferences`, `OnboardingInstitutions`, `OnboardingIncome`, `OnboardingFixedExpenses`, `OnboardingBudgetPlan` and `OnboardingGoals`.
- The settings' bodies are `SettingsDisplayCurrency`, `SettingsLanguage` and `SettingsTourSeen`.
- `Options`, field by field:
  - `currencies`, the list in order, and `defaultDisplayCurrency`;
  - `cryptos`, each an `OptionCrypto { code, ticker }`;
  - `stockInterests`, codes;
  - `institutions`, each an `OptionInstitution { code, group, name }`;
  - `expenseKinds`, codes;
  - `budgetPlans`, each an `OptionBudgetPlan { code, spending, saving, investing }`;
  - `goals`, `languages` and `tours`, codes.
  
  A catalog with nothing beside its codes is a list of strings.
- No name is bare where another module could meet it; `openapi.json` holds none of them today.

**S12. The migrations**, in the order R1 gives:
1. `grant_settings_permissions`;
2. `add_name_and_phone_to_users`;
3. `create_currencies`;
4. `create_user_settings`;
5. `create_financial_profiles`.

Each is created by `just db-migrate <name>` in its task, so their timestamps follow that order. Every CHECK carries a comment that says why, in the style of `migrations/20261213141202_create_identity.sql:12-23`. Each list CHECK uses `<@ ARRAY[…]::text[]`.

**S13. The wiring of `barras-api`.**
- `apps/api/src/settings.rs` holds `SettingsPorts`, the ports and the clock, with:
  - `wire(&pools, SetAccountDetails, clock)`;
  - `offline()`, whose ports answer `SETTINGS_UNAVAILABLE`;
  - `use_cases(self)`.
- The same file holds the bridge, `AccountDetailsBridge`, from settings' `AccountDetails` to identity's `SetAccountDetails`.
- `IdentityPorts` gains `set_account_details(&self)`, which builds the use case on a clone of its `accounts` (`apps/api/src/identity.rs:52-68`), before `use_cases(self)` consumes it.
- `Dependencies` gains `settings: SettingsPorts` (`apps/api/src/lib.rs:64-87`):
  - `offline()` takes `SettingsPorts::offline()`;
  - `build_app` adds `.routes(settings_routes(settings.use_cases()))` beside identity's (`:157`);
  - `run` wires it on the same pools and clock as identity (`:222-263`).
- Two literals name each field of `Dependencies`, `offline()`'s (`apps/api/src/lib.rs:95`) and `run`'s (`:263`), and gain the field. Every other site ends in `..Dependencies::offline()` and needs nothing.
- `/options` answers in `offline()` too, since it reads no database.

**S14. The seed** changes `seeds/20261213144851_demo_user.sql`, the one place that writes the demo user.
- Its `INSERT` into `barras.users` gains the name `Demo` and the phone number `+12025550143`, from the numbers 555-0100 to 555-0199 that the North American plan keeps for fiction.
- Its new `INSERT`s into `barras.user_settings` and `barras.financial_profiles` select the user by the seed's own id, `01a26cb3-0000-7000-8000-00000000de30`, never by email, with `ON CONFLICT (user_id) DO NOTHING`. So a person who signed up as `demo@barras.test` before the seeds ran keeps an account with no profile, and every later run changes nothing.
- An `UPDATE` sets the name and the phone number of the seed's id where the name is still null. A local database seeded before BAR-19 holds the demo user without a name, and the users' `INSERT` leaves that row alone: without the `UPDATE`, `just db-seed` would give it a completed onboarding and no name.
- The values:
  - the display currency COP;
  - the cryptos `btc` and `eth`, and the stock interest `interested`;
  - the institutions `bancolombia`, `nequi` and `binance`;
  - the income COP 4500000.00 net and 5200000.00 gross;
  - the fixed expenses `housing`, `utilities` and `transport`, COP 2100000.00;
  - the plan `balanced`;
  - the goals `save_for_goal` and `grow_money`;
  - the language unset, no tour seen;
  - the last step 7, completed at a fixed time.

**S15. The tests that start Postgres** apply every migration, as `int_identity` does, and sign their person up through identity's repository. The `e2e_` tests of `barras-api` sign up through the email-code routes, on a Postgres and a Valkey container and identity's `FakeMailer`, as `apps/api/tests/e2e_identity.rs:120-170` does. `e2e_settings.rs` holds a harness of its own: the identity one serves passkeys and providers that this stage does not need.

## Tasks

The order is §3.16's (`:321-331`), each migration with the code that uses it (R1). Every task's tests are written first, and assert errors by their code.

### Task 1: the kernel's types, currencies and permissions

**Files:**
- `crates/kernel/src/person_name.rs` and `phone_number.rs`, new, exported from `lib.rs` (`:23-28`) (S1).
- `crates/kernel/src/currency.rs`: `EUR` and `VES` beside `COP` (`:13`).
- `crates/kernel/src/money.rs`: `parse_amount` (R5), which `parse` (`:38-44`) then calls.
- `crates/kernel/src/access.rs`: `SettingsRead` and `SettingsWrite` in `Permission` (`:12`), `ALL` (`:20`) and the codes (`:27`).
- `crates/kernel/src/auth.rs`: `Role::Trader` grants them (`:26-28`).
- `migrations/<timestamp>_grant_settings_permissions.sql`, by `just db-migrate grant_settings_permissions` (S2, S12).

**Tests:**
- `PersonName`:
  - 1 and 50 characters pass, 51 is refused;
  - a name of spaces alone is `Empty`;
  - a line break or a tab inside is refused, and so are U+2028, U+2029 and the bidirectional controls, while U+200C and U+200D pass (R9);
  - an emoji counts as its scalar values;
  - `Debug` shows no letter of the name.
- `PhoneNumber`: 7 and 15 digits pass; 6 and 16 digits, a leading 0, no `+`, a space and a dash are refused; `Debug` shows no digit.
- `parse_amount`: the cases of `parse`'s form; `parse` keeps every result it had.
- The permissions' codes and `Role::Trader`'s list, in the kernel's tests (`access.rs:125-133`).
- `crates/adapters/postgres/tests/int_permissions.rs` passes with the migration, and fails without it.

**Commit:** `feat(BAR-19): add the name, the phone number and the settings permissions to the kernel`.

### Task 2: the name and the phone number in identity

**Files:**
- `migrations/<timestamp>_add_name_and_phone_to_users.sql`: `name` and `phone`, `text NULL`, each with its CHECK and comment (§3.15, `:296`). The name's CHECK holds the whole rule of `PersonName`, not its length alone: `read_account` serves every sign-in, so a name the table took and the mapper refused would lock its person out with 503s.
- `crates/modules/identity/src/`:
  - `domain/account.rs` (`:13`) and `domain/sign_in.rs`'s `Me` (`:32`) gain `name: Option<PersonName>` and `phone: Option<PhoneNumber>`;
  - `ports/account_store.rs`: `set_details(user, name, phone)` beside `me` (`:55`);
  - `application/set_account_details.rs`, new: `SetAccountDetails`;
  - `testing.rs`: `FakeDatabase` (`:288`) keeps the two;
  - `lib.rs` exports the use case.
- `crates/adapters/postgres/src/identity/account_repository.rs`:
  - `read_account` (`:320`) selects the two, and its mapper refuses a value that breaks its type as `Unreadable { table: "users" }`;
  - `set_details` is one `UPDATE`, and no row updated is `NoAccount`.
- `apps/api/src/identity.rs`: `Unwired`'s `set_details` (`:272`).
- `crates/adapters/http/src/identity/dto/me.rs`: `name` and `phone`, nullable (`:10-35`).
- The sites that build an `Account` or a `Me` gain the two fields: `crates/modules/identity/src/testing.rs:256` and `:1198`, `crates/adapters/postgres/src/identity/account_repository.rs:378` and `:401-402`, `crates/adapters/http/src/identity/dto/me.rs:69`, `apps/api/src/identity.rs:181` and `crates/adapters/postgres/tests/int_identity.rs:1416`.
- The assertions on the JSON of `Me`: `crates/adapters/http/src/tests/identity.rs:219-231` and `:370-382`.
- `openapi.json`, by `just openapi`; `.sqlx/`, by `just db-prepare`.

**Tests:**
- `SetAccountDetails`, on the fake:
  - the name and the phone number are kept, and `GetMe` answers them;
  - a later call without the phone number clears it;
  - a store that fails answers `IDENTITY_UNAVAILABLE`.
- The mapper: a row with both, with neither, and with a value that breaks its type.
- `int_identity.rs`:
  - `set_details` then `me` answers both;
  - a user the table lacks is `IDENTITY_UNAVAILABLE`;
  - each CHECK refuses a value outside it, a name of 51 characters and a phone number without `+`.
- The HTTP adapter: `GET /api/v1/me` and a sign-in answer `name` and `phone`, `null` for a new person.

**Commit:** `feat(BAR-19): keep a person's name and phone number in identity`.

### Task 3: the settings domain

**Files:**
- `crates/modules/settings/`, by `just new-module settings`. Its `ExampleSource` and `GetExample` stay until Task 4 replaces them: `check-structure` fails a `ports/` or `application/` with no `.rs` file.
- `src/domain/`:
  - `fixed_code.rs` and one file per catalog (S3);
  - `currencies.rs`;
  - `picks.rs`, `income.rs`, `fixed_expenses.rs`, `plan_choice.rs` and `step.rs` (S4);
  - `progress.rs` (S5);
  - `settings.rs` (S6);
  - `errors.rs` (S8).
- `README.md`: the routes, use cases, ports, and the tables the module owns, filled in as Tasks 4 to 9 add them.

**Tests:**
- Each catalog reads back every code as itself, refuses one outside it, and keeps its order.
- Each catalog's codes equal a list written out in its test, never taken from the enum, so a code renamed after the merge fails `just test` (§11, `:447`).
- `read`, `choose` and `offered` on a catalog of the tests with a retired code (R6).
- `Picks`: a repeat names the later index.
- `Goals`: 0 and 5 are refused, 1 and 4 pass.
- `Income`: the net at 0 is refused, the gross below the net is refused, the gross equal to the net passes.
- `PlanChoice`:
  - each fixed plan alone passes and stores its split, and with a split it is refused;
  - a split without a plan cannot be built, since `PlanChoice::new` takes a `BudgetPlan`: Task 7 tests it, keyed to `plan` (S10);
  - `custom` with a share missing, off by 5, or over 60 is refused;
  - `custom` with a sum of 95 is refused, and 60/25/15 passes.
- `advance`:
  - every step after the name before step 1 is `ONBOARDING_NAME_REQUIRED`;
  - a lower step keeps the higher one;
  - the progress never moves back.
- `complete`: at step 0 it is refused; a second call keeps the first time.
- `Settings::new_person()` and `display_currency_in_force()`.
- `every_error` holds each variant's code and kind.

**Commit:** `feat(BAR-19): add the settings module and its domain`.

### Task 4: the settings ports and use cases

**Files:**
- `crates/modules/settings/src/ports/`: `onboarding_store.rs`, `settings_store.rs` and `account_details.rs` (S7).
- `src/application/`: the nine use cases of S7, one file each.
- `ExampleSource` and `GetExample`, removed.
- `src/testing.rs`, behind the `testing` feature: a fake of each port that keeps its state in memory, calls `advance` and `complete` as the adapter will, and can be told to fail.
- `README.md`: the use cases and the ports.

**Tests**, on the fakes:
- `SaveStep`: a save replaces the step's answer; `{}` clears it; before step 1 it answers `ONBOARDING_NAME_REQUIRED` and writes nothing.
- Step 2 with the display currency keeps it; without it, clears it.
- `SaveName`: the account port failing answers `SETTINGS_UNAVAILABLE` and leaves the progress where it was.
- `SaveName`: the progress failing after the name was kept answers `SETTINGS_UNAVAILABLE` with the name kept, and saving the step again moves the progress (§11, `:448`).
- `CompleteOnboarding`: two calls answer the same time.
- `GetSettings` with no row answers the defaults.
- `MarkTourSeen`: a tour marked twice is kept once.
- Each store failing answers `SETTINGS_UNAVAILABLE`.
- `ListOptions`: every catalog, in order, without the retired codes.

**Commit:** `feat(BAR-19): add the onboarding and settings use cases`.

### Task 5: the settings repository and its tables

**Files:**
- `migrations/<timestamp>_create_currencies.sql`: the table, its CHECK and its four rows (§3.15, `:297-300`).
- `migrations/<timestamp>_create_user_settings.sql` (§3.15, `:301-308`).
- `crates/adapters/postgres/src/settings/`: `mod.rs`, `settings_repository.rs` and its row and mapper (S9).
- `crates/adapters/postgres/src/lib.rs` exports the repository; `Cargo.toml` takes `barras-settings`, which joins `[workspace.dependencies]` of the root `Cargo.toml`; then `just hakari`.
- `.sqlx/`, by `just db-prepare`.

**Tests:**
- The mapper: a row with every column null, and with each set, in both directions; a code outside its catalog is unreadable.
- `crates/adapters/postgres/tests/int_settings.rs`, new:
  - `barras.currencies` equals `CURRENCIES`, in order;
  - a read with no row answers the defaults;
  - each setting's write leaves the other one as it was;
  - a tour marked twice is kept once;
  - every code of `Language` and of `Tour` passes its CHECK, and one outside it is refused;
  - a last step outside 0 to 7 is refused, and so is a completion at step 0;
  - deleting the user deletes the row.

**Commit:** `feat(BAR-19): store the settings in postgres`.

### Task 6: the onboarding repository and the financial profile

**Files:**
- `migrations/<timestamp>_create_financial_profiles.sql` (§3.15, `:309-317`).
- `crates/adapters/postgres/src/settings/onboarding_repository.rs`, with its rows and mappers (S9).
- `.sqlx/`, by `just db-prepare`.

**Tests:**
- The mapper: a profile with every column null, and with each step answered, in both directions.
- `int_settings.rs`:
  - each step's write, read back by `read`;
  - `read` answers a person with no row, with settings alone, and with both;
  - the progress stays at its highest after a lower step;
  - two saves at once of different steps both land, and the progress is the higher;
  - `complete` twice keeps the first time;
  - every code of `Crypto`, `StockInterest`, `Institution`, `ExpenseKind`, `BudgetPlan` and `Goal` passes its CHECK, and one outside each is refused (ADR-0042);
  - each other CHECK of the table refuses a row that breaks it: an income without its currency, a gross below the net, a plan without its split, a split off by 5, a fifth goal;
  - deleting the user deletes the profile.

**Commit:** `feat(BAR-19): store the onboarding and the financial profile in postgres`.

### Task 7: the routes in the HTTP adapter

**Files:**
- `crates/adapters/http/src/settings/`: `mod.rs`, `routes.rs` and `dto/`, one file per action, with `dto/mod.rs`'s collector (S10, S11). `lib.rs` declares it (`:169`) and exports `settings_routes`.
- `crates/adapters/http/Cargo.toml`: `barras-settings` in its dependencies, and with `features = ["testing"]` in its dev-dependencies, for the fakes of its tests.
- Each route documents its own codes and statuses: `VALIDATION_FAILED` with a 422 where it takes a body, `ONBOARDING_NAME_REQUIRED` with a 409 on the six steps and the completion, and `SETTINGS_UNAVAILABLE` with a 503 on every route that reads the database (§3.14).

**Tests:**
- `crates/adapters/http/src/tests/settings.rs`, new, on the module's fakes (R7):
  - each key of S10's table, with its message;
  - `risk` and a misspelt field answer 400 `MALFORMED_REQUEST`;
  - `ONBOARDING_NAME_REQUIRED` answers 409, and `SETTINGS_UNAVAILABLE` 503;
  - a 422 on the name or the phone number never holds the value sent (§11, `:451`);
  - `GET /api/v1/options` answers each catalog in order.
- No `openapi.json` change yet: `build_app` serves the routes in Task 8.

**Commit:** `feat(BAR-19): add the onboarding and settings routes to the http adapter`.

### Task 8: the wiring and the e2e tests

**Files:**
- `apps/api/src/settings.rs`, new: `SettingsPorts` and the bridge (S13).
- `apps/api/src/identity.rs`: `IdentityPorts::set_account_details`.
- `apps/api/src/lib.rs`:
  - `Dependencies` gains `settings` (`:64-87`);
  - `offline()` takes the offline ports (`:95`);
  - `build_app` adds the routes (`:157`);
  - `run` wires them (`:222-263`).
- `openapi.json`, by `just openapi`.

**Tests:**
- `apps/api/tests/e2e_settings.rs`, new (S15):
  - the whole flow: sign up, the name, the six steps, the completion; then `GET /api/v1/onboarding`, `/settings` and `/me` answer what was sent;
  - each route answers 401 without a token;
  - one 422 per route, with its key;
  - a body with `risk` answers 400 `MALFORMED_REQUEST`, and the stored answer is unchanged (`:385`);
  - a step before the name answers 409 `ONBOARDING_NAME_REQUIRED`;
  - each setting's write leaves the other one as it was;
  - with Postgres stopped, a route answers 503 `SETTINGS_UNAVAILABLE`;
  - `GET /api/v1/options` answers on `Dependencies::offline()`.
- `metadata_problems`, in `e2e_openapi.rs`, and `just openapi-check` hold.

**Commit:** `feat(BAR-19): serve the onboarding and settings routes`.

### Task 9: the seed and the docs

**Files:**
- `seeds/20261213144851_demo_user.sql` (S14).
- `docs/schema/barras-schema.md` (`:20-22`, `:60-70`) and `docs/glossary.md` came with the spec, and change only where the code differs from them.
- `crates/modules/settings/README.md` and `crates/modules/identity/README.md`.
- `CLAUDE.md`, as §8 says (`:417-420`):
  - the settings permissions beside `account:read` (`:384`);
  - the currencies and the fixed codes among the reference data that a migration or a module's code brings (`:403`);
  - `Dependencies`' `settings` (`:474`);
  - `Me`'s name and phone number, never logged.

**Tests:**
- `crates/adapters/postgres/tests/int_seed.rs`: after the seeds, the demo user has its name, its phone number, its settings and a whole profile, with onboarding completed.
- `int_seed.rs`: a database seeded before BAR-19, whose demo user has no name, gets the name and the phone number from the seeds, and a second run changes nothing.
- `int_identity.rs` (`:352`): a demo user who signed up before the seeds ran keeps an account with no profile.

**Commit:** `feat(BAR-19): give the demo user a completed onboarding`.

### Task 10: the gate

1. `just verify` and `just test-int`, green.
2. `just quality` on the paths of the change: a CRAP score under 10, no pair at 0.8 or above and no surviving mutant are the targets (ADR-0034). What misses a target is fixed, or named in the pull request's description with its reason.
3. A review and a security audit, each on a `git archive` copy of the branch in a scratch folder. Each finding is fixed in a commit of its own, or answered in the description.
4. A check by hand against the local services, with `just db-up`, `just db-reset` and `just dev`:
   - the demo user's onboarding, settings and options by `curl`;
   - a new person's flow, signed up through Mailpit's code;
   - the routes in `openapi.json`, with their codes.
5. The description, by the `pr` skill on the template, checked with `cargo xtask check-pr`. It names R2's difference from the card, and lists every catalog's codes for the owner to review before the merge (ADR-0042).
6. The branch pushed by its clone's own command, through the hooks; the card to `EN PRUEBA`.

## Carried to later cards

| Point | Where it is closed |
| --- | --- |
| The time zone, which the card asked for (R2) | The Capital stage, with the budgets' month (§3.9) |
| The notification preferences, which the card asked for (R2) | P-04, BAR-31 |
| The theme | P-05, BAR-97 |
| The period Home shows | BAR-22, then BAR-97 |
| Editing the name, the phone number and each answer from the Perfil screen, and deleting the account, whose rows the cascade removes | P-01, BAR-28 |
| The amounts in the display currency, and the rates of USD, EUR and VES | H-01 |
| The legal text names the phone number and the financial profile, and why Barras keeps them (§11) | L-01, BAR-60 |
| The app's screens of the onboarding, the settings and the tours, and their words for each code | The app's ticket of stage 2 |
| Mercados shows what is trending, the same for everyone; the favourites are only what the person starred, for quick access, trending or not. The cryptos picked at step 2 stay in the profile and fill no favourite by themselves. While the favourites are empty, the app shows two groups, each asset with its star: the cryptos the person handles, and popular assets, one list for everyone ranked by a measured figure (traded volume at the sources, later the most starred in Barras), never called recommended nor picked by hand (ADR-0022) (owner, 2026-12-16) | T-05, BAR-36, on the instruments of T-02, BAR-33 (§3.6, `:171`) |

## Merge Danger

Each risk, and what holds it.

- **Five migrations, each only adding.** Two rows of permissions, two nullable columns of `barras.users`, and three tables, one with its four rows of currencies. `barras-api migrate` applies them in the deploy, before the new tasks start.
  - *Held by:* the old code reads none of them, so a rollback to the previous commit, which migrates nothing, runs on the new schema. A user from before has a null name and phone, which their CHECKs accept.
- **The contract grows.** Fourteen routes and two codes, `ONBOARDING_NAME_REQUIRED` and `SETTINGS_UNAVAILABLE`, in `openapi.json`. `Me`, which `GET /api/v1/me` and every sign-in answer, gains `name` and `phone`, both nullable.
  - *Held by:* nothing that exists changes shape; `just openapi-check` and `metadata_problems` hold the document, and the e2e tests the answers.
- **The permissions apply at once.** The guard reads a role's permissions from the code (`crates/kernel/src/access.rs:62`), so an access token issued before the deploy reaches the new routes as soon as the new revision serves them. This is wanted: no one waits for a refresh.
  - *Held by:* `int_permissions` keeps the tables equal to the code, and the kernel's tests name the roles that hold each permission.
- **The codes become public.** Every code of §3.6 is part of the contract from the merge on: after it, a code is only retired, never renamed (§11, `:447`).
  - *Held by:* the description lists every catalog's codes, so the owner reviews them before merging (ADR-0042); after the merge, each catalog's test, written out by hand, fails on a renamed code (Task 3), and the `int_` tests keep each CHECK equal to its enum (Tasks 5 and 6).
- **Step 1 makes two writes** (§11, `:448`).
  - *Held by:* a failure of the second answers 503 with the name kept, and saving the step again repairs it (Task 4).
- **The phone number is personal data** (§11, `:451`).
  - *Held by:* its `Debug` prints `******` (Task 1), no error quotes it (Task 7), no log takes a body, and deleting the account deletes it with the row.
- **The seed changes.** The demo user gains a name, a phone number, settings and a whole profile with the onboarding completed.
  - *Held by:* the `UPDATE` of S14 names a demo user seeded before BAR-19, and `int_seed` tests it; a demo user who signed up before the seeds ran keeps their account as it was.
- **No variable and no new crate from outside.** `barras-settings` joins the workspace; `Cargo.lock` gains no crate from crates.io.
