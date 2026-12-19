# BAR-24: investments and movements, implementation plan

Date: 2026-12-18. Spec: [BAR-22 spec](../specs/BAR-22-home.md), approved.

The spec says what BAR-24 builds:

- Investments: a name written as an account's, a class (`crypto`, `stocks` or `bank`), a required institution (`other` for a wallet of one's own), a currency fixed once created, and a quantity, a last price and a value that only movements change. At most 50 active investments. Archiving needs a quantity of 0, and an archived investment behaves as an archived account (§3.5, `:98-109`).
- Movements: seven kinds, each for its classes, each carrying a quantity and a unit price, a unit price alone, or an amount; a date never after the request's time (R2) nor before 1900-01-01; a holding never below 0 in date order; the stored quantity, last price and value recomputed on every record and delete, by `holding::replay`, in one transaction under the investment's row lock. A movement is never edited. The list is newest first, the first with a cursor (§3.7, `:124-145`).
- `round_money`, the one rounding of money, in the kernel, and clippy's ban on `Decimal::round_dp` and `Decimal::round` (§3.8, `:151`; §4, `:353`).
- The bodies of the writes (§3.14, `:245-252`), the ids in the path (§3.15, `:254-257`), no user event (§3.16, `:259-261`).
- The seven routes (§3.18, `:283-289`), their codes (§3.19, `:301-309`), the tables `barras.investments` and `barras.investment_movements` (§3.20, `:315-326`), and the demo user's investments with their movements (`:326`).
- The tests of §6 that touch investments, movements and the rounding (`:368-400`, among them `:375`, `:383` and `:396`) and the docs of §8 (`:432-435`).

What §10 leaves to the plan and this plan settles: the bounds of a quantity and a unit price (S3), the limit of 50 under concurrency (S6), the cursor (S8) and the names of the DTOs and schemas (S9) (`:455`, `:456`, `:458`, `:461`). The rest of §10 is the dashboard's SQL, the jobs' times, the snapshots' batch and the load test (`:457`, `:459-460`, `:462`), which belong to BAR-25 and BAR-26.

The ADRs that bind it: ADR-0003 (ports), ADR-0006 (one error enum, stable codes), ADR-0007 (hand-written SQL, a CHECK with its comment, cursor pages, no `OFFSET`), ADR-0008 (money and quantities as decimals, never floats; `numeric(20,2)` and `numeric(38,18)`; UUID v7), ADR-0028 and ADR-0029 (routes, envelopes, validation), ADR-0039 (a whole step is one port method in one transaction, its decision a pure function of the domain) and ADR-0042 (fixed codes guarded by a CHECK).

It adds one migration with two tables, one seed file, and no crate of ours or from crates.io. The HTTP adapter's `time` gains the `parsing` feature, for the movement's date. No variable.

## How the work runs

- **One pull request**, `feat/BAR-24-capital-investments`, from `develop` at `5204e6c`, which holds BAR-23: its code needs BAR-23's module `capital` and `PathIds`. It is green alone under `just verify` and `just test-int`.
- **Citations of BAR-23's code name the file and the symbol**, not the line. Its plan is [`BAR-23-capital-accounts.md`](BAR-23-capital-accounts.md).
- **One task at a time, test first.** Each task's tests are written and seen to fail before its code (`ub-mode`). Errors are asserted by `code`, never by message (ADR-0017).
- **Every commit compiles and passes the hooks:** `cargo check --workspace --all-targets` and `just lint` pass after it; a query's `.sqlx/` file is committed with it (`just db-prepare`); every file under `src/domain/` and `src/application/` holds its `#[cfg(test)]` from its first commit (`check-structure`). A feature change is followed by `just hakari`.
- **The migration enters with the repository that reads it and the tests that hold it.**
- **Docs move with the code.** Each task names the lines it makes false or adds: `CLAUDE.md`, capital's `README.md`, the glossary. The schema's `investments` and `investment_movements` (`docs/schema/barras-schema.md:106-113`) and the glossary's `investment`, `movement` and `price update` came with the spec.
- **No new ADR.** ADR-0008 holds the decimals and the bounds' reason, ADR-0039 the whole steps, ADR-0042 the codes and their CHECKs.
- **The card** went to `EN PROCESO` when this plan started, and goes to `EN PRUEBA` when the branch is pushed (ADR-0025).

