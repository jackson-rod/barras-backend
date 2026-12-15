# BAR-17: Authorisation, implementation plan

Date: 2026-12-13. Spec: [BAR-14 spec](../specs/BAR-14-sign-up-and-sign-in.md), approved.

The spec says what BAR-17 builds: §3.7, the BAR-17 sentence of §3.11, the two codes of §3.12, the BAR-17 row of §3.13, the §4 rows marked 17, the BAR-17 lines of §6 and §7. ADR-0039 records the decisions, in its section "Authorisation (BAR-17)". This plan says how: the files, the types, the order, the tests. Where the code made a statement of the spec wrong or incomplete, "Refinements of the spec" says so.

The access token carries the role and the entitlements already: BAR-15 signs `role`, `plan` and `plan_exp` (`crates/adapters/crypto/src/access_tokens.rs:34-38`, `:77-91`) and reads them back into the `Principal` (`:121-124`). So "the entitlements in the token" of the work plan is done, and BAR-17 only reads them.

## How the work runs

- One pull request, `feat/BAR-17-authorisation`, from `develop` at the merge of BAR-15's last pull request. It is green alone under `just verify` and `just test-int`.
- No spike: BAR-17 brings no new technology. It uses axum's `from_fn_with_state` (in use at `crates/adapters/http/src/middleware/mod.rs:66`), sqlx's migrations and the kernel's types.
- One task at a time, test first: each task's tests are written and seen to fail before its code (`ub-mode`). Errors are asserted by `code`, never by message (ADR-0017).
- Every commit compiles: `cargo check --workspace --all-targets` passes after it. A type exists before its first user.
- The pull request fixes every line of `CLAUDE.md`, the glossary, the schema and identity's `README.md` that it makes false; task 4 names each line.
- No new ADR: every decision below fits ADR-0039's "Authorisation (BAR-17)". R2 applies its last bullet.
- The card went to `EN PROCESO` when this plan started, and goes to `EN PRUEBA` when the branch is pushed (ADR-0025).

## Refinements of the spec

R1. **One role.** The design keeps one role, Trader ([design §1](../specs/2026-11-15-barras-foundation-design.md), line 21), and the glossary says so (`docs/glossary.md:38`). The comment on `Role` said "BAR-17 adds the others", which is false: BAR-17 adds no role. Task 1 fixes the comment (`crates/kernel/src/auth.rs:14-15`).

R2. **`Access::signed_in()` goes.** ADR-0039 says BAR-17 replaces it with `account:read` and `account:write`. Once `GET /me` and `POST /me/consent` take those, nothing uses it (`crates/adapters/http/src/identity/routes.rs:84`, `:89`), and keeping it would let a route need a token and no permission. So every access but `public()` names a permission, and "every route declares its access" (§7) holds by type for every route the guard serves. The one way around it, a handler that takes `SignedIn` on a public route, is closed by R10. BAR-95's rows of §3.11 that say "signed in" name a permission when BAR-95 builds them, as §3.7 says each stage does for its routes.

R3. **A feature comes with a permission.** A plan belongs to a signed-in user, so a public route cannot need a feature. `Access` has three constructors and no way to build a public access with a feature: `public()`, `to(permission)` and `to_with_feature(permission, feature)`.

R4. **Where each 403 is proven.**
- Trader grants every permission of the catalog, and no route of stage 1 names a feature. So no request to `barras-api` can be answered `PERMISSION_DENIED` or `PLAN_REQUIRED` today, and §6's "e2e tests of the guard's 403" cannot run against its routes.
- `PLAN_REQUIRED` is proven through the HTTP adapter's app, in process, on a fixture route that names a feature, with a Lite token (`crates/adapters/http/src/tests/`, where the 401s of the guard are proven today).
- `PERMISSION_DENIED` is proven in the kernel: the decision is a pure function over the role's grants, and its test hands it a list that lacks the permission. The guard turns both errors into their answer by one path, which the `PLAN_REQUIRED` test covers.
- A second role would make the 403 reachable through HTTP, but the design excludes it (R1), so this plan adds none.

R5. **The 403 is documented.** `TestClient` fails a test whose answer has a status its operation does not document (`CLAUDE.md`, Contract with the app). So `ApiRouter::route` documents a 403 on each operation of a route with a permission, as it documents the 401 (`crates/adapters/http/src/openapi.rs:48-78`), unless the operation documents its own.

R6. **One time, one order.**
- The guard reads the clock once and judges with that time both the token's expiry and the plan's (`Entitlements::effective_plan`, `crates/kernel/src/entitlements.rs:96`).
- The order is: a refused token answers 401, then a permission the role does not grant answers `PERMISSION_DENIED`, then a feature the plan does not allow answers `PLAN_REQUIRED`.

