# BAR-23: banks, exchanges and accounts, implementation plan

Date: 2026-12-18. Spec: [BAR-22 spec](../specs/BAR-22-home.md), approved.

The spec says what BAR-23 builds:

- The moves to the kernel, unchanged: `FixedCode`, `Institution`, `InstitutionGroup`, `CURRENCIES`, `listed` and `NotListed`. `DEFAULT_DISPLAY_CURRENCY` stays in settings. There is no table of banks: the app holds the logos (§3.3, `:77-82`; §3.20, `:325`). The card's "catalogs seeded" is out of date (§3.1, `:64`). `BOGOTA` and `bogota_date` moved with BAR-21, so this plan does not repeat them (§3.3, `:83`).
- The module `capital`, which owns `barras.accounts` and reads no other module's table, and the permissions `capital:read` and `capital:write`, which the role `trader` holds, written by a migration. No route names a plan feature (§3.2, `:71-75`).
- Accounts: a name, a kind (`bank`, `exchange`, `broker` or `cash`), an institution unless the kind is `cash`, a currency fixed once created, and a balance of 0 or more that the person sets. At most 50 active accounts. Archiving needs a balance of 0. An archived account is in no list, and changing it answers `ACCOUNT_NOT_FOUND` (§3.4, `:85-96`).
- The bodies of the writes: flat objects that refuse a field they do not name, the amounts read as settings reads them (§3.14, `:247-252`).
- `PathIds`, the HTTP adapter's extractor of the ids in a path: a segment that is not a UUID answers 404 `ROUTE_NOT_FOUND`, and an id of another person answers the module's 404 (§3.15, `:256-257`).
- No user event when capital changes (§3.16, `:261`).
- The four routes of accounts (§3.18, `:279-282`), their error codes (§3.19, `:299-305`) and the table `barras.accounts` (§3.20, `:317-320`, `:324`).
- The demo user's accounts, in COP and in USD (§3.20, `:326`). Its investments, snapshots and rates come with BAR-24 and BAR-25.
- The tests of §6 that touch accounts (`:373`, `:374`, `:382`, `:386`, `:387`, `:390`, `:391`, `:394`, `:395`, `:396`, `:398`, `:400`) and the docs of §8 (`:432-435`).