## Refinements of the spec

**R1. A movement can take a figure out of range: `HOLDING_OUT_OF_RANGE`.** The bounds of S3 keep every quantity and unit price readable by `rust_decimal`, and every value within `numeric(20,2)`. A movement that is valid alone can still take its investment past them: the holding at some date reaching 10^18, the final quantity needing more than 28 significant digits (10^10 held, then a buy of 10^-18: `10000000000.000000000000000001` has 29), or the value, `quantity × last price`, reaching 10^18. A deletion can too: deleting a sale raises every later holding, and deleting a `price_update` brings back an older, higher price. Refusing is the one safe answer: a stored figure that the mapper cannot read would break every read of the investment (§11, `:470`), and rounding it would break ADR-0008. So the decision answers a module error, `HOLDING_OUT_OF_RANGE`, 409, kind `Conflict`, "the movement would take the investment's figures out of range", and changes nothing. `POST /api/v1/investments/{id}/movements` and `DELETE /api/v1/investments/{id}/movements/{movementId}` list it beside the spec's codes (`:288-289`). It follows BAR-23's `INSTITUTION_NOT_ALLOWED`, a code the spec's table lacked, recorded in its plan; this one the spec names below its table (§3.19, `:311`). The pull request names it under Merge Danger, since the app needs its own words for it. A real person never meets it: 10^18 is past every holding and every price there is.

**R2. The date's bounds, with five minutes for a clock that runs ahead.** The instant is cut to whole microseconds first, Postgres's precision, so that what is recorded is what the list returns and what the cursor names. The use case reads its clock once. An instant after the clock's by at most 5 minutes is recorded as the clock's: a phone whose clock runs ahead can still record "now", and no stored date is ever after its request's time, which the spec asks (§3.7, `:139`) and which BAR-25's days and BAR-26's latest activity count on. One later than that answers 422 `MOVEMENT_DATE_NOT_VALID`. The owner approved a margin of a few minutes on 2026-12-19, and this plan sets it at five: room for a clock no one set by hand, and short enough that no figure depends on it. The instant's Bogotá day, `bogota_date(occurred_at)`, must be 1900-01-01 or later: the spec gives the movement's day as its Bogotá day, so the lower bound counts in the same days. It is all one pure function of the domain, called in the use case before the store, so a refusal spends nothing.

**R3. At most 5,000 movements per investment: `MOVEMENT_LIMIT_REACHED`.** Every record and every deletion reads all of an investment's movements under its lock, and the spec caps investments but not their movements. The owner approved a cap on 2026-12-19, and this plan sets it: at 5,000, a person who records one movement a day, prices included, has thirteen years in one investment; the replay of that many stays well inside a write's 200 ms (ADR-0014), which Task 6 measures. Every kind counts, and deleting one makes room. `limits::may_add_movement` decides it inside `record`'s transaction, on the count of the movements it has just read under the row lock, so two records at once cannot pass it. Past it: 409, kind `Conflict`, "the investment has the most movements it may have", on `POST /api/v1/investments/{id}/movements` alone. It is judged before the replay. At the cap a person cannot record the sale that empties the holding, and so cannot archive the investment, until they delete one movement; a room kept for sales alone would be a second rule for a case no real person meets. Like R1's, it is a code the spec's table lacks, named below it.

## Settled points

**S1. The name is capital's `Name`.** An investment's name follows the account's rule (§3.5, `:102`). BAR-23's `AccountName` (`crates/modules/capital/src/domain/account_name.rs`) becomes `Name`, in `domain/name.rs`, with its tests, by a rename that changes no behaviour; accounts and investments both take it, and so do the DTOs' helper and the table's CHECK, which is the CHECK of `barras.accounts.name`.

**S2. Capital's domain**, in `crates/modules/capital/src/domain/`:

- `asset_class.rs`: `AssetClass`, a `FixedCode` of `crypto`, `stocks` and `bank` (§3.5, `:100`).
- `movement_kind.rs`: `MovementKind`, a `FixedCode` of `buy`, `sell`, `price_update`, `dividend`, `deposit`, `withdrawal` and `interest`; `takes(class)`, the table's Classes column; `shape()`, what the kind carries: `Trade` (a quantity and a unit price), `Price` (a unit price) or `Cash` (an amount) (§3.7, `:128-136`).
- `investment.rs`: `InvestmentId`, by `define_id!`; `Investment`, its id, name, class, institution, currency, quantity, last price (`None` while no movement carries one), value, and the times it was created and last changed; `NewInvestment` and `InvestmentChange`, as `NewAccount` and `AccountChange` are. No rule ties the class to the institution, as none ties an account's kind to its institution's group (§3.4, `:91`).
- `movement.rs`: `MovementId`, by `define_id!`; `Movement`, its id, kind, `occurred_at` and figures; `MovementFigures`, an enum by shape, so a kind cannot carry the wrong figures; `NewMovement`, whose constructor returns `Result` when the figures do not fit the kind.
- `quantity.rs`: `Quantity` and `UnitPrice`, decimals within S3's bounds, built only by constructors that return `Result`, with errors that name the rule and never the input. Their `Debug` shows `******`, as `Balance`'s does: what a person holds is theirs alone.
- `holding.rs`: `replay` and `value`, S4 and S5.
- `movement_key.rs`: `MovementKey`, the cursor of S8.
- `limits.rs` gains `INVESTMENT_LIMIT = 50`, `MOVEMENT_LIMIT = 5_000`, `may_add_investment`, `may_add_movement` and `may_archive_investment`, beside `ACCOUNT_LIMIT`, `may_add` and `may_archive`, which keep their names.
- `errors.rs`: `CapitalError` gains one variant per code:

| Code | Kind | Status |
| --- | --- | --- |
| `INVESTMENT_NOT_FOUND` | not found | 404 |
| `MOVEMENT_NOT_FOUND` | not found | 404 |
| `INVESTMENT_LIMIT_REACHED` | conflict | 409 |
| `INVESTMENT_NOT_EMPTY` | conflict | 409 |
| `MOVEMENT_LIMIT_REACHED` (R3) | conflict | 409 |
| `HOLDING_WOULD_BE_NEGATIVE` | conflict | 409 |
| `HOLDING_OUT_OF_RANGE` (R1) | conflict | 409 |
| `MOVEMENT_KIND_NOT_ALLOWED` | validation | 422 |
| `MOVEMENT_DATE_NOT_VALID` | validation | 422 |

**S3. The bounds of a quantity and a unit price** (§3.7, `:145`; §10, `:455`; §11, `:470`). Each is at most 18 digits before the point and at most 18 after it, as `numeric(38,18)` holds them, and at most 28 significant digits, counted from the first digit that is not 0 to the last: `rust_decimal`'s 96 bits hold every such number exactly, and no more. So `123456789012345678.1234567891` is kept, and `123456789012345678.12345678912` is refused; a test value at either side of the count ends in a digit that is not 0, which the count would drop. A quantity is over 0; a unit price is 0 or more.

- Why not a tighter bound with no digit count, such as 10^10 with 18 decimals: it refuses real holdings, a meme coin's 10^12 tokens worth about a thousand dollars, and caps a bank product at 10^10 pesos.
- The parse judges the string, never `rust_decimal`'s parse alone: `Decimal::from_str` rounds digits past 28 silently, and accepts `+` and `_`. The boundary checks the shape, `^[0-9]{1,18}(\.[0-9]{1,18})?$`, and the 28 digits on the string, drops the fraction's trailing zeros, which would lengthen the mantissa past 96 bits without adding a digit, then parses with `Decimal::from_str_exact`, which fails rather than round. A 19th decimal is refused there, since `numeric(38,18)` would round it on insert and no CHECK could see it.
- The CHECKs of S7 hold the same bounds on every quantity and price column, so that a write that skips the domain cannot store a number no read could take back.
- sqlx's decoder (`TryFrom<&PgNumeric> for Decimal`, sqlx-postgres 0.9.0) builds the `Decimal` by adding the numeric's base-10000 groups with `Decimal`'s own addition, which rounds silently when a sum passes 96 bits. Within these bounds the digits it drops are the zeros that pad a group, so the read is exact; past them it would round, not fail. So the CHECKs, not the decoder, keep a stored figure readable, and Task 6 reads the extremes back through the real columns.
- Amounts, the `Cash` figure, are money: `Money::parse_amount`'s rule, over 0 (§3.14, `:248`).