R7. **The roles table too.** The int test of §6 compares `barras.roles` with `Role`, besides the two new tables: the roles migration writes the roles "by their stable code (`Role::code`)" (`migrations/20261213141202_create_identity.sql:4-10`). Today only the foreign key of `barras.users.role` ties it to the code (`:21`), which proves that `trader` is there when a user is stored (`crates/adapters/postgres/tests/int_identity.rs:190`), not that the table holds no other role. `Role::ALL` becomes public for that (`crates/kernel/src/auth.rs:22`).

R8. **Line numbers.** §3.7 cites `crates/adapters/http/src/router.rs:17-24` for `Access` and `crates/kernel/src/entitlements.rs:32` and `:86` for `Feature` and `allows`. BAR-15 moved them, and BAR-17 moves `Access` again: `Access` is at `router.rs:26`, `Feature` at `entitlements.rs:39`, `allows` at `:103`. The spec is not amended for line numbers.

R9. **The spec's amendments.** Task 4 amends two lines of the spec: §3.11 (line 204) says that a signed-in route of a later stage names a permission (R2), and §6 (line 311) says where the guard's 403s are proven (R4).

R10. **`SignedIn` behind the guard alone.** Added after the review, by the owner's decision. `SignedIn` hands over the principal the guard verified, and nothing else: on a route that is not signed in it answers 500 `INTERNAL_ERROR`, a mistake of the app, without reading the token (`crates/adapters/http/src/auth.rs:92-106`). Before, it verified the token there and checked no permission, so a public handler could get a user whom no permission let in, on a route that documents no 401. No route took it so. Task 6 adds a line to §3.7.

## Settled points

- The permissions are `account:read` and `account:write` (§3.11), named `<resource>:<action>` in lower case.
- `Role::permissions` lists each role's permissions by name, never "all of them": a permission added to the catalog is granted to no role until its stage writes it into the role's list.
- `AccessError` lives in the kernel beside `AuthError` (`crates/kernel/src/auth.rs:57-81`), of kind `Forbidden`, with the codes `PERMISSION_DENIED` and `PLAN_REQUIRED` (§3.12). The HTTP adapter already answers `Forbidden` with 403 (`crates/adapters/http/src/error.rs:263`). Its sentence is fixed and names no permission and no plan.
- A 403 carries no `WWW-Authenticate`: the app reads `error.code`.
- No request reads the database to authorise (ADR-0010). The two tables record the catalog, and no request reads them; the int test keeps them equal to the code.
- The migration writes the rows as SQL literals. A stage that adds a permission adds a migration with its rows, and the int test fails until it does.
- `.sqlx/` does not change: the int test reads the tables with the runtime queries the other int tests use (`crates/adapters/postgres/tests/int_migrate.rs:46`, `int_ingest.rs:102`).
- `x-permission` is `public` for a public route and the permission's code otherwise; `x-plan-feature` is `none` or the feature's code (`crates/adapters/http/src/router.rs:97-105`).
- `SignedIn` hands a handler the principal the guard verified; on a route that is not signed in it answers 500 (R10).
- The identity module's code does not change: its part in BAR-17 (§4, line 258) is its `README.md`.
- The realtime door is not a route of `ApiRouter`: its channels go by the token alone (ADR-0033), and BAR-17 does not change it.

## Tasks

### Task 1: the catalog and the decision, in the kernel

**Files:**
- `crates/kernel/src/access.rs`, new:
  - `Permission { AccountRead, AccountWrite }`, with `pub const ALL` and `code()`.
  - `AccessError { PermissionDenied, PlanRequired }`, which implements `AppError` as `AuthError` does (`crates/kernel/src/auth.rs:70-81`).
  - `pub fn authorize(principal, permission, feature: Option<Feature>, now) -> Result<(), AccessError>`. It calls a private pure function that takes the granted permissions as a list, so that a test can hand it one that lacks the permission (R4).
- `crates/kernel/src/auth.rs`:
  - the comment on `Role` (`:14-15`, R1);
  - `Role::ALL` public (`:22`, R7);
  - `Role::permissions(self) -> &'static [Permission]`, with Trader's two permissions named.
- `crates/kernel/src/lib.rs:6-28`: the module and its exports.

**Tests:**
- Each code is `<resource>:<action>` and unique.
- `Permission::ALL` and `Role::ALL` are listed by hand. A match with no wildcard forces a code for every variant, and the tests compare each `ALL` with a literal list; a variant left out of both is caught only by `int_permissions`, when a role grants it.
- Trader grants `account:read` and `account:write`.
- `authorize` allows:
  - a granted permission with no feature;
  - a Pro plan with a feature.