The ADRs that bind it: ADR-0003 (ports, a module that reads no other's table), ADR-0007 (hand-written SQL, a CHECK with its comment, no `OFFSET`), ADR-0008 (money in `numeric(20,2)`, UUID v7), ADR-0010 (the permissions in a migration), ADR-0028 and ADR-0029 (routes, envelopes, validation), ADR-0039 (a whole step is one port method in one transaction) and ADR-0042 (fixed codes, in the kernel when two modules validate them, guarded by a CHECK).

It adds two migrations, one permission grant and one table, and one crate of ours, `barras-capital`. No variable, and no crate from crates.io.

## How the work runs

- **One pull request**, `feat/BAR-23-capital-accounts`, from `develop` at `c599e37`. It is green alone under `just verify` and `just test-int`. It needs no code of BAR-21, which has no pull request yet; when BAR-21 merges, `develop` comes into this branch by a merge (Carried to later cards).
- **One task at a time, test first.** Each task's tests are written and seen to fail before its code (`ub-mode`). Errors are asserted by `code`, never by message (ADR-0017).
- **Every commit compiles and passes the hooks:** `cargo check --workspace --all-targets` passes after it, and so does `just lint`, which fails on a workspace dependency that no member takes. So `barras-capital` enters `[workspace.dependencies]` in the task whose crate first takes it, the Postgres adapter's, followed by `just hakari`; a query's `.sqlx/` file is committed with it (`just db-prepare`); and every file under `src/domain/` and `src/application/` holds its `#[cfg(test)]` from its first commit (`check-structure`).
- **A new permission enters with its migration**, in one commit: `int_permissions` fails while `Permission::ALL` and `barras.permissions` differ (`crates/adapters/postgres/tests/int_permissions.rs:31`).
- **The table's migration enters with the repository that reads it and the tests that hold it.**
- **Settings does not change behaviour.** Its tests pass unchanged after the moves; a test that moves with its code moves whole (§11, `:473`).
- **Docs move with the code.** Each task names the lines it makes false or adds: `CLAUDE.md`, the new `capital` `README.md`, settings' `README.md` and the kernel's `Cargo.toml`. The schema's `accounts` (`docs/schema/barras-schema.md:94`), the glossary's capital terms and ADR-0042's rule for a catalog two modules validate came with the spec.
- **No new ADR.** ADR-0042 holds the move and the CHECKs; ADR-0039 the whole steps.
- **The card** went to `EN PROCESO` when this plan started, and goes to `EN PRUEBA` when the branch is pushed (ADR-0025).

## Refinements of the spec

**R1. An update's institution is judged against the stored kind, with a code of its own.** The spec makes the institution required unless the kind is `cash`, which takes none (§3.4, `:91`). A create carries its kind, so the boundary judges the pair, and a wrong one is the field `institution` of `VALIDATION_FAILED`: `is required` when a kind other than `cash` has none, `is not valid` when `cash` has one. An update carries no kind (§3.14, `:249`): only the stored account knows it, inside the update's transaction. So the update's decision answers a module error, `INSTITUTION_NOT_ALLOWED`, 422, kind `Validation`, "the institution does not fit the account's kind", which `PUT /api/v1/accounts/{id}` lists among its codes beside the spec's three (`:281`). It cannot be a field of `VALIDATION_FAILED`: a module error of kind `Validation` answers its own code with no `error.fields` (`docs/adr/0029-http-contract-details.md:32`), and no handler turns a module error into fields. It follows the spec's own `MOVEMENT_KIND_NOT_ALLOWED`, a 422 decided against a stored class (`:308`). The rule is one function of the domain, which the create's boundary and the update's decision both call. The code is new public API that the spec's tables lack: the spec stays as approved, this plan records the refinement, and the pull request's description names the code under Merge Danger, since the app needs its own words for it.

**R2. A path's id has one spelling.** `PathIds` reads a segment as an id only in the form every id prints: a UUID in lower case with its hyphens. The kernel's `parse_canonical` already holds that rule for every id's `parse` (`crates/kernel/src/id.rs:62-72`), so `PathIds` calls it: the kernel exports it as `parse_uuid`, besides the path `define_id!` reaches it by (`crates/kernel/src/lib.rs:35-40`). Any other spelling, upper case, braces or no hyphens, answers 404 `ROUTE_NOT_FOUND` as a segment that is no UUID does (§3.15, `:256`). The app sends back the ids the server gave it, so it never meets the refusal.

**R3. An account's name follows `PersonName`'s rule, at 64 characters.** "1 to 64 characters after trimming … as `PersonName`'s does" (§3.4, `:89`) is read as `PersonName`'s whole rule: trimmed, 1 to 64 characters counted as Unicode scalar values, no control character, line or paragraph separator, or bidirectional control (`crates/kernel/src/person_name.rs:29-36`). The kernel keeps that rule once, as a function both names call, so `PersonName` changes no behaviour and its tests pass unchanged. The table's CHECK on `name` is the CHECK of `barras.users.name` at 64 (`migrations/20261216221810_add_name_and_phone_to_users.sql:7-21`), so a write that skips the domain cannot store a name no read could take back.

## Settled points

**S1. The catalogs in the kernel.** They move unchanged, with their tests (§3.3, `:79-82`):

- `crates/kernel/src/fixed_code.rs`, a public module: `FixedCode`, `CodeError`, `read`, `choose` and `offered`, from `crates/modules/settings/src/domain/fixed_code.rs`. The check every catalog's test calls, `assert_catalog`, with `is_a_code`, sits under `#[cfg(any(test, feature = "testing"))]`, in a module not named `tests`, as `FixedClock` sits (`crates/kernel/src/clock.rs:5-6`, `:24`); the tests of the trait itself, on their `Fruit`, stay under `#[cfg(test)]`.
- `crates/kernel/src/currencies.rs`, a public module: `CURRENCIES`, `NotListed` and `listed`, with the three tests of the list (`crates/modules/settings/src/domain/currencies.rs:31`, `:37`, `:44`).
- `Institution` and `InstitutionGroup`, from `institution.rs` and `institution_group.rs`, exported at the kernel's root.
- Settings keeps `DEFAULT_DISPLAY_CURRENCY` and its test (`currencies.rs:11`, `:52`), and no copy or re-export of what moved: every `use` names the kernel, so a reader finds one home. The catalogs of settings' own lists take `assert_catalog` from the kernel's `testing` feature, which settings' dev-dependency turns on already.
- The kernel's `Cargo.toml` comment on `testing` names the catalog check beside `FixedClock` and `FixedTokens`.

**S2. Capital's domain**, in `crates/modules/capital/src/domain/`:

- `account.rs`: `AccountId`, by `define_id!`; `Account`, its id, name, kind, institution (`None` for `cash`), currency, balance, and the times it was created and last changed.
- `account_kind.rs`: `AccountKind`, a `FixedCode` of `bank`, `exchange`, `broker` and `cash`, and `fits(institution: Option<Institution>) -> bool`, the rule of R1. All four count in Home's class `bank` (§3.4, `:87`); `AssetClass` comes with investments (`:100`), so BAR-23 records no class.
- `account_name.rs`: `AccountName`, 1 to 64 characters by R3, its `Debug` `******` (§3.4, `:89`).
- `balance.rs`: `Balance`, a `Money` amount of 0 or more at two places, which fits `numeric(20,2)`, built by a constructor that returns `Result` (§3.4, `:93`). Its `Debug` shows `******`, as settings' `Income` does (added at the security audit).
- `limits.rs`: `ACCOUNT_LIMIT = 50` and `may_add(active: usize) -> Result<(), CapitalError>`; `may_archive(balance)`, which refuses a balance other than 0 with `ACCOUNT_NOT_EMPTY` (§3.4, `:95-96`).
- `errors.rs`: `CapitalError`, with `Unavailable(#[source] Cause)` as settings has it (`crates/modules/settings/src/domain/errors.rs:9`, `:20-21`):

| Code | Kind | Status |
| --- | --- | --- |
| `CAPITAL_UNAVAILABLE` | Unavailable | 503 |
| `ACCOUNT_NOT_FOUND` | NotFound | 404 |
| `ACCOUNT_LIMIT_REACHED` | Conflict | 409 |
| `ACCOUNT_NOT_EMPTY` | Conflict | 409 |
| `INSTITUTION_NOT_ALLOWED` | Validation | 422 (R1) |

**S3. One port, whole steps.** `AccountStore`, in `src/ports/account_store.rs`, has one method per step, each one transaction in the Postgres adapter, whose decision is a pure function of the domain that the adapter calls inside the transaction and the fake calls too (ADR-0039):

- `list(user)`: the active accounts, oldest first, then by id.
- `create(user, new, at)`: holds the person's lock, counts the active accounts, decides with `may_add`, inserts.
- `update(user, id, change, at)`: reads the active account of that person `FOR UPDATE`, decides with `AccountKind::fits` on the stored kind, writes the name, the institution and the balance.
- `archive(user, id, at)`: reads it the same way, decides with `may_archive`, sets `archived_at`.

An account of another person, or archived, is `ACCOUNT_NOT_FOUND` (§3.15, `:257`): every query names the person's id. `CreateAccount` makes the id with `AccountId::generate()`, a UUID v7 (`crates/kernel/src/id.rs:27-29`; §3.20, `:317`). The use cases are `ListAccounts`, `CreateAccount`, `UpdateAccount` and `ArchiveAccount`, one `execute` each. The module's `testing` feature holds a fake store, its outage switch, and the use cases built on it, as settings' does (`crates/modules/settings/src/testing.rs:41`, `:127`, `:286`).

**S4. The limit holds under concurrent creates** (§10, `:456`). The create's transaction first takes `pg_advisory_xact_lock(int4, int4)`: the first key `0x4143_4354`, `ACCT` in ASCII, so it never meets the jobs' `BARR` (`crates/adapters/postgres/src/ingest/locks.rs:16`); the second, the last four bytes of the person's id, which are random in a UUID v7. Two people who share them only wait for each other. The lock ends with the transaction, the wait is bounded by the pool's 5 seconds of `statement_timeout`, and nothing reads identity's table. The count and the insert follow under it, so a 51st create waits and then counts 50.

**S5. `barras.accounts`** (§3.20, `:317`, `:320`, `:324`): `id uuid PRIMARY KEY`; `user_id uuid NOT NULL REFERENCES barras.users (id) ON DELETE CASCADE`; `name text NOT NULL` with the CHECK of R3; `kind text NOT NULL CHECK (kind IN (…))` of the four codes; `institution text NULL CHECK (institution IN (…))` of the fifteen codes of the financial profile's CHECK (`migrations/20261216233547_create_financial_profiles.sql:33-57`); `CHECK ((kind = 'cash') = (institution IS NULL))`; `currency text NOT NULL REFERENCES barras.currencies (code)`; `balance numeric(20,2) NOT NULL CHECK (balance >= 0)`; `archived_at`, `created_at` and `updated_at`, `timestamptz`, written from the use case's clock, never `now()`. A partial index on `(user_id, created_at, id) WHERE archived_at IS NULL` serves the list and the count. Each CHECK, the cascade and the index carry the comment that says why, as `barras.user_settings` does (`migrations/20261216230259_create_user_settings.sql:5-13`).

**S6. `PathIds`**, in `crates/adapters/http/src/extract/path_ids.rs`: `pub struct PathIds<const N: usize>(pub [Uuid; N])`, taken as `PathIds([id]): PathIds<1>`. It reads the path's raw segments, never axum's `Path<Uuid>`, whose rejection is not an envelope, and parses each with the kernel's `parse_uuid` (R2). A segment that is not an id answers `ApiError::route_not_found()` (`crates/adapters/http/src/error.rs:106`). A route template with a count other than `N`, or a request no route matched, is a mistake of the app: it answers 500 `INTERNAL_ERROR`, as `SignedIn` on a route that is not signed in does, so that the mistake is logged rather than read as a 404 (changed at review). The handler makes the module's id with `AccountId::from_uuid`. axum's path extractors work without its default features already (`crates/adapters/http/src/tests/support.rs:9`); the exact one is settled when the first test runs. The document gives `{id}` as a string in the UUID format.

**S7. One reader of a body's fields.** Settings' `Refusals` collects a DTO's field errors (`crates/adapters/http/src/settings/dto/mod.rs:50-155`). Its general part moves to `crates/adapters/http/src/refusals.rs`, `pub(crate)`: `refuse`, `read`, `require`, `optional`, `code`, `currency`, `amount`, `items`, `finish` and `into_error`. `picks`, which builds settings' `Picks`, stays in settings as a function on it. Settings' DTOs change their `use` alone, and their tests pass unchanged. Capital's DTOs read through it: the name, the kind, the institution, the currency on the list, and the balance by `Money::parse_amount`, 0 allowed (§3.14, `:248`).

**S8. The shapes of the document** (§10, `:461`). The answers are the spec's `Account` and `Accounts` (§3.18, `:279-282`): `Account { id, name, kind, institution, currency, balance }`, `institution` `null` for `cash` and `balance` a string; `Accounts { accounts: [Account] }`. The bodies are `NewAccount { name, kind, institution, currency, balance }` and `AccountUpdate { name, institution, balance }`, flat, `deny_unknown_fields`, camelCase (§3.14, `:247-249`). No schema of `openapi.json` holds any of these names today. Create answers 201 by `ApiSuccess::created` (`crates/adapters/http/src/envelope.rs:117`), update 200 with the account, archive 200 with `data: null` (§3.14, `:252`). The routes' codes are the spec's, plus `INSTITUTION_NOT_ALLOWED` on the update (R1), and each route that can answer `CAPITAL_UNAVAILABLE` documents its 503 (§3.19, `:311`).

**S9. The wiring.** `apps/api/src/capital.rs` holds `CapitalPorts`: `wire(pools, clock)`, which builds the Postgres adapter's `CapitalAccountRepository` without connecting, and `offline()`, whose store answers `CAPITAL_UNAVAILABLE`, as `SettingsPorts` does (`apps/api/src/settings.rs:29`, `:39`, `:56`, `:130-140`). `Dependencies` gains `capital: CapitalPorts`, in the binary, in `offline()`, in every test that builds it (`apps/api/tests/e2e_settings.rs`, `e2e_health.rs`, `e2e_identity.rs`, `e2e_realtime.rs`) and in the load smoke. The repository is `CapitalAccountRepository`: the Postgres adapter exports identity's `AccountRepository` already (`crates/adapters/postgres/src/lib.rs:37`).

## Tasks

### Task 1: the catalogs in the kernel

**Files:**
- `crates/kernel/src/fixed_code.rs`, `currencies.rs`, `institution.rs`, `institution_group.rs` and `lib.rs`: what S1 moves, with its tests.
- `crates/kernel/Cargo.toml`: the comment on `testing` (S1).
- `crates/modules/settings/src/domain/`: `fixed_code.rs`, `institution.rs` and `institution_group.rs` removed; `currencies.rs` keeps `DEFAULT_DISPLAY_CURRENCY`; `mod.rs`; each `use` of what moved, in the domain (`budget_plan.rs:4`, `:57`, `goal.rs:3`, `:35`, `tour.rs:3`, `:41`, `stock_interest.rs:3`, `:28`, `language.rs:3`, `:26`, `expense_kind.rs:4`, `:58`, `crypto.rs:3`, `:56`, `onboarding.rs:6`, `step.rs:9`, `picks.rs:74`) and in the use cases (`application/list_options.rs:8-12`, `:56`, `save_step.rs:50`).
- The adapters' `use`s: `crates/adapters/postgres/src/settings/onboarding_repository.rs:14`, `:601`, `settings_repository.rs:9`, `tests/int_settings.rs:18-24`, `tests/int_seed.rs:28`; `crates/adapters/http/src/settings/dto/budget_plan.rs:4`, `preferences.rs:4`, `options.rs:6-7`, `mod.rs:39`, `institutions.rs:3`, `settings.rs:3`, and `src/tests/settings.rs:12-13`.
- `crates/modules/settings/README.md:92-98`, `:134`: the catalogs and the list are the kernel's, which settings validates. `CLAUDE.md:130-131`: the kernel's line of the layout names the fixed codes, the institutions and the list of currencies. `CLAUDE.md:404` and `docs/schema/barras-schema.md:70`: "the kernel's `CURRENCIES`".

**Tests:**
- The moved tests pass in the kernel: the trait's, each catalog's by `assert_catalog`, and the list's.
- Settings' tests pass unchanged, and `int_settings` and `int_seed` with them (§11, `:473`).

**Commit:** `refactor(BAR-23): move the fixed codes and the currencies to the kernel`.

### Task 2: one reader of a body's fields

**Files:**
- `crates/adapters/http/src/refusals.rs`: the general part of `Refusals` (S7), with the tests of what it holds (`crates/adapters/http/src/settings/dto/mod.rs:168` on).
- `crates/adapters/http/src/settings/dto/mod.rs`: `picks`, `codes` and `currency_code` stay, with their tests; the DTOs change their `use` alone.
- `crates/adapters/http/src/lib.rs`: the module.

**Tests:** the moved tests pass in their new home, and every settings route's test passes unchanged.

**Commit:** `refactor(BAR-23): share the reader of a body's fields`.

### Task 3: the permissions of capital

**Files:**
- `crates/kernel/src/access.rs`: `Permission::CapitalRead`, `capital:read`, and `Permission::CapitalWrite`, `capital:write`, in the enum, `ALL` and `code()` (`:12-40`).
- `crates/kernel/src/auth.rs`: `Role::Trader` grants both (`:26-35`).
- `migrations/<timestamp>_grant_capital_permissions.sql`: their rows, as SQL literals, as settings' were written (`migrations/20261216221029_grant_settings_permissions.sql`).
- `CLAUDE.md:385`: the permissions paragraph names `capital:read` and `capital:write`, which capital's routes need and `trader` holds.

**Tests:**
- The kernel's tests of the codes and of the role list the two (`access.rs:138`, `:150`; `auth.rs:375`).
- `int_permissions` passes with the migration (`crates/adapters/postgres/tests/int_permissions.rs:31`).

**Commit:** `feat(BAR-23): add the permissions capital:read and capital:write`.

### Task 4: the capital module

**Files:**
- `crates/modules/capital/`, written by `just new-module capital`, whose example port and use case go. `Cargo.toml` adds `rust_decimal` and `time` to the template's dependencies (`crates/xtask/templates/module/Cargo.toml.tmpl`), and `barras-kernel` with `testing` to its dev-dependencies; its own `testing` feature turns on the kernel's.
- `src/domain/`: S2. `src/ports/account_store.rs`: S3. `src/application/`: `list_accounts.rs`, `create_account.rs`, `update_account.rs` and `archive_account.rs`. `src/testing.rs`: the fake store and its outage (S3).
- `crates/kernel/src/written_name.rs`: the rule of R3, `written_name(text, max_length) -> Result<&str, WrittenNameError>`, whose error names the rule broken: empty, too long, or a forbidden character. `PersonName::parse` calls it with 50 and answers its own errors and messages, as today (`crates/kernel/src/person_name.rs:8-52`).
- `crates/modules/capital/README.md`: the routes, the use cases, the port, the table it owns and that it reads no other.

**Tests:**
- `AccountKind`'s catalog by `assert_catalog`, and `fits`: `cash` with no institution, every other kind with one; the rest refused (§6, `:373-374`).
- `AccountName`: 64 characters kept, 65 refused, the text trimmed, a control character, a separator and a bidirectional control refused, `Debug` `******`. `PersonName`'s tests pass unchanged.
- `Balance`: 0 and `0.01` kept, a negative amount, a third decimal and a 19th integer digit refused.
- `may_add` at 49 and 50; `may_archive` at 0 and at `0.01`.
- Each use case on the fake store: the list holds the person's active accounts alone, oldest first; the 51st create answers `ACCOUNT_LIMIT_REACHED`; an update or an archive of another person's account, an archived one or no account answers `ACCOUNT_NOT_FOUND`; an update that gives `cash` an institution, or takes a bank's away, answers `INSTITUTION_NOT_ALLOWED`; an archive with a balance answers `ACCOUNT_NOT_EMPTY` (§6, `:382`).
- Every use case answers `CAPITAL_UNAVAILABLE` while the store is down (§6, `:386`), and every variant has its code and kind.

**Commit:** `feat(BAR-23): add the capital module and its accounts`.

### Task 5: the accounts in Postgres

**Files:**
- `migrations/<timestamp>_create_accounts.sql`: S5.
- `crates/adapters/postgres/src/capital/mod.rs`: the store's failures, each `CAPITAL_UNAVAILABLE`, as settings' are (`crates/adapters/postgres/src/settings/mod.rs:23-51`). `account_repository.rs`: `CapitalAccountRepository`, the four steps of S3 with the lock of S4, on the primary pool, and its mapper in both directions. `lib.rs`: its export, beside settings' (`:46`).
- The root `Cargo.toml`: `barras-capital` in `[workspace.dependencies]`; the adapter takes it, and its `testing` feature for the tests. `just hakari`.
- `.sqlx/`: `just db-prepare`.
- `crates/adapters/postgres/tests/int_capital.rs`.

**Tests:**
- The mapper round-trips every kind, an account with an institution and one without (§6, `:387`). A row the domain refuses reads as `CAPITAL_UNAVAILABLE`, naming no value.
- The four steps against a container: a list, a create, an update, an archive; another person's id and an archived account answer `ACCOUNT_NOT_FOUND`; the update's institution is judged against the stored kind (§6, `:390`).
- With 45 accounts, ten creates at once: exactly five pass, five answer `ACCOUNT_LIMIT_REACHED`, and the person holds 50 (§6, `:390`).
- Each CHECK takes every code and refuses one outside it: the four kinds, the fifteen institutions, `cash` with an institution, a bank without one, a balance of `-0.01`, a name of 65 characters, one with a control character and one that starts with a space; an unknown currency fails its reference (§6, `:391`).
- Deleting a user deletes their accounts (§6, `:395`).

**Commit:** `feat(BAR-23): store the accounts in postgres`.

### Task 6: the routes of accounts

**Files:**
- `crates/kernel/src/id.rs` and `lib.rs`: `parse_uuid`, the canonical reading of R2, exported (`id.rs:62`).
- `crates/adapters/http/src/extract/path_ids.rs` and `extract/mod.rs`: `PathIds` (S6), exported from `lib.rs` beside `ValidatedJson` (`:189`).
- `crates/adapters/http/src/capital/`: `mod.rs`; `routes.rs`, with `CapitalUseCases`, `capital_routes`, and each route by `ApiRouter::route` with `Access::to(Permission::CapitalRead)` or `Access::to(Permission::CapitalWrite)`, as settings' are (`crates/adapters/http/src/settings/routes.rs:27`, `:53-55`); `dto/`, the shapes of S8 and the reading of their fields through `Refusals` (S7). Handlers take `State`, `SignedIn`, `PathIds` and `ValidatedJson`, and call one use case.
- `crates/adapters/http/Cargo.toml`: `barras-capital`, and its `testing` feature for the tests. `just hakari`.
- `crates/adapters/http/src/tests/capital.rs`: the tests below, on capital's fakes.

**Tests:**
- `PathIds`: a canonical id is read; an id in upper case, one without hyphens and a text that is no id answer 404 `ROUTE_NOT_FOUND`; a route template with another count of ids answers 500 `INTERNAL_ERROR`.
- Each route through `TestClient` (§6, `:398`): the list; a create answers 201 with the account, `institution` `null` for `cash` and `balance` a string; an update 200 with the account; an archive 200 with `data: null`.
- The create's fields: a missing institution for a bank answers `institution` `is required`, one for `cash` `is not valid`; a kind, an institution or a currency outside its list, a balance below 0 or with a third decimal, an empty name or one of 65 characters each answer `VALIDATION_FAILED` at its field; a field the body does not name answers 400 `MALFORMED_REQUEST` (§3.14, `:247`).
- The module's codes at their statuses: `ACCOUNT_NOT_FOUND` 404, `ACCOUNT_LIMIT_REACHED` and `ACCOUNT_NOT_EMPTY` 409, `INSTITUTION_NOT_ALLOWED` 422, `CAPITAL_UNAVAILABLE` 503.
- Every route lists its codes and documents their statuses, as settings' test does (`crates/adapters/http/src/tests/settings.rs`).
- A request to `/api/v1/accounts/<id>` is logged and counted under its template, `/api/v1/accounts/{id}`, never the id: the request log, the metrics and `TestClient`'s guard read axum's `MatchedPath` (`crates/adapters/http/src/middleware/matched_route.rs:14-30`).

**Commit:** `feat(BAR-23): serve the routes of accounts`.

### Task 7: capital in `barras-api`

**Files:**
- `apps/api/src/capital.rs`: `CapitalPorts` (S9). `apps/api/src/lib.rs`: `Dependencies.capital`, in `offline()` and in the binary's wiring, and `capital_routes` among the routes, beside settings' (`:78`, `:106`, `:141`, `:166`, `:240`, `:279`). `apps/api/Cargo.toml`: `barras-capital`.
- Every literal of `Dependencies`: `apps/api/tests/e2e_settings.rs`, `e2e_health.rs`, `e2e_identity.rs`, `e2e_realtime.rs` and `apps/api/examples/load_smoke.rs`.
- `apps/api/tests/e2e_capital.rs`.
- `openapi.json`: `just openapi`.
- `CLAUDE.md`: `capital: CapitalPorts` in the paragraph of `build_app`, with `CapitalPorts::wire` and its offline ports answering `CAPITAL_UNAVAILABLE`; `PathIds` among the rules of the API, with its 404.

**Tests:**
- Against a Postgres container, through the app `build_app` wires: a person creates, lists, updates and archives an account; another person's id answers `ACCOUNT_NOT_FOUND`; the 51st create answers `ACCOUNT_LIMIT_REACHED`.
- The offline app answers `CAPITAL_UNAVAILABLE` 503 on each route.
- `metadata_problems` finds nothing, and `just openapi-check` passes (§6, `:400`).

**Commit:** `feat(BAR-23): wire capital into barras-api`.

### Task 8: the demo user's accounts

**Files:**
- `seeds/<timestamp>_demo_accounts.sql`: the demo user's accounts (§3.20, `:326`): a bank account in COP, an exchange's balance in USD and cash in COP, each with a fixed id, the seeds' fixed time and `ON CONFLICT DO NOTHING`, as the demo user is written (`seeds/20261213144851_demo_user.sql`).
- `crates/adapters/postgres/tests/int_seed.rs`: reads them back through `CapitalAccountRepository`.

**Tests:** `int_seed` finds the three accounts, in their currencies, with their balances (§6, `:396`); a second seed run changes nothing.

**Commit:** `feat(BAR-23): seed the demo user's accounts`.

### Task 9: the gate

- `just verify` and `just test-int` green; `just quality` on the paths of the change, its figures in the pull request's Evidence.
- One review and one security audit of the branch, each on a copy of its tree; what they find is fixed in this branch or carried with a reason.
- A check by hand against the local stack: `just db-deploy`, `just db-seed`, `just dev`, and the four routes as a person signed in by an email code that Mailpit receives.
- The pull request's description by the `pr` skill, checked by `cargo xtask check-pr`; the branch pushed; the card to `EN PRUEBA`.

## Carried to later cards

| What | Why not now | Where |
| --- | --- | --- |
| Indicators' `RATED` and `CROSSED` derived from the kernel's `CURRENCIES` | BAR-21's plan R10 waits for this move | Done here: BAR-21 merged first, `develop` came into this branch by a merge, and the derivation is one commit after it |
| The demo user's investments, movements, snapshots and rates | Their tables come with investments and snapshots (§3.20, `:326`) | BAR-24, BAR-25 |
| The class of an account in the dashboard | `AssetClass` comes with investments (`:100`) | BAR-24, BAR-26 |
| Unarchiving and deleting an account | The Capital stage (§3.4, `:96`) | Capital stage |

## Merge Danger

- **Settings' catalogs move.** A slip changes what settings accepts or stores. *Held by:* the moves are code alone, every settings test passes unchanged, `int_settings` and `int_seed` included (§11, `:473`).
- **Two migrations, both additive.** A permission's rows and a new table; nothing existing changes, and `int_permissions` holds the catalog to its rows. *Held by:* `just db-check` and the `int_` tests.
- **Every `Dependencies` literal changes.** A test or the load smoke that is not updated stops compiling. *Held by:* `cargo check --workspace --all-targets` in every commit; the load smoke is linted by `just lint`.
- **The limit's lock.** A lock held too long would slow a person's creates. *Held by:* it lasts one short transaction, keyed by the person, and the concurrency test.
- **The reader of a body's fields moves.** Every settings body is read through it. *Held by:* the move is code alone, and every settings route's test passes unchanged (S7).
- **`PersonName` calls the shared name rule.** A slip changes which names onboarding accepts. *Held by:* its messages and tests stay as they are, and the CHECK of `barras.users.name` is untouched (R3).
- **A new error code, `INSTITUTION_NOT_ALLOWED`.** The app has no words for it yet. *Held by:* R1, the update's document, and the pull request's description.
- **BAR-21 touches `crates/kernel/src/lib.rs` too.** Whichever merges second meets a conflict there. *Held by:* `develop` comes into this branch by a merge, never a rebase, and the conflict keeps both sides' lines (Carried to later cards).
- **A path id's spelling.** A client that sends an id in upper case gets 404. *Held by:* the app sends back the ids it was given, in the form every id prints (R2).