**S4. `holding::replay`, the decision.** `replay(class, movements) -> Result<Figures, CapitalError>` takes every movement of one investment, the new one included or the deleted one left out, sorts them by `(occurred_at, id)`, and walks them:

- The holding is summed exactly, in an `i128` of units of 10^-18: each quantity is below 10^36 units, and the holding is checked below 10^18 at every step, so no sum overflows. `Decimal`'s own addition would round a sum past 28 digits silently.
- A sale or a withdrawal that takes the holding below 0 at its date answers `HOLDING_WOULD_BE_NEGATIVE`; a holding that reaches 10^18 at any date answers `HOLDING_OUT_OF_RANGE` (R1). The first failure, in date order, wins.
- The last price is that of the latest movement that carries one, latest by `(occurred_at, id)`, never by the time it was recorded: the unit price of a `buy`, `sell` or `price_update`, and 1 for a `deposit`, `withdrawal` or `interest` (§3.7, `:128-136`, `:141`). A `dividend` changes neither. With no such movement the last price is `None`, and the value 0: an investment with no movement, a stock with dividends alone, a bank product whose one deposit was deleted. The quantity is then 0 too, since only a movement that carries a price adds to it.
- The final quantity becomes a `Quantity`, its trailing zeros dropped; more than 28 significant digits answers `HOLDING_OUT_OF_RANGE`.
- The value is `value(quantity, last price)`, S5; at 10^18 or more it answers `HOLDING_OUT_OF_RANGE`.
- The class is the stored one, and a kind it does not take answers `MOVEMENT_KIND_NOT_ALLOWED` before any figure: the decision of a record judges it, inside the transaction, since only the stored investment knows its class.

The Postgres adapter calls `replay` inside the transaction, after the row lock, and the fakes call it too (ADR-0039; §3.7, `:141`).

**S5. The value, exact to the cent, with one rounding.** `quantity × last price` has up to 36 decimals, which `rust_decimal`'s multiplication rounds on its own terms, so it is not used. `value` computes the product exactly in `u128`, truncates it to 8 decimals, and rounds that with the kernel's `round_money`. Truncating at 3 or more decimals and then rounding half away from zero at 2 gives the exact product's rounding, for every product of 0 or more: the midpoint has 3 decimals, so the truncation never crosses it.

- Each factor is split at the point into a whole part and 18 decimals' worth of units, `q = Q1 + Q0·10^-18`, `p = P1 + P0·10^-18`, every part below 10^18. In units of 10^-8: `Q1·P1·10^8 + C div 10^10 + (C mod 10^10 · 10^18 + Q0·P0) div 10^28`, where `C = Q1·P0 + Q0·P1`. The remainder of the cross term joins `Q0·P0` before the division, so no carry is lost.
- `Q1·P1` is checked below 10^18 first, and every step uses checked arithmetic: an overflow is a value past 10^18, `HOLDING_OUT_OF_RANGE`.
- A bank product's price is 1, so its value is its quantity, which holds 2 decimals.

**S6. The limit of 50 under concurrency** (§10, `:456`). As accounts do it (`CapitalAccountRepository::create`): the create's transaction takes a transaction-level advisory lock on the person, counts their active investments, decides with `limits::may_add_investment`, inserts, and commits. Its namespace is `INVS`, `0x494E_5653`, apart from accounts' `ACCT` and the jobs' `BARR`, so that a create of an account never waits on one of an investment. The person's key is the one accounts use, the last four bytes of their id.

**S7. The tables**, in one migration, `create_investments` (§3.20, `:321-326`):