- `authorize` answers `PLAN_REQUIRED`:
  - to a Lite plan with a feature;
  - to a Pro plan that expired at `now`.
- The pure function answers `PERMISSION_DENIED` on an empty list, before it looks at the feature.
- Each `AccessError` has its code and the kind `Forbidden`.

**Commit:** `feat(BAR-17): add the permission catalog to the kernel`.

### Task 2: the guard of each route, in the HTTP adapter

**Files:**
- `crates/adapters/http/src/router.rs`:
  - `Access` at `:21-106` holds an `Option<Permission>`. It has the constructors of R3, loses `signed_in()` (R2), and its doc comment no longer says the guard checks the token alone. `error_codes` adds `PERMISSION_DENIED` for a permission and `PLAN_REQUIRED` for a feature.
  - `guarded` at `:131-145` documents the 403 (R5), and gives the guard the route's `Access` through `from_fn_with_state` (`:143`), in place of `from_fn(auth::guard)`. It is the same value that writes `x-permission`, so the guard checks the permission the document states by construction: with one role, no test could tell another permission from it.
- `crates/adapters/http/src/openapi.rs:48-78`: the 403's document, beside `document_refused_token`.
- `crates/adapters/http/src/auth.rs`:
  - `Authenticator` at `:19-42` reads the clock once, verifies the token, then calls the kernel's `authorize` (R6).
  - `guard` at `:78-90` answers the refusal of either.
- `crates/adapters/http/src/identity/routes.rs:84`, `:89`: `Access::to(Permission::AccountRead)` and `Access::to(Permission::AccountWrite)`.
- The tests that built `Access::signed_in()` or expected `signed_in`, now on the constructors of R3:
  - `router.rs:547-586`, `:690-698`;
  - `openapi.rs:505`;
  - `crates/adapters/http/src/tests/signed_in.rs:175-200`, `:570`.
- `openapi.json`, through `just openapi`.

**Tests:**
- `router.rs`:
  - `to` writes the permission's code and adds `PERMISSION_DENIED`, beside the two 401 codes;
  - `to_with_feature` also writes the feature's code and adds `PLAN_REQUIRED`;
  - a 403 is documented unless the operation documents its own;
  - a public route is unchanged.
- `crates/adapters/http/src/tests/signed_in.rs`, on fixture routes:
  - a Lite token on a route with a feature gets 403 `PLAN_REQUIRED`, its body unread and its handler not run;
  - a Pro token gets 200;
  - a Pro plan that expired at the clock's time gets `PLAN_REQUIRED`;
  - no token gets 401 before any 403 (R6).
  - `TestClient`'s guards pass on each, so the status and the codes are documented.
- `crates/adapters/http/src/tests/identity.rs`: `GET /me` and `POST /me/consent` still answer 200 to a Trader's token.
- `apps/api/tests/e2e_identity.rs:170` and `:277` keep passing: through the real app and its guard, a Trader's token reaches `GET /me` and `POST /me/consent`, so the role grants `account:read` and `account:write`.

**Commit:** `feat(BAR-17): guard each route's permission and plan feature`.

### Task 3: the catalog's tables, in Postgres

**Files:**
- A migration from `just db-migrate create_permissions`:
  - `barras.permissions (name text PRIMARY KEY)`;
  - `barras.role_permissions (role text REFERENCES barras.roles (name), permission text REFERENCES barras.permissions (name), PRIMARY KEY (role, permission))`;
  - the rows of task 1;
  - a comment that cites ADR-0030.
- `crates/adapters/postgres/tests/int_permissions.rs`, new.
- The lists of tables, which gain the two tables:
  - `crates/adapters/postgres/tests/int_reset.rs:53-81`, from 9 to 11 and from 10 to 12;
  - `apps/api/tests/e2e_database_commands.rs:240-246`.

**Tests:**
- `int_permissions`, after every migration, checks three things and names any difference:
  - `barras.permissions` holds the codes of `Permission::ALL`;
  - `barras.role_permissions` holds each role's `permissions()`;
  - `barras.roles` holds the codes of `Role::ALL` (R7).
- `just db-check` proves that the migration applies to an empty database.

**Commit:** `feat(BAR-17): write the permission catalog to postgres`.

### Task 4: the docs

**Files:**
- `CLAUDE.md`:
  - `:131`, the kernel's line of the layout, which gains the permission catalog;
  - the codes of the HTTP adapter (`:313-332`) gain `PERMISSION_DENIED` and `PLAN_REQUIRED` at 403, which the sentence at `:313` lists beside `UNAUTHENTICATED` as codes outside the common nine;
  - `:335`, the constructors of `Access`;
  - `:336`, the 403 codes and their document;
  - `:373`, a 403 carries no `WWW-Authenticate`;
  - `:374`, the guard's 403 after its 401;
  - `:379`, the kernel's `Permission`, `Role::permissions`, the migration and the int test.