- `barras.investments`: as the spec lists them. `quantity` and `last_price` are `numeric(38,18)`, `value` `numeric(20,2)`. `class` and `institution` are text with a CHECK of their codes, with a comment that says why, as `barras.accounts` has them. `currency` references `barras.currencies`. `user_id` references `barras.users` `ON DELETE CASCADE`. The partial index on `(user_id) WHERE archived_at IS NULL` serves the list and the count of S6.
- `barras.investment_movements`: as the spec lists them. Its key is the pair `(investment_id, user_id)`, which references the investment's `(id, user_id)`, a UNIQUE there, `ON DELETE CASCADE`: so a movement is never of another person than its investment's, and a person's movements go with their investments. A `user_id` that also referenced `barras.users` would add nothing to it but a scan of every movement when a person is deleted, since the index on `user_id` is partial. A CHECK per kind's shape: a `Trade` kind has a quantity and a unit price and no amount, a `price_update` a unit price alone, a `Cash` kind an amount alone. The two indexes of the spec: `(investment_id, occurred_at, id)` for the replay and the page, and `(user_id, occurred_at DESC, id DESC) WHERE kind <> 'price_update'` for BAR-26's latest activity, with a comment on the partial index.
- The bounds of S3 on every quantity and price column: `x < 1e18 AND x * power(10::numeric, min_scale(x)) < 1e28`, the second the digit count of S3 written for Postgres, with a comment that says why. `occurred_at >= '1900-01-01 00:00:00-05'`, and before the year 10000, since 9999 is the last that `OffsetDateTime` holds, which refuses `infinity` too. `value` and `amount` below 10^18, which refuses `NaN`. An archived investment has a quantity of 0.

**S8. The cursor** (§10, `:458`). The page is keyset, newest first, on `(occurred_at, id)` (§3.7, `:144`). The domain's `MovementKey { occurred_at, id }` encodes into the kernel's `Cursor` as `<Unix microseconds in decimal>_<movement id>`, such as `1734480000000000_0193c1e2-…`: every character is in `Cursor`'s set, a date before 1970 takes its `-`, and the `_` parts them without doubt. `MovementKey::decode` refuses any other text, and the query DTO turns that into the field `after` of `VALIDATION_FAILED`, `is not valid`. A cursor that names no movement is still a position: the page starts after it. The query: `limit`, 1 to 50, 20 when absent, and `after`. The page is one statement, which answers `INVESTMENT_NOT_FOUND` when the investment is not the person's active one, and reads one more row than the limit to know whether a next page exists.

**S9. The DTOs and schemas** (§3.14, `:245-252`; §10, `:461`), in `crates/adapters/http/src/capital/dto/`, each flat, camelCase, refusing a field it does not name, read through `Refusals` as BAR-23's are:

- `Investment` and `Investments`, as `Account` and `Accounts`. `quantity` and `lastPrice` (nullable) are decimal strings with their trailing zeros dropped, pattern `^[0-9]{1,18}(\.[0-9]{1,18})?$`; `value` is money, `^[0-9]{1,18}\.[0-9]{2}$`.
- `NewInvestment` `{name, class, institution, currency}` and `InvestmentUpdate` `{name, institution}`.
- `NewMovement` `{kind, occurredAt, quantity, unitPrice, amount}`: the kind decides which of the three it carries (§3.14, `:251`); one it carries that is absent or `null` is its field `is required`, one present that the kind does not carry is its field `is not valid`. `occurredAt` is an RFC 3339 instant with its offset; anything else is `is not valid`.
- `Movement`, `Movements` `{items, next}`, and `MovementRecorded` `{movement, investment}`. The spec writes the page as `Page<Movement>` (`:287`): a concrete `Movements` with the kernel `Page`'s two fields gives the document one plain name, as `Accounts` does for accounts.
- The query `MovementPage` `{limit, after}`, read with `ValidatedQuery`.
- No name meets another module's today; one that does takes `#[schema(as = …)]` (§3.18).

**S10. The port and the use cases.** One port, `InvestmentStore`, beside `AccountStore`: `list`, `create`, `update`, `archive`, `record`, `delete` and `movements`. Each method names the person's id, so a foreign id is a 404 (§3.15, `:257`). Seven use cases, one per route: `ListInvestments`, `CreateInvestment`, `UpdateInvestment`, `ArchiveInvestment`, `RecordMovement`, `DeleteMovement`, `ListMovements`. `RecordMovement` judges R2's date, hands the store the instant R2 gives, never the one sent, and makes the `MovementId`; `record` then, in one transaction, locks the investment `FOR UPDATE` among the person's active ones, reads its movements, asks `may_add_movement` (R3), runs `replay`, inserts the movement, writes the three figures and commits; `delete` does the same, leaving the movement out, and answers `MOVEMENT_NOT_FOUND` when the investment has no such movement. `archive` takes the same row lock before it judges the quantity, so a deposit can never land between the check and the archive. An archived investment answers `INVESTMENT_NOT_FOUND` on every route, the list of its movements included (§3.18).

**S11. The wiring.** `CapitalUseCases` and `CapitalPorts` (`apps/api/src/capital.rs`) gain the store and the seven use cases. `CapitalPorts::wire` builds `CapitalInvestmentRepository` on the pools; `offline()`'s `Unwired` implements `InvestmentStore` too, answering `CAPITAL_UNAVAILABLE`. The struct literals of `CapitalPorts` in the e2e tests and the load smoke follow, as in BAR-23.

## Tasks

### Task 1: capital's `Name`

**Files:**
- `crates/modules/capital/src/domain/account_name.rs` becomes `name.rs`, `AccountName` becomes `Name`, with its tests; `domain/mod.rs`, `account.rs`, the use cases, `src/testing.rs`, the HTTP adapter's capital DTOs and the Postgres adapter's account mapper follow (S1).
- `crates/modules/capital/README.md`: the domain names `Name`.
- The comment of `barras.accounts.name`'s CHECK in BAR-23's migration keeps naming `AccountName::parse`: a merged migration is never edited. The new migration's comment names `Name::parse`.

**Tests:** every test of accounts passes unchanged, the name's tests under their new name.

**Commit:** `refactor(BAR-24): share the account's name rule as capital's Name`.

### Task 2: `round_money`

**Files:**
- `crates/kernel/src/money.rs`: `round_money(value: Decimal) -> Decimal`, `round_dp_with_strategy(2, MidpointAwayFromZero)`, its doc naming §3.8; exported at the kernel's root.
- `clippy.toml`: `rust_decimal::Decimal::round_dp` and `rust_decimal::Decimal::round` under `disallowed-methods`, each with its reason: `round_dp` rounds a tie to the even digit, and `round` is `round_dp(0)`. Indicators' `round_rate` calls `round_dp_with_strategy`, which the ban leaves alone: a rate rounds to its own scale (ADR-0043). At the plan's date no code calls either banned method; the task greps the workspace again before it adds them.
- `CLAUDE.md`: the kernel's line of the layout names `round_money`; Data access gains the rule of one rounding, half away from zero, through `round_money` alone (§8, `:432-435`).

**Tests:** ties away from zero for both signs (`2.345` to `2.35`, `-2.345` to `-2.35`), a value just under a tie, a value already at 2 decimals, a value with 28 decimals. Its equality with Postgres's `round(numeric, 2)` is Task 6's.

**Commit:** `feat(BAR-24): name the one rounding of money in the kernel`.

### Task 3: the investment, the movement and their bounds

**Files:**
- `crates/modules/capital/src/domain/`: `asset_class.rs`, `movement_kind.rs`, `investment.rs`, `movement.rs`, `quantity.rs`, `limits.rs`, `errors.rs` and `mod.rs`, by S2 and S3.
- `crates/modules/capital/README.md`: the domain and the errors.

**Tests:**
- Each catalog by `assert_catalog`; `takes` against every row of §3.7's table; `shape` of each kind.
- `Quantity` and `UnitPrice`: the extremes on both sides of each bound, 18 digits and 19 before the point, 18 decimals and 19, 28 significant digits and 29, each ending in a digit that is not 0, `+`, `_`, a leading point, an empty string; 0 refused as a quantity and taken as a unit price; a decimal from the mapper past a bound refused. `Debug` shows `******`.
- `NewMovement` refuses figures that do not fit its kind. The limit of investments at 49, 50 and 51, and of movements at 4,999 and 5,000; archiving at 0 and above. Each new code's `code` and `kind`.

**Commit:** `feat(BAR-24): add investments and movements to capital's domain`.

### Task 4: `holding::replay`, `value` and the cursor

**Files:**
- `crates/modules/capital/src/domain/holding.rs` (S4, S5) and `movement_key.rs` (S8); the date's rule of R2, a function of the domain that the use case calls.