- `crates/modules/identity/README.md`:
  - `:6`, which said the permissions come in BAR-17;
  - `:10-16`, the guard's 403;
  - the table at `:18-26`, which gives each route its permission and adds `PERMISSION_DENIED` to `/me`'s codes;
  - `:77-86`, the two tables.
- `docs/glossary.md`:
  - `:33`, a permission is the kernel's `Permission`, `<resource>:<action>`;
  - `:38`, a role grants what `Role::permissions` lists;
  - `:91`, the bearer guard's 403;
  - `:124`, a signed-in route, with no `Access::signed_in()`.
- `docs/schema/barras-schema.md:44-50`: the columns of both tables.
- `docs/specs/BAR-14-sign-up-and-sign-in.md:204` and `:311`: the amendments of R9.

**Commit:** `docs(BAR-17): describe the permission catalog and the guard`.

### Task 5: the gate

The gate of BAR-15's task 25:
1. `just verify` and `just test-int` pass.
2. `just quality` runs on the paths of the change.
3. One code review and one security audit run, on a `git archive` copy.
4. A check by hand:
   - `just db-deploy` writes the two tables, which `psql` shows;
   - `GET /api/v1/me` answers 200 to a fresh token;
   - `openapi.json` shows `account:read`.
5. The `pr` skill writes the description, and `cargo xtask check-pr` passes on it.
6. Then the branch is pushed and the card moves to `EN PRUEBA`.

### Task 6: `SignedIn` behind the guard alone (R10)

**Files:**
- `crates/adapters/http/src/auth.rs:92-106`: `SignedIn` without the guard's principal answers `ApiError::internal`, and the module's and `Authenticator`'s doc comments no longer say it verifies a token.
- `crates/adapters/http/src/app.rs`: the doc comment of `authentication` and the comment on the authenticator's layer.
- `crates/adapters/http/src/tests/signed_in.rs`: the public fixture route `whoami`, and its test.
- `CLAUDE.md:374`, `docs/specs/BAR-14-sign-up-and-sign-in.md` §3.7, and this plan.

**Tests:**
- `whoami`, a public route whose handler takes `SignedIn`, answers 500 `INTERNAL_ERROR` with an accepted token and without one, and the verifier is never asked. The test failed on the code of task 2, which answered 200.
- The other tests of the guard keep passing.

**Commit:** `fix(BAR-17): answer 500 when a handler takes SignedIn off a signed-in route`.

The gate: `just verify`, through the pre-push hook; then the card moves back to `EN PRUEBA`.

## Carried to later cards

The review left four more points, which no route of this ticket meets. Each is a comment on the card that closes it, and on its stage's spec card:

| Point | Where it is closed |
| --- | --- |
| A Pro plan with no end: a token without `plan_exp` (`crates/adapters/crypto/src/access_tokens.rs:91`) lets the plan's features through for its whole life. Every Pro token carries `plan_exp`, and signing one without it is refused. | S-02, where billing first issues Pro; S-01, its spec |
| The realtime gateway weighs no role or plan: `subscribe` (`crates/adapters/realtime/src/session.rs:375`) calls `authorize` once a channel needs a permission or a plan feature. | T-05; T-01, its spec |
| `PERMISSION_DENIED` is reached by no request to the real app, since Trader grants every permission (R1, R4). The ticket that adds a second role, or a permission Trader lacks, adds the e2e test of its 403. | No card yet; noted on A-04's card |
| `PLAN_REQUIRED` is not in `openapi.json` until a route names a feature. The first route built with `Access::to_with_feature` adds the e2e test of its 403. | S-04, or S-05 or S-06 if one ships first; S-01, its spec |

## Merge Danger

- **The contract changes.** In `openapi.json`, `GET /me` and `POST /me/consent` change their `x-permission` from `signed_in` to `account:read` and `account:write`. Both document a 403 and list `PERMISSION_DENIED`. No app reads them yet: the frontend's work starts at BAR-7.
- **A migration.** It is forward-only and creates two tables with their rows. Staging applies it in `deploy-staging`'s migrate task. No request reads either table.
- **`Access::signed_in()` goes.** A branch that uses it stops compiling. BAR-16 and BAR-95 have not started.
- **Tokens keep working.** The token's claims do not change, so a token signed before the deploy is still accepted after it.
- **`SignedIn` off a signed-in route answers 500.** No route takes it so; a branch that does gets 500 in its tests.