**Tests:**
- `replay`: each kind of §3.7's table; a sale of exactly what is held; a sale over it; a back-dated sale; the deletion of an earlier buy; two movements at one instant ordered by id; the last price after a deletion; a later-recorded but earlier-dated price that does not become the last price (§6, `:375`). No priced movement: `None` and 0, a bank product's one deposit deleted included. A kind the class does not take. R1's three ways out of range, the 29-digit sum among them.
- `value`: exact ties at the half cent, a product that needs all 36 decimals, the largest product under 10^18 and the smallest at it, a factor of 0, the carry of S5 (a cross term whose remainder and `Q0·P0` together pass 10^28).
- `MovementKey`: a round trip, a date before 1970, every malformed form refused.
- The date: the clock's instant taken as it is; one microsecond after it, and 5 minutes after it, recorded as the clock's; 5 minutes and a microsecond after it refused; the first instant of 1900-01-01 in Bogotá taken, one microsecond before refused; the cut to microseconds.

**Commit:** `feat(BAR-24): replay an investment's movements into its figures`.

### Task 5: the port and the use cases

**Files:**
- `crates/modules/capital/src/ports/investment_store.rs` and the seven use cases of S10 under `src/application/`; `src/testing.rs` gains `FakeInvestmentStore`, which calls `replay`, `may_add_investment`, `may_add_movement` and `may_archive_investment` as the adapter will.
- `crates/modules/capital/README.md`: the use cases and the port.

**Tests:** each use case with the fakes: its answer, each of its codes, and the store down answering `CAPITAL_UNAVAILABLE`. A date refused by R2 reaches no store; one 3 minutes ahead is stored and answered as the clock's. Recording and deleting give the stored quantity, price and value after each (§6, `:383`).

**Commit:** `feat(BAR-24): add the use cases of investments and movements`.

### Task 6: the tables and the repository

**Files:**
- `migrations/<timestamp>_create_investments.sql`, made by `just db-migrate create_investments` (S7).
- `crates/adapters/postgres/src/capital/investment_repository.rs`, `CapitalInvestmentRepository`, with its mappers both ways; `capital/mod.rs`; `.sqlx/` by `just db-prepare`.
- `crates/adapters/postgres/tests/int_capital.rs`, or an `int_investments.rs` beside it.
- `docs/schema/barras-schema.md:106-113`, if a column or index differs from what it says.

**Tests (`int_`):**
- The mappers round trip both ways, every null included: an investment with no last price, a movement of each shape.
- S3's extremes, stored through the real columns and read back equal, each CHECK taking them: 18 whole digits and 10 decimals, 10 whole digits and 18 decimals, `0.000000000000000001`, an 18-digit whole number, each ending in a digit that is not 0 (§3.7, `:145`).
- Two sales of the whole holding at once: one passes, the other answers `HOLDING_WOULD_BE_NEGATIVE`. Creates at once past 50: exactly 50 stand. An archive and a deposit at once: never an archived investment with a quantity.
- An investment seeded with 4,999 movements, by one `INSERT … SELECT` over `generate_series`, takes one more and answers `MOVEMENT_LIMIT_REACHED` to the next; a deletion makes room. Two records at once at 4,999: one stands. The time of the record at 4,999 goes in the pull request's evidence (R3).
- Each kind's CHECK refuses a row of the wrong shape; the bounds' CHECKs refuse 10^18 and 29 significant digits; the date's CHECK refuses 1899.
- Deleting the user removes their investments and movements; deleting an investment's row removes its movements.
- `round_money` equals `round(numeric, 2)` on ties of both signs, and `value` equals `round($1 * $2, 2)` at S5's extremes.
- The page: newest first, two movements at one instant in id order across a page's edge, the last page's `next` empty, an archived investment's page `INVESTMENT_NOT_FOUND`, another person's investment too.

**Commit:** `feat(BAR-24): store investments and their movements in Postgres`.

### Task 7: the routes and the wiring

**Files:**
- `crates/adapters/http/src/capital/dto/`: the DTOs of S9, and their helpers in `dto/mod.rs`; `routes.rs`: the seven routes of §3.18 with their codes, R1's and R3's included, each 503 documented; `CapitalUseCases` grows.
- `crates/adapters/http/Cargo.toml`: `time`'s `parsing` feature; `just hakari`.
- `apps/api/src/capital.rs`: S11. The literals of `CapitalPorts` in the tests and the load smoke.
- `crates/adapters/http/src/tests/capital.rs` and `apps/api/tests/e2e_capital.rs`.
- `openapi.json` by `just openapi`. `CLAUDE.md`: the routes of capital and `CapitalPorts` in `Dependencies` (§8, `:432-435`). Capital's `README.md`: the routes. `docs/glossary.md`: `last price`, the unit price of an investment's latest movement that carries one. `docs/backlog/work-plan.md`: the row of BAR-108.

**Tests (e2e):** every route's answer; another person's id answering the module's 404 and a segment that is no UUID `ROUTE_NOT_FOUND`; each field of `VALIDATION_FAILED` (a figure the kind does not carry, one it lacks, a 19th decimal, a 29th digit, an `occurredAt` without its offset, `after` malformed, `limit` 0 and 51); a field the body does not name answering 400 `MALFORMED_REQUEST` (§3.14); each module code (`MOVEMENT_LIMIT_REACHED` through the HTTP adapter's test, on the fake store, and Task 6's, never by 5,000 requests); an archived investment answering `INVESTMENT_NOT_FOUND` on every route; 503 `CAPITAL_UNAVAILABLE` from the offline app; every code each route answers is in its document, as settings' tests check; `metadata_problems`; `just openapi-check`.

**Commit:** `feat(BAR-24): serve the routes of investments and movements`.

### Task 8: the demo user's investments

**Files:**
- `seeds/<timestamp>_demo_investments.sql`: a crypto in USD with buys, a sale and a price update; a stock in COP with buys and a dividend; a CDT in COP with a deposit and interest; each with the stored figures the replay gives (§3.20, `:326`).
- `crates/adapters/postgres/tests/int_seed.rs`.

**Tests:** after `seed`, each seeded investment's stored figures equal `replay` of its movements (§6, `:396`).

**Commit:** `feat(BAR-24): seed the demo user's investments`.

### Task 9: the gate

- `just verify` and `just test-int` green; `just quality` on the changed paths, its figures read against `ub-mode`'s targets.
- One code review and one security audit, on a copy of the branch, their findings fixed or carried.
- The branch pushed; the card to `EN PRUEBA`.

## Carried to later cards

| What | Why not now | Where |
| --- | --- | --- |
| A limit on the rate of a person's writes | Every signed-in route that writes needs it, not capital's alone (BAR-23's audit); the owner approved it on 2026-12-19, with a spec and an ADR of its own | BAR-108 |
| The link to a market instrument, `instrument_id`, and the value at a market quote | Trends (T-02) (§3.5, `:102`; §3.7, `:142`) | T-02 |
| Snapshots, the change over a period, the dashboard | BAR-25, BAR-26 (§3.21) | BAR-25, BAR-26 |
| A user event when capital changes | §3.16, `:259-261` | A later stage |
| Unarchiving and deleting an investment, editing a movement | The Capital stage; a movement is never edited (§3.7, `:143`) | Capital stage |

## Merge Danger

- **The bounds refuse what `numeric(38,18)` would take.** A quantity with 29 significant digits answers 422. *Held by:* S3's reason, ADR-0008, the tests of the extremes; the app needs the same rule before it sends.
- **Two new error codes, `HOLDING_OUT_OF_RANGE` and `MOVEMENT_LIMIT_REACHED`.** The app has no words for them yet. *Held by:* R1, R3, the routes' documents, and the pull request's description.
- **One migration, two tables, additive.** Nothing existing changes. *Held by:* `just db-check` and the `int_` tests; migrations are forward-only.
- **`AccountName` becomes `Name`.** A slip changes which account names are taken. *Held by:* the rename is code alone, and every test of accounts passes unchanged.
- **clippy bans two methods of `rust_decimal`.** A later `round_dp` fails `just lint`. *Held by:* the reason beside each entry, and `round_money` as the one way.
- **Every movement write reads every movement of its investment.** At most 5,000 of them. *Held by:* R3, the index `(investment_id, occurred_at, id)`, and the row lock that scopes it to one investment.
- **A movement's date can come back other than it was sent.** One up to 5 minutes ahead of the server's clock is recorded as the server's time. *Held by:* R2; the answer carries the date that was stored.
- **A back-dated movement shows as recent change** once snapshots exist (§11, `:471`). *Held by:* the spec's own call; BAR-25 records it.
- **Every `CapitalPorts` literal changes.** *Held by:* `cargo check --workspace --all-targets` in every commit; the load smoke is linted by `just lint`.
