# BAR-22: Home

Date: 2026-12-17. Status: approved by the owner on 2026-12-17, with every recommendation of §9.

Ticket: BAR-22 (H-02), <https://trello.com/c/eNqGJY7e>. The spec of stage 3 of the [work plan](../backlog/work-plan.md), Home. It governs the contract of BAR-21 (H-01), BAR-23 (H-03), BAR-24 (H-04), BAR-25 (H-05) and BAR-26 (H-06); BAR-27 (H-07), the app's screens, follows it once the stage's designs are ready. Design: [foundation design](2026-11-15-barras-foundation-design.md) §4, §6.9, §6.11, §6.12 and §8; [schema](../schema/barras-schema.md); [BAR-96 spec](BAR-96-onboarding-and-financial-profile.md); ADR-0003, ADR-0007, ADR-0008, ADR-0010, ADR-0013, ADR-0014, ADR-0020, ADR-0042; the owner's wireframe v4, Home, its tour, the + sheet, Capital and Preferencias.

**Call** marks a decision of this spec that the owner did not confirm one by one: approving the spec accepted them.

## 1. Intent

Stage 2 left a person signed in, onboarded, with a display currency and a declared financial profile, and no money recorded anywhere: Barras has no table for an account or an investment (`migrations/`, latest `20261216233547_create_financial_profiles.sql`). The foundation design says Home shows the total capital with a currency switch, its change over 24 hours, 7 days or 30 days, a breakdown by class and by investment, and the latest activity, and that the total is the sum of the account balances and the current value of the investments (design line 90). The change compares the current value with the daily snapshot at the start of the period (design line 107). The work plan builds the backend of accounts, investments and snapshots in this stage, before Capital (`docs/backlog/work-plan.md:90`), and values an investment at the last price the person entered until market prices arrive with Trends (`docs/backlog/work-plan.md:91`).

The kernel's `Money` neither multiplies, divides nor converts (`crates/kernel/src/money.rs:17-19`), and every amount stays in its own currency until H-01 brings the rates (BAR-96 spec §3.8). So this stage settles how money is valued, converted and rounded before any figure reaches Home.

This spec settles:

- what an account and an investment are, their classes and their fixed codes;
- the movements of an investment, and how its quantity, price and value follow from them;
- where the rates come from, which rate is in force on a day, and how an amount is converted and rounded;
- the daily snapshots, and what the change over a period means;
- `GET /api/v1/dashboard`, its payload and its budget;
- the routes, their permissions and their error codes;
- what the greeting and the Home tour may say.

After this stage:

- A person records where their money is, accounts with a balance, and what they invest in, investments with their movements.
- Home loads in one request and shows their capital in every currency Barras offers that has a rate, so switching currency does not ask the server again.
- The change over 24 hours, 7 days and 30 days comes from a daily snapshot that `barras-ingest` writes, and every figure on the screen adds up.
- A nightly load test holds the dashboard to its budget, p95 at or under 80 ms and p99 at or under 200 ms (ADR-0014).

## 2. Scope

In scope, by ticket:

- **BAR-21 (H-01).** The `indicators` module's currency part: the table `fx_rates`; the daily jobs that store the TRM and the other pairs; the use case that answers the rates in force on given days (§3.6). A throwaway spike first confirms each source, the bolívar's included (§3.6).
- **BAR-23 (H-03).** The `capital` module, created with `just new-module capital`; the permissions `capital:read` and `capital:write`; the catalog of institutions, the currency list and the Bogotá day moved to the kernel (§3.3); accounts: create, list, update, archive (§3.4); the path extractor of the HTTP adapter (§3.15); the demo user's accounts.
- **BAR-24 (H-04).** Investments by class: create, list, update, archive; their movements: record, list, delete; the stored quantity, price and value (§3.5, §3.7); the demo user's investments.
- **BAR-25 (H-05).** `capital_snapshots` and the daily job in `barras-ingest` that writes them (§3.9); the demo user's snapshots of the last 31 days at least.
- **BAR-26 (H-06).** `GET /api/v1/dashboard`, capital's `ExchangeRates` port and its bridge to `indicators` (§3.6, §3.11); the latest activity; the nightly load test (§3.17).

Out of scope:

- The app's screens, the tour's words and the cache (BAR-27), which wait for the stage's designs.
- Favoritos, the assets a person follows, and custom lists, which are Pro: T-05 (BAR-36) brings them with the instruments.
- Market prices. An investment is valued at the last price its person entered until Trends links it to an instrument (T-02, BAR-33), which adds a nullable `instrument_id` and values it at the latest quote (`docs/backlog/work-plan.md:91`).
- Income and expenses, «gasto» in the wireframe's latest activity, and the categories: C-02 (BAR-44). A buy or a sale moves no account's balance this stage (§3.7, §9 Q6). **Since 2026-12-24** (BAR-114): it does when the person names an account ([BAR-43 spec](BAR-43-capital.md) §9 Q2).
- The month selector of Capital and its other views, Movimientos and Presupuestos: the Capital stage.
- The person choosing the period of Home's change in Menú › Preferencias: BAR-97 stores it (BAR-96 spec §3.12, line 250); this stage answers all three periods (§3.10).
- The published CDT and savings rates of Bancolombia, Davivienda and Nu (design line 105): T-08 with the indicators.
- User events when capital changes, and live updates on Home (§3.16).
- Reading the financial profile to suggest the first accounts: the app may do it from `GET /api/v1/onboarding`; the server creates nothing on its own (§9 Q7).
- Deleting an account or an investment for good, unarchiving, and editing a movement: the Capital stage. A movement recorded by mistake is deleted and recorded again.

## 3. Decisions

### 3.1 The Trello cards against this spec

The cards of BAR-23 to BAR-27 date from the board's first day, 2026-11-15; BAR-21's and BAR-22's were rewritten in December. Where a card and this spec differ, this spec wins, and each difference is named where it is decided:

| Card | It says | This spec | Where |
| --- | --- | --- | --- |
| BAR-21 | the rates in a table, a conversion use case other modules reach through a port | the same: capital declares `ExchangeRates`, which the composition root bridges to indicators; capital converts its own aggregates with the rates it is answered | §3.6 |
| BAR-23 | catalogs seeded: banks and exchanges | no tables: the institutions are BAR-96's fixed codes, moved to the kernel (ADR-0042) | §3.3 |
| BAR-24 | valuation in SQL, quantity times latest price times currency rate | the value is computed once, when a movement is written, and stored; conversion happens in capital's use case, on the rates of the port | §3.7, §3.8 |
| BAR-25 | one snapshot row per user per day, total and per class, in COP; a snapshot on the first read of the day when the job has not run | a row per user, day, class and currency, in the holdings' own currency; no read ever writes | §3.9 |
| BAR-26 | total capital in COP and in the display currency; aggregation in SQL in one round trip | every figure in every offered currency that has a rate; two reads at once, one per module, each one batch | §3.11 |
| BAR-27 | switching currency does not refetch; live updates through realtime | the payload already holds every currency; no user event this stage | §3.11, §3.16 |
| BAR-22 | the change against daily snapshots, global, per class and per investment | per class and in total against the snapshots; per investment, the change of its unit price | §3.10 |

### 3.2 The capital module and its permissions

- BAR-23 creates `crates/modules/capital` with `just new-module capital`, the module the design names for accounts, investments and snapshots (design §6.2; design line 415). It owns `barras.accounts`, `barras.investments`, `barras.investment_movements` and `barras.capital_snapshots`, and reads no other module's table.
- Two permissions join the kernel's catalog (`crates/kernel/src/access.rs:12-21`): `Permission::CapitalRead`, `capital:read`, and `Permission::CapitalWrite`, `capital:write`. `Role::Trader` grants both (`crates/kernel/src/auth.rs:26-33`), and a migration writes their rows as literals, as `20261216221029_grant_settings_permissions.sql` did settings'. `int_permissions` keeps the tables equal to the catalog.
- No route of this stage needs a plan feature: Lite sees all of Home. The month selector and the other months of Capital, which the wireframe marks Pro, come with the Capital stage.

### 3.3 Shared catalogs move to the kernel

- Capital validates institution codes and currencies, and a module never depends on another module (ADR-0003). So BAR-23 moves, unchanged, from settings to the kernel: `trait FixedCode` (`crates/modules/settings/src/domain/fixed_code.rs:8`), `enum Institution` and `InstitutionGroup` (`crates/modules/settings/src/domain/institution.rs:10-25`, `group()` at `:29`, `ALL` at `:70`), and `CURRENCIES`, `listed` and `NotListed` (`crates/modules/settings/src/domain/currencies.rs:8`, `:19`). `DEFAULT_DISPLAY_CURRENCY` stays in settings, its only reader. The precedent is `PersonName`, which BAR-96 put in the kernel because two modules use it (BAR-96 spec §3.4, line 99).
- **A catalog that two modules validate lives in the kernel** (**Call**). ADR-0042 says a catalog is an enum of the module that owns the list (ADR-0042, Decision); this spec adds that line to it, while it is still proposed (§8).
- The institution codes stay BAR-96's: an account or an investment names one, as onboarding's step 3 does (BAR-96 spec §3.6, lines 155-189; line 170 foresaw it). The kernel adds nothing to the list: the banks and exchanges of the BAR-23 card are already in it.
- The app holds each institution's logo by its code, as it holds its words (ADR-0042) (**Call**). No table of banks or exchanges exists, which differs from the design's capital tables (design line 415) and the BAR-23 card.
- **The Bogotá day.** `BOGOTA`, UTC−5, moves from the jobs adapter (`crates/adapters/jobs/src/schedule.rs:10`, re-exported at `crates/adapters/jobs/src/lib.rs:49`) to the kernel's `clock.rs`, with `bogota_date(at)`, the date in Bogotá of an instant. The jobs adapter re-exports it, so its callers do not change. Every day of this spec is a Bogotá date read from the `Clock` (`crates/kernel/src/clock.rs:9-12`) and bound as a parameter, never Postgres's `CURRENT_DATE`, whose zone is the session's.

### 3.4 Accounts (BAR-23)

- An account is where a person keeps money they do not invest: a bank account, the cash balance of an exchange or a broker, or cash. Its fixed codes, `AccountKind`: `bank`, `exchange`, `broker`, `cash`. All four count in the class `bank` of Home (§3.10, §9 Q4).
- It holds:
  - a **name** the person writes, 1 to 64 characters after trimming, never logged; its `Debug` shows `******`, as `PersonName`'s does (BAR-96 spec §3.4);
  - a **kind**;
  - an **institution**, a code of `Institution`, required unless the kind is `cash`, which takes none. The kind and the institution's group are not checked against each other (**Call**): a Nu account may be a savings account or a wallet;
  - a **currency**, on the offered list, fixed once created (**Call**);
  - a **balance**, an amount in its currency of at least 0 with at most 2 decimals, which the person sets (**Call**). The BAR-43 spec changes this: the balance follows the income and expenses of the account and may fall below 0; what the person writes by hand stays at least 0 (§3.3). A buy or a sale moves no balance this stage (§3.7). **Since 2026-12-24** (BAR-114): one that names an account moves that account's, and a credit card takes a balance below 0 by hand (BAR-43 spec §3.3);
  - whether it is **archived**.
- A person holds at most **50 active accounts** (**Call**); the 51st answers 409 `ACCOUNT_LIMIT_REACHED`. Since BAR-44 they make at most 200, the archived ones included, and the 201st answers the same (BAR-44 plan). So the list has no cursor (ADR-0007's 50 items per page).
- Archiving needs a balance of 0, else 409 `ACCOUNT_NOT_EMPTY`. An archived account is left out of every list, of the dashboard and of the snapshots; changing one answers `ACCOUNT_NOT_FOUND`, as an account of another person does. Unarchiving and deleting wait for the Capital stage.

### 3.5 Investments (BAR-24)

- An investment is something the person holds whose value moves: a crypto, a stock or fund, or a bank product such as a CDT. Its class, `AssetClass`: `crypto`, `stocks`, `bank`, the three groups of Home (wireframe v4; design line 90).
- It holds:
  - a **name** the person writes, as an account's (§3.4): `BTC`, `Ecopetrol`, `CDT Bancolombia 90 días`. Trends (T-02) adds a nullable `instrument_id` that links it to a market instrument; until then the name is all Barras knows of what it is;
  - its **class**;
  - an **institution**, a code of `Institution`, required (`other` for a wallet of one's own);
  - a **currency**, on the offered list, the one its prices and amounts are in, fixed once created;
  - its **quantity**, its **last price** and its **value**, which only its movements change (§3.7);
  - whether it is **archived**.
- At most **50 active investments** per person (**Call**), 409 `INVESTMENT_LIMIT_REACHED` past it. Since BAR-117 they make at most 200, the archived ones included, and the 201st answers the same. Archiving needs a quantity of 0, else 409 `INVESTMENT_NOT_EMPTY`; an archived investment behaves as an archived account. Its movements stay, and the latest activity still shows them.
- A person's 50 accounts and 50 investments are the most the dashboard ever reads: the budget of §3.11 holds for them.

### 3.6 The rates (BAR-21)

- BAR-21 creates `crates/modules/indicators` with `just new-module indicators`, the module the design names for the official figures (design §6.2), with its currency part alone; the bank rates, DANE and the rest come with T-08. It owns `barras.fx_rates`.
- **What a rate is.** For a currency other than COP and a Bogotá day, the pesos one unit is worth on it: `cop_per_unit`, a positive decimal with up to 6 decimals. COP is worth 1 and has no row.
- **Its sources**, those of ADR-0020 (`docs/adr/0020-market-data-sources.md:17`):
  - USD is the TRM, from datos.gov.co, dataset `32sa-8pi3`, the rate certified for each day, stored on every day it is in force (a weekend's TRM, published once, covers each of its days).
  - EUR is crossed through the TRM: `cop_per_unit(EUR) = TRM × (USD per EUR)`, the second from `open.er-api.com`'s rates against USD of that day (**Call**). The cross keeps USD and EUR consistent with each other and with the official peso.
  - VES is the official rate of the Banco Central de Venezuela (BCV), never a parallel one (BAR-96 spec §3.8, lines 208-217), crossed through the TRM the same way. Whether `open.er-api.com` gives the BCV's rate is not verified; ADR-0020 names no other source (`docs/adr/0020-market-data-sources.md:17-18`), and the foundation design points to BAR-102, a card that no longer stands for it (design line 109). So BAR-21 starts with a throwaway spike that fetches each source, saves a sample, and confirms the BCV rate's origin; until a VES source is confirmed, VES stays a display currency, its holdings shown apart as unconverted (§9 Q8).
- **The jobs.** Two jobs of `barras-ingest`, under the runner of `barras-adapter-jobs` (`crates/adapters/jobs/src/job.rs:21-42`): `fx_trm`, daily at 06:00, and `fx_pairs`, daily at 06:10, Bogotá time (**Call**; the plan may move them). Each fetches through a provider of the template, writes with an upsert keyed by currency and day (`job.rs:17-19`), and on a failure writes nothing, so the last rate stays in force (the BAR-21 card's done-when). A failure is recorded in `ingest_runs` and retried as `RetryPolicy::STANDARD` says.
- **The rate in force** for a currency on day D is the row of the latest day at or before D. So a day the source skipped, or a job that failed, falls back to the rate before it. How old that rate is, the metric `ingest_job_last_success_timestamp_seconds` of each job shows (§11).
- **The port.** Capital declares `ExchangeRates`: given some days, it answers, for each day and each offered currency that has one, the rate in force, with the `Attribution` of the sources behind them. The composition root of `barras-api` bridges it to indicators' use case `GetRatesInForce`, call for call, as ADR-0003 says and as the module anatomy's own example names (`docs/standards/module-anatomy.md:55`). The rates enter capital as values: no capital query reads `barras.fx_rates`, and no indicators query reads a table of capital's. BAR-21's port is this one.
- **The attribution.** A source that asks to be credited is credited where its rates are shown: the dashboard lists the attributions of the rates it used (§3.11), as the provider template requires (ADR-0012, ADR-0035).

### 3.7 Movements: quantity, price and value (BAR-24)

- A movement is a dated event of one investment. Its fixed codes, `MovementKind`, and what each changes:

| Kind | Classes | It carries | Quantity | Last price |
| --- | --- | --- | --- | --- |
| `buy` | `crypto`, `stocks` | a quantity over 0, a unit price of 0 or more | adds it | its unit price |
| `sell` | `crypto`, `stocks` | a quantity over 0, a unit price of 0 or more | takes it away | its unit price |
| `price_update` | `crypto`, `stocks` | a unit price of 0 or more | unchanged | its unit price |
| `dividend` | `stocks` | an amount over 0 | unchanged | unchanged |
| `deposit` | `bank` | an amount over 0 | adds it | 1 |
| `withdrawal` | `bank` | an amount over 0 | takes it away | 1 |
| `interest` | `bank` | an amount over 0 | adds it | 1 |

- A kind outside its classes answers 422 `MOVEMENT_KIND_NOT_ALLOWED` (**Call**: the BAR-24 card lists the six kinds of money without saying which class takes which). A bank product counts in its currency: its unit is one peso, one dollar, so its price is 1 and its quantity is its balance, which interest grows. A dividend is paid out, so it changes no value: it shows in the latest activity alone. `price_update`, which the card does not name, is how a person tells Barras a price before market prices exist (`docs/backlog/work-plan.md:91`).
- **Since 2026-12-24** (BAR-114): a buy, a sale, a deposit or a withdrawal may name the account its money came out of or went into, and moves that account's balance ([BAR-43 spec](BAR-43-capital.md) §3.3, §9 Q2). Without one it moves none, as before.
- **Its date.** `occurred_at`, an instant the person gives, as the + sheet's «fecha y hora» (wireframe v4): never after the request's time and never before 1900-01-01, else 422 `MOVEMENT_DATE_NOT_VALID`; one at most 5 minutes after it, from a phone whose clock runs ahead, is recorded as the request's time (the owner, 2026-12-19; BAR-24 plan R2). Its day is `bogota_date(occurred_at)`.
- **No negative holding** (the BAR-24 card's done-when). The quantity, read in the order of the movements' dates, never goes below 0 at any point. A sale over what is held at its date, a back-dated sale, or deleting an earlier buy that would leave a later sale uncovered, each answers 409 `HOLDING_WOULD_BE_NEGATIVE` and changes nothing. Two movements at the same instant are ordered by id, UUID v7.
- **What the investment stores.** Its quantity, its last price, the unit price of the latest movement that carries one by date, and its value, `quantity × last price` rounded to 2 decimals (§3.8). The use case recomputes all three from every movement of the investment, each time a movement is recorded or deleted, and the Postgres adapter writes them with the movement in one transaction, locking the investment's row (`SELECT … FOR UPDATE`), so that two writes at once never both pass the holding check (CLAUDE.md, Ports and wiring). The decision is a pure function of the domain, `holding::replay`, which the fakes call too.
- **Why stored, not computed on read** (**Call**). The dashboard and the snapshot job read the same stored value, so they cannot disagree, and the rounding happens in one place, in Rust. When T-02 values an investment at a market quote, the value moves without a write, and that stage revisits it.
- A movement is never edited; one recorded by mistake is deleted, and the stored figures follow. Deleting rewrites no snapshot (§3.9).
- The movements of an investment are listed newest first, by date then id, with the kernel's `PageRequest`, a cursor and a limit of 20 unless asked, at most 50 (`crates/kernel/src/page.rs:9-14`, `:57`; ADR-0007). It is the first list with a cursor.
- The bounds of a quantity and a unit price, each at most 18 decimals as `numeric(38,18)` holds them, are left to the plan, which keeps their product exact to the cent in `rust_decimal` and pins the extremes with a test (§10).

### 3.8 Conversion and rounding (ADR-0043)

- **Every amount keeps its currency** (ADR-0008). An account's balance, an investment's value and a snapshot's amount are stored in their own currency, never converted. Conversion happens in capital's use case, on the dashboard's aggregates, with the rates the port answered; no stored figure is converted.
- **One conversion.** An amount `a` in currency F, shown in currency T on day D: when F is T, `a` as it is; otherwise `a × cop_per_unit(F, D) ÷ cop_per_unit(T, D)`, with COP's rate 1, rounded once, at the end, to 2 decimals.
- **One rounding.** Half away from zero, to 2 decimals: `Decimal::round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero)` of `rust_decimal`, which is what Postgres's `round(numeric, 2)` does. The kernel gives it a name, `round_money`, and clippy's `disallowed-methods` gains `Decimal::round_dp` and `Decimal::round`, whose ties go to the even digit, so that no other rounding enters (`clippy.toml`).
- **Sums of rounded parts.** A class's figure in T is the sum of its parts in each currency, each converted and rounded; the total is the sum of the class figures. So every figure on the screen adds up to the one above it, to the cent.
- **A currency without a rate.** A currency that has no rate in force today is **unconverted**: its amounts stay out of every converted figure, on the day of today and on every baseline day, and the dashboard lists their sum in that currency apart (§3.11). Worked example, a person who holds COP 1,000,000.00 and VES 500.00, with no rate for VES on any day: every total holds the pesos alone; `unconverted` is `[{VES, 500.00}]`; the change compares the pesos of today with the pesos of the baseline day. When VES gains a rate today but has none on a baseline day, the change of that period cannot be measured: it is `null` (§3.10), until the baseline day has one.
- A display currency is chosen in settings (BAR-96 spec §3.7); capital never reads it. The app shows the dashboard's figures in it (§3.11).

### 3.9 Daily snapshots (BAR-25)

- **What a snapshot is.** The capital of one person at the end of one Bogotá day: one row per class and currency they held, with the sum of that class's values in that currency, account balances counting in `bank`. A person who holds no active account and no investment has no row that day.
- **Why per currency, not in COP** (**Call**; the BAR-25 card says in COP). A row in its own currency stays true whatever rate is fixed later, and converts at the rate of its own day when read (§3.10). A row per class and currency is about as many rows as one per class.
- **The job.** `capital_snapshots`, a job of `barras-ingest` (ADR-0013's list grows by it, ADR-0043), daily at 00:05 Bogotá time, writes the rows of the day before, as stored at that moment: the slot of day D+1 writes day D. It reads the stored balances and values and writes with `INSERT … SELECT … ON CONFLICT DO NOTHING`, keyed by person, day, class and currency, in batches of 1,000 people by id, each one statement within the 5 seconds a statement has (`crates/adapters/postgres/src/pools.rs:13`). So a run done twice writes nothing more (`crates/adapters/jobs/src/job.rs:17-19`), and a batch is whole or absent. At its start, `barras-ingest` runs a slot that has no success yet, as the runner does for every `Daily` job.
- **It lives in `barras-ingest`**, which runs every scheduled job (ADR-0004, ADR-0013), as `PruneIngestRuns` does (`apps/ingest/src/pruning.rs:22-43`): `apps/ingest` wires a job that calls capital's use case `RecordSnapshots` with the day, over capital's port `SnapshotStore`, which the Postgres adapter implements.
- **No read writes** (**Call**; the BAR-25 card asks for a snapshot on the first read of a day when the job has not run). A `GET` that writes would hold the primary pool on the dashboard's path and race the job. Between midnight and the job's success, a person's 1-day change is `null` (§3.10).
- **A missed day stays missed.** Balances keep no history, so no later run can rebuild a day the job did not write: the runner runs only the latest slot at start. A day without rows leaves each change that would compare with it `null` on the 1st, the 7th and the 30th day after it (§11).
- **A back-dated movement** rewrites no snapshot: its effect shows in the change of every period whose baseline day is before the job wrote it, as money that moved recently (§9 Q2).
- The rows are kept (**Call**): the Capital stage's monthly view reads them. At 10,000 people and about four rows each, a year is under 15 million rows.

### 3.10 The change over a period

- **Three periods**: one day, seven days and thirty days. The period of n days compares the figures of now with the snapshot of the day n days before today, D − n: with yesterday's close for one day.
- **Every figure is in the payload**, the three periods at once (§3.11). The app shows the one the person chose, by default the one day, as the wireframe does («últimas 24 h»; §9 Q1). BAR-97 stores the person's choice (BAR-96 spec §3.12, line 250).
- **The change** of a figure is its value now minus its value on the baseline day, each converted at the rate in force on its own day (§9 Q3), and its **percent** is the change over the baseline's value times 100, rounded to 2 decimals as money is (§3.8).
- **What makes it `null`.** The change of a period is `null` when the person has no snapshot row on its baseline day (a new person, a missed day, the minutes before the job), or when a currency they hold has a rate today and none that day (§3.8); a currency held at 0.00, as an empty account's, needs no rate, since 0 is worth 0 at any (BAR-26 plan R3). Its percent alone is `null` when the baseline's value is 0 or less.
- **What it counts** (§9 Q2). A deposit, a balance raised by hand and a buy count as change, and so does a currency's move against the one shown. It is how much more or less the person has, not a return on their investments.
- **By class.** Each class's change is measured the same way against its own rows of the baseline day; a class the person did not hold that day has a baseline of 0 when they held something else.
- **By investment** (**Call**; the BAR-22 card says against daily snapshots). An investment's change is the change of its unit price, in its own currency, so a buy or a sale never shows as gain: its last price now against the unit price of the latest buy, sale or price update dated on or before the end of the baseline day. `null` when it had none, and always for a bank product, whose unit price is 1: its interest shows in the latest activity. A back-dated price movement changes the baseline it falls before.
- **An account has no change of its own**: its balance is whatever the person set. Its moves show in the `bank` class.

### 3.11 The dashboard (BAR-26)

- `GET /api/v1/dashboard` answers everything Home shows, in one request (ADR-0014; CLAUDE.md, Performance is the product). It takes no parameter.
- **Every currency at once** (**Call**; the BAR-26 card names COP and the display currency, the BAR-27 card asks that switching currency not refetch). The payload holds every figure in each offered currency that has a rate today, COP always among them. The app shows the block of the display currency, or COP's when that one has no block, and a switch only picks another block: no request, and no money arithmetic in the app. Four currencies of figures for at most 100 holdings stay far below 64 KB compressed (§3.17).
- **Its shape**, `Dashboard`, in JSON's camelCase (ADR-0029). Money and percents are strings with 2 decimals (ADR-0005, ADR-0008):

```json
{
  "day": "2026-12-17",
  "currencies": ["COP", "USD", "EUR"],
  "unconverted": [{ "currency": "VES", "amount": "500.00" }],
  "figures": [
    {
      "currency": "USD",
      "total": "75000.00",
      "change": {
        "oneDay": { "amount": "375.00", "percent": "0.50" },
        "sevenDays": null,
        "thirtyDays": { "amount": "-1200.00", "percent": "-1.57" }
      },
      "classes": [{ "class": "crypto", "value": "45000.00", "change": { "oneDay": null, "sevenDays": null, "thirtyDays": null } }],
      "holdings": [{ "id": "0193…", "value": "12000.00" }]
    }
  ],
  "classes": [{ "class": "crypto", "investments": 3, "accounts": 0 }],
  "holdings": [
    {
      "id": "0193…", "holding": "investment", "name": "BTC", "class": "crypto", "institution": "binance",
      "currency": "USD", "value": "12000.00", "quantity": "0.120000000000000000",
      "change": { "oneDay": "4.73", "sevenDays": null, "thirtyDays": "-2.10" }
    }
  ],
  "activity": [
    {
      "id": "0193…", "investmentId": "0193…", "name": "BTC", "class": "crypto", "kind": "buy",
      "occurredAt": "2026-12-16T15:04:05.000Z", "currency": "USD", "amount": "6000.00",
      "quantity": "0.060000000000000000"
    }
  ],
  "sources": [{ "source": "…", "text": "…", "link": "https://…" }]
}
```

- `day` is today in Bogotá, the day of the figures. `currencies` lists the blocks of `figures`, in the order of the offered list. `unconverted` is §3.8's.
- `figures[].change` holds the three periods (§3.10), each `{ amount, percent }` or `null`, and `percent` alone may be `null`. `classes` lists `crypto`, `stocks` and `bank` always, in that order, so the layout never moves; an empty class is `0.00`. `figures[].holdings` gives each holding's value in the block's currency, `null` when its currency is unconverted.
- `classes` gives each class's count of investments and of accounts, the «3 inversiones», «2 cuentas» of the wireframe.
- `holdings` lists the person's active accounts and investments, accounts with `holding` `account`, their `balance` in `value`, no `quantity` and `change` `null`. Their order is the app's to choose; the server sends them by class, then by value in COP, largest first.
- `activity` is the latest activity: the 10 latest movements of the person, by date then id, newest first, archived investments included, price updates left out (**Call**). `amount` is the movement's amount, or `quantity × unit price` rounded for a buy or a sale. Since C-02 (BAR-44), the wireframe's «gasto» is here too: the 10 latest of the movements and the transactions together, told apart by `item` (BAR-43 spec §3.8).
- `sources` credits the sources of the rates used (§3.6).
- **An empty person** gets `0.00` everywhere, every change `null`, and empty lists: the empty state of BAR-27.
- **Its reads** (**Call**; the BAR-26 card says one round trip). Two reads run at once, on the read pool (ADR-0007): capital's, and the rates of today and the three baseline days through `ExchangeRates`. Capital's is at most six statements, four before the transactions of BAR-44 and five before the transfers of BAR-114, on one connection, in one read-only transaction at `REPEATABLE READ`, so that the holdings, the snapshots, the baseline prices and the activity are of one instant; the rates' is one statement. Each aggregates in SQL (ADR-0007), and conversion runs in the use case on at most a few hundred numbers. Two modules own the data, and a port between them is the rule (ADR-0003); the load test (§3.17) is what proves the budget, and a measure that fails it reopens this choice, starting with an in-memory cache of the day's rates.

### 3.12 The greeting

- The greeting at the top of Home is the app's text with the person's name, never a gender (BAR-96 spec §9 Q7, line 434). The name is `Me.name`, which the app holds from the sign-in and `GET /api/v1/me` (CLAUDE.md, Authentication and authorisation; BAR-96 spec §3.4). The dashboard carries no name, so it reads no table of identity's.
- A person whose name is `null`, which onboarding's first step leaves rare, is greeted without one. The words are BAR-27's.

### 3.13 The Home tour

- The tour of Home is the app's, shown until the person marks it seen through `POST /api/v1/settings/tours-seen` with the tour `home` (BAR-96 spec §3.13). The server serves no text for it.
- What it may promise, as this stage stands:
  - the total is the sum of what the person records: their accounts' balances and the value of their investments, by class, in the currency they choose;
  - the change over the chosen period, with the meaning of §3.10: how much more or less they have, money added included, valued at the prices they entered;
  - the latest movements they recorded.
- What it may not promise: that Barras reads bank or exchange statements, or follows payments from a wallet, which no stage has planned yet; market prices, which come with Trends (`docs/backlog/work-plan.md:91`); or a return on their investments, which the change is not.
- The wireframe's tour says «cuánto ganaste o perdiste en las últimas 24 horas». Read literally, it promises a gain over a rolling 24 hours, which §3.10 does not measure; the owner chose the words of §9 Q2: «cuánto cambió tu capital desde el cierre de ayer», «en 7 días», «en 30 días».

### 3.14 The writes

- Every body is a flat JSON object, its DTO validated with garde and refusing a field it does not name (`#[serde(deny_unknown_fields)]`, 400 `MALFORMED_REQUEST`), as BAR-96's (BAR-96 spec §3.10, line 231). A field that breaks a rule answers 422 `VALIDATION_FAILED` with the field's path: a name out of its length, an unknown code, a currency off the list, an amount or a quantity not a decimal string, with more decimals than it takes, or out of its range.
- An amount is a decimal string, read with `Money::parse_amount` as settings' amounts are (`crates/adapters/http/src/settings/dto/mod.rs:104-109`); a quantity and a unit price are decimal strings with up to 18 decimals.
- `POST /api/v1/accounts` takes `{ name, kind, institution, currency, balance }`, `institution` `null` for `cash`. `PUT /api/v1/accounts/{id}` takes `{ name, institution, balance }`: the kind and the currency are fixed (§3.4).
- `POST /api/v1/investments` takes `{ name, class, institution, currency }`; `PUT /api/v1/investments/{id}` takes `{ name, institution }`.
- `POST /api/v1/investments/{id}/movements` takes `{ kind, occurredAt, quantity, unitPrice, amount }`, each of the last three present or `null` as §3.7's table says for the kind; a value where the kind takes none, or none where it takes one, is a field of `VALIDATION_FAILED`.
- A create answers 201 with what it made (`crates/adapters/http/src/envelope.rs:116-119`); an update answers 200 with the account or the investment; an archive answers 200 with `data: null` (ADR-0029). Recording a movement answers 201 with the movement and the investment as it now stands, and deleting one answers 200 with the investment, so the app needs no second request.

### 3.15 The id in the path

- These are the first routes with an id in their path. The HTTP adapter gains an extractor, `PathIds`, over axum's `Path`, which reads the UUIDs of its path, one or two: a segment that is not one answers 404 `ROUTE_NOT_FOUND`, the common code, as a path that names nothing does (**Call**). So the rejection is an envelope and quotes nothing the caller sent (ADR-0029).
- An id that is a UUID but names nothing of the person's, another person's included, answers the module's 404, `ACCOUNT_NOT_FOUND`, `INVESTMENT_NOT_FOUND` or `MOVEMENT_NOT_FOUND`: a person never learns whether an id exists for someone else (the BAR-23 card's done-when). Every query of capital's names the person's id beside the item's.

### 3.16 Live updates wait

- No user event is sent when capital changes this stage (**Call**; the BAR-27 card asks for live updates through realtime). The app knows what it wrote, and asks for the dashboard again when Home opens or comes back to the front; another device's change shows then. The first user event of the product, through `EventLog::append`, which no production code calls yet, is a ticket of its own when the app needs it.

### 3.17 The load test (BAR-26)

- ADR-0014 sets the dashboard's budget, p95 at or under 80 ms and p99 at or under 200 ms of server time (`docs/adr/0014-performance-budgets.md:14`), and asks for a nightly load test (`:24`); the performance standard sets its scale, 10,000 people and 200 requests a second on the dashboard (`docs/standards/performance.md:33`).
- BAR-26 adds it as an example, as the load smoke is (`apps/api/examples/load_smoke.rs`): `apps/api/examples/load_dashboard.rs`, run by `just load-dashboard` and every night by `.github/workflows/load-dashboard.yml`, never in `just verify` or a pull request's CI.
- It starts a Postgres container of the testkit, applies the migrations, and fills it with 10,000 people: each with 10 accounts, 20 investments of about 50 movements each, rates of 400 days, and 400 days of snapshots, through set-based SQL of its own. It serves the app of `barras-api` as `build_app` wires it, and sends 200 requests a second for 60 seconds, each with an access token of one of those people, signed with `TestKeys`.
- It passes when, from the `http_request_duration_seconds` of the route `/api/v1/dashboard` on the internal `/metrics` (`crates/adapters/http/src/metrics.rs:45`), at least 95% of the requests took 80 ms or less and 99% took 200 ms or less: the histogram's buckets hold 0.08 and 0.2 (`metrics.rs:17-19`), so the check is exact, not interpolated. It also asks for the largest payload, of a person with 50 accounts and 50 investments, with `Accept-Encoding: gzip`, and fails over 64 KB.
- A runner of GitHub shares its machine, so a failure is read twice before it is believed (§11). The first runs tune the budgets only through an ADR (`docs/adr/0014-performance-budgets.md:10`).
- The launch's load test, L-02 (`docs/backlog/work-plan.md:86`), runs against a deployed stage; this one guards the dashboard from its first day.

### 3.18 The routes

Every route is signed in. The access codes are those `ApiRouter::route` adds: `UNAUTHENTICATED`, `TOKEN_EXPIRED` and `PERMISSION_DENIED`. No route names a plan feature (§3.2).

| Route | Access | Answer | Its own codes |
| --- | --- | --- | --- |
| `GET /api/v1/dashboard` | `capital:read` | `Dashboard` | `CAPITAL_UNAVAILABLE` |
| `GET /api/v1/accounts` | `capital:read` | `Accounts`, the active ones | `CAPITAL_UNAVAILABLE` |
| `POST /api/v1/accounts` | `capital:write` | `Account`, 201 | `VALIDATION_FAILED`, `ACCOUNT_LIMIT_REACHED`, `CAPITAL_UNAVAILABLE` |
| `PUT /api/v1/accounts/{id}` | `capital:write` | `Account` | `VALIDATION_FAILED`, `ACCOUNT_NOT_FOUND`, `CAPITAL_UNAVAILABLE` |
| `POST /api/v1/accounts/{id}/archive` | `capital:write` | `NoData` | `ACCOUNT_NOT_FOUND`, `ACCOUNT_NOT_EMPTY`, `CAPITAL_UNAVAILABLE` |
| `GET /api/v1/investments` | `capital:read` | `Investments`, the active ones | `CAPITAL_UNAVAILABLE` |
| `POST /api/v1/investments` | `capital:write` | `Investment`, 201 | `VALIDATION_FAILED`, `INVESTMENT_LIMIT_REACHED`, `CAPITAL_UNAVAILABLE` |
| `PUT /api/v1/investments/{id}` | `capital:write` | `Investment` | `VALIDATION_FAILED`, `INVESTMENT_NOT_FOUND`, `CAPITAL_UNAVAILABLE` |
| `POST /api/v1/investments/{id}/archive` | `capital:write` | `NoData` | `INVESTMENT_NOT_FOUND`, `INVESTMENT_NOT_EMPTY`, `CAPITAL_UNAVAILABLE` |
| `GET /api/v1/investments/{id}/movements` | `capital:read` | `Page<Movement>` | `VALIDATION_FAILED`, `INVESTMENT_NOT_FOUND`, `CAPITAL_UNAVAILABLE` |
| `POST /api/v1/investments/{id}/movements` | `capital:write` | `MovementRecorded`, 201 | `VALIDATION_FAILED`, `INVESTMENT_NOT_FOUND`, `MOVEMENT_KIND_NOT_ALLOWED`, `MOVEMENT_DATE_NOT_VALID`, `HOLDING_WOULD_BE_NEGATIVE`, `HOLDING_OUT_OF_RANGE`, `MOVEMENT_LIMIT_REACHED`, `CAPITAL_UNAVAILABLE` |
| `DELETE /api/v1/investments/{id}/movements/{movementId}` | `capital:write` | `Investment` | `INVESTMENT_NOT_FOUND`, `MOVEMENT_NOT_FOUND`, `HOLDING_WOULD_BE_NEGATIVE`, `HOLDING_OUT_OF_RANGE`, `CAPITAL_UNAVAILABLE` |

- Updates take `PUT` with every field a person may change, as BAR-96's routes do (BAR-96 spec §3.13); archiving is an action, so it is a `POST`.
- An archived account or investment answers its `*_NOT_FOUND` on every route, the list of movements included; its movements still show in the dashboard's latest activity (§3.11).
- `Account`, `Investment`, `Movement` and the dashboard's own types are capital's; when a name meets another module's, the second takes `#[schema(as = …)]` (CLAUDE.md, Contract with the app).

### 3.19 The error codes

| `error.code` | Status | When |
| --- | --- | --- |
| `CAPITAL_UNAVAILABLE` | 503 | Postgres did not answer capital's statement, or the rates could not be read through `ExchangeRates` |
| `ACCOUNT_NOT_FOUND` | 404 | The id names no active account of the person |
| `INVESTMENT_NOT_FOUND` | 404 | The id names no active investment of the person |
| `MOVEMENT_NOT_FOUND` | 404 | The id names no movement of that investment |
| `ACCOUNT_LIMIT_REACHED` | 409 | The person holds 50 active accounts already, or 200 with the archived ones |
| `INVESTMENT_LIMIT_REACHED` | 409 | The person holds 50 active investments already, or made 200 with the archived ones |
| `ACCOUNT_NOT_EMPTY` | 409 | Archiving an account whose balance is not 0 |
| `INVESTMENT_NOT_EMPTY` | 409 | Archiving an investment whose quantity is not 0 |
| `HOLDING_WOULD_BE_NEGATIVE` | 409 | Recording or deleting a movement would leave the quantity below 0 at some date (§3.7) |
| `MOVEMENT_KIND_NOT_ALLOWED` | 422 | The kind is not one the investment's class takes (§3.7) |
| `MOVEMENT_DATE_NOT_VALID` | 422 | The date is more than 5 minutes after the request's time, or before 1900-01-01 |

- BAR-24 adds two codes, both 409: `MOVEMENT_LIMIT_REACHED`, the investment holds 5,000 movements already (the owner asked for a cap on 2026-12-19; BAR-24 plan R3), and `HOLDING_OUT_OF_RANGE`, recording or deleting a movement would take a figure past what its column and `rust_decimal` hold (BAR-24 plan R1). Every route that can answer `CAPITAL_UNAVAILABLE` documents its 503, since a route's own code at that status needs it (CLAUDE.md, Contract with the app).
- Indicators' own error, `INDICATORS_UNAVAILABLE`, reaches no route this stage: the bridge turns it into `CAPITAL_UNAVAILABLE`, its source kept for the log.
- The dashboard answers 503 when the rates cannot be read (**Call**). The rates and capital live in the same Postgres, so one rarely fails without the other, and a dashboard in pesos alone would show a different total with no word of why.

### 3.20 The tables (ADR-0007, ADR-0008)

Every table is in the schema `barras`; every id is a UUID v7 made by the server; every amount is `numeric(20,2)` and every quantity and unit price `numeric(38,18)` (ADR-0008); every code is `text` with a CHECK that names the codes, as ADR-0042 asks; every currency `REFERENCES barras.currencies (code)` (`migrations/20261216230257_create_currencies.sql`). Each CHECK carries a comment that says why (ADR-0007).

- **`barras.fx_rates`** (indicators): `currency` (not `COP`), `valid_on` `date`, the Bogotá day, `cop_per_unit` `numeric(20,6)` over 0, `source`, a code (`datos_gov_co`, `open_er_api`, or the VES source the spike names), and `fetched_at`. Its key is `(currency, valid_on)`, so the rate in force reads one row per currency from its index.
- **`barras.accounts`**: `id`, `user_id`, `name`, `kind`, `institution` (null for `cash` alone, a CHECK), `currency`, `balance` of 0 or more (below 0 too since the BAR-43 spec §3.3), `archived_at` (null while active), `created_at`, `updated_at`. An index on `(user_id) WHERE archived_at IS NULL` reads a person's active accounts.
- **`barras.investments`**: `id`, `user_id`, `name`, `class`, `institution`, `currency`, `quantity` of 0 or more, `last_price` of 0 or more or null, `value` of 0 or more, `archived_at`, `created_at`, `updated_at`; the same index.
- **`barras.investment_movements`**: `id`, `investment_id`, `user_id`, kept beside it so that the latest activity reads one index, `kind`, `occurred_at`, `quantity` over 0, `unit_price` of 0 or more, `amount` over 0, `created_at`. A CHECK holds each kind's shape, §3.7's table: which of the three it carries and which it leaves null. Indexes on `(investment_id, occurred_at, id)`, for the replay and the list, and on `(user_id, occurred_at DESC, id DESC) WHERE kind <> 'price_update'`, for the latest activity.
- **`barras.capital_snapshots`**: `user_id`, `day` `date`, `class`, `currency`, `amount` of 0 or more (below 0 too since the BAR-43 spec §3.3). Its key is `(user_id, day, class, currency)`.
- **`ON DELETE CASCADE`** (**Call**): every `user_id` references `barras.users (id)` and `investment_id` references `barras.investments (id)` with it, so a person's capital goes with their account, as their settings do (BAR-96 spec §3.15).
- No table holds banks, exchanges or classes: their codes are the kernel's and capital's (§3.3).
- **The seeds** add to the demo user (`seeds/20261213144851_demo_user.sql`) accounts in COP and USD, investments of each class with their movements, the snapshots of the last 35 days, and the rates of those days, so that every period of the dashboard has a baseline on a fresh local database. A seed sets the stored quantity, price and value as the use case would; an `int_` test of the seeds replays the movements and compares.

### 3.21 The order of the work

Each ticket is its own branch and pull request, in this order:

1. **BAR-21**: the spike on the sources, then `indicators`, `fx_rates`, the two jobs and `GetRatesInForce`. It touches no capital code, so it can go first.
2. **BAR-23**: the kernel's moves, `capital`, the permissions, accounts and `PathIds`.
3. **BAR-24**: investments and movements.
4. **BAR-25**: the snapshots and their job.
5. **BAR-26**: the dashboard, the port's bridge and the load test.

## 4. Changes by crate

| Crate | Change |
| --- | --- |
| `crates/kernel` | BAR-23: `FixedCode`, `Institution`, `InstitutionGroup`, `CURRENCIES`, `listed` and `NotListed`, moved from settings (§3.3); `BOGOTA` and `bogota_date` in `clock.rs`; `capital:read` and `capital:write`, granted to `trader` (§3.2). BAR-24: `round_money` (§3.8) |
| `crates/modules/settings` | BAR-23: takes the moved items from the kernel, its behaviour unchanged |
| `crates/modules/indicators` | BAR-21: new, from `just new-module indicators`. The rate, the rate in force, the port `RateStore`, the use cases that store a day's rates and `GetRatesInForce`; `IndicatorsError` |
| `crates/modules/capital` | New with BAR-23, from `just new-module capital`. Accounts (BAR-23); investments, movements and `holding::replay` (BAR-24); `RecordSnapshots` and `SnapshotStore` (BAR-25); the port `ExchangeRates`, the conversion, the change and `GetDashboard` (BAR-26); `CapitalError` |
| `crates/adapters/postgres` | The migrations of §3.20 and of the permissions; the repositories of indicators and capital and their mappers; the snapshot statement in batches (§3.9) |
| `crates/adapters/providers` | BAR-21: a provider for the TRM and one for the other pairs, from the template, each with its `Attribution` and its recorded contract tests (ADR-0035) |
| `crates/adapters/jobs` | BAR-23: re-exports `BOGOTA` from the kernel, its schedules unchanged |
| `crates/adapters/http` | BAR-23: `PathIds` (§3.15) and `crates/adapters/http/src/capital/`, with `routes.rs` and a DTO per action (§3.18), filled by BAR-23, BAR-24 and BAR-26 |
| `apps/api` | The wiring of capital's use cases, offline ones included; the bridge from `ExchangeRates` to `GetRatesInForce` (BAR-26); `examples/load_dashboard.rs` (BAR-26, §3.17) |
| `apps/ingest` | The jobs `fx_trm` and `fx_pairs` (BAR-21) and `capital_snapshots` (BAR-25), each beside `prune_ingest_runs` (`apps/ingest/src/pruning.rs:22-43`), and their sources' configuration (§5) |
| `seeds/` | The demo user's capital and rates (§3.20) |
| `clippy.toml` | `Decimal::round_dp` and `Decimal::round` disallowed (BAR-24, §3.8) |
| `justfile`, `.github/workflows/` | `just load-dashboard` and `load-dashboard.yml` (BAR-26, §3.17) |
| `infra/staging` | BAR-21: the sources' variables of `barras-ingest`, beside the others (`infra/staging/main.tf:136-141`) |
| `openapi.json` | The routes of §3.18, from `just openapi` |
| `.sqlx/` | The new queries, from `just db-prepare` |

## 5. Configuration

BAR-21 adds two variables, read by `barras-ingest` alone, so each takes its prefix:

- `INGEST_TRM_URL`: the TRM's dataset on datos.gov.co;
- `INGEST_FX_PAIRS_URL`: the rates against USD of `open.er-api.com`.

Each follows the rule of `ProviderClient`: `https`, or `http` on a loopback host (CLAUDE.md, Every outside system is a port). If the spike finds the bolívar's rate at another source, a third variable joins them, `INGEST_VES_URL`. Each is in `.env.example`, with the source's real URL, and in `infra/staging/main.tf`; no key is needed for either source. The process tests hand `barras-ingest` a recorded source's URL for each.

## 6. Tests

By layer (ADR-0017):

- **Domain.**
  - Each catalog of capital: every code reads back as itself, a code outside it is refused.
  - An account's and an investment's rules: the name's length, `cash` with no institution and the others with one, a balance of 0 and a negative one, more than 2 decimals.
  - `holding::replay`: each kind of §3.7's table; a sale of what is held exactly; a sale over it; a back-dated sale; the deletion of an earlier buy; two movements at the same instant ordered by id; the last price after a deletion.
  - `round_money`: a tie rounds away from zero, both signs; the same results as Postgres's `round(numeric, 2)` on a table of values.
  - The conversion: the same currency, unchanged; through COP; a currency with no rate today, unconverted; a currency with no rate on a baseline day, the period `null`.
  - The change: §3.8's worked example; a baseline of 0, the percent `null`; a class absent on the baseline day; the sum of the classes equals the total, to the cent.
  - The rate in force: the latest day at or before the day asked, a gap of days, no row.
  - `bogota_date`: 04:59 and 05:00 UTC on either side of a Bogotá midnight.
- **Use cases, with fake ports.**
  - The limit of 50, for accounts and investments; archiving with a balance or a quantity; an archived item answering not found.
  - Recording and deleting a movement: the stored quantity, price and value after each; a kind refused for its class; a date in the future and one before 1900.
  - `RecordSnapshots`: the day before the run's; nothing for a person with no holdings.
  - `GetDashboard`: an empty person; a person of each class; the three periods; the latest activity's ten and its order; `ExchangeRates` failing answers `CAPITAL_UNAVAILABLE`.
  - Every store failing answers `CAPITAL_UNAVAILABLE`, and indicators' `INDICATORS_UNAVAILABLE`.
- **Mappers.** A round trip in both directions for each table, every `null` included.
- **The providers' contract tests**, against `RecordedSource`: the TRM of a weekday and of a weekend, the pairs, an answer without the currency asked, a 5xx then a success, a body that is not the document.
- **`int_` tests, against a Postgres container:**
  - the repositories: each write and read, a movement and its investment's figures in one transaction, two movements of one investment at once never both passing the holding check, two creates at once never passing 50;
  - each CHECK: every code accepted and one outside it refused, each kind's shape, the database refusing what the domain refuses;
  - the rates' upsert and the rate in force;
  - the snapshot statement: one run, then a second that writes nothing; a batch boundary; an archived item left out;
  - `int_permissions`, which then expects the two new permissions;
  - deleting a user deletes their capital;
  - the seeds: the demo user's stored figures equal their movements' replay, and every period of the dashboard has a baseline.
- **`e2e_` tests:**
  - through `TestClient`: every route's success, each of its codes, a foreign id answering not found, a path segment that is no UUID answering `ROUTE_NOT_FOUND`, the store down answering 503, and every route listing its codes and documenting their statuses, as settings' do (`crates/adapters/http/src/tests/settings.rs:996`); the dashboard's shape, with every figure a string;
  - `barras-ingest` as a process, with recorded sources: each job writes its rows and records its run, and a source that fails leaves the last rate in force.
- `metadata_problems` and `just openapi-check` hold the document.

## 7. Done when

- A person signed in through the app's routes creates accounts and investments, records and deletes movements, and reads Home: the total, its change over the three periods, the classes, the holdings and the latest activity, in every offered currency that has a rate.
- `barras-ingest` stores the day's rates and the night's snapshots, each run recorded in `ingest_runs`.
- The demo user sees a full Home after `just db-reset`.
- The dashboard holds its budget in the nightly load test, and its largest payload is under 64 KB compressed.
- No figure is a floating-point number, and no rounding other than `round_money` exists.
- `openapi.json`, `docs/schema/barras-schema.md`, the glossary, the `capital` and `indicators` `README.md` files and `CLAUDE.md` are current.
- `just verify` and `just test-int` are green.

## 8. Decisions to record

In this pull request, with the spec:

- **ADR-0043, Valuation, conversion and rounding of money**, `Accepted` on 2026-12-17: §3.6, §3.8 and §3.9. Every amount stored in its own currency; one conversion, through the peso, on the rate in force of its own day; one rounding, half away from zero, once; the stored value of an investment; the snapshots per class and currency; the jobs `fx_trm`, `fx_pairs` and `capital_snapshots`, which join ADR-0013's list; the euro and the other pairs crossed through the TRM. Later stages value, convert and compare money the same way, so it is an ADR, not a line of a spec.
- **ADR-0042**, still `Proposed`: one line in its Decision, that a catalog two modules validate lives in the kernel (§3.3).
- `docs/schema/barras-schema.md`: the capital section as §3.20 has it, without `banks` and `exchanges`, and `barras.fx_rates`.
- `docs/glossary.md`:
  - account, bank, capital, capital snapshot, change of capital, class, currency, display currency, exchange, investment and TRM, as §3 settles them;
  - new terms: baseline day, holding, institution, movement, price update, rate in force, unconverted.
- The foundation design, each line marked as changed by this spec:
  - line 90: the change compares with the snapshot of the day n days before today, per class and in total; an investment's is the change of its unit price (§3.10);
  - line 105: the banks and exchanges are the kernel's institution codes, not catalogs (§3.3);
  - line 107: the snapshot compared is that of the day n days before today, D − n, and the change is `null` without one (§3.10);
  - line 109: BAR-21's spike decides the bolívar's source, not BAR-102 (§3.6);
  - line 415: capital's tables of this stage are §3.20's, with no `banks` or `exchanges`, and a snapshot is a row per class and currency;
  - line 424: the banks and exchanges are never a seed or a table (§3.3);
  - the rows of H-02, H-03 and H-07 (lines 518, 519 and 523): H-02 is the Home stage's spec, H-03 has no catalogs, H-07's live updates wait (§3.16).
- The work plan mirrors the board, whose cards keep their titles: §3.1 names where each card and this spec differ.

With BAR-21, BAR-23, BAR-24, BAR-25 and BAR-26, each its own part:

- `CLAUDE.md`: the `capital` and `indicators` modules, their routes and permissions, `PathIds`, `round_money` and the rule of one rounding, the jobs, the variables of §5, and `just load-dashboard`.
- The `capital` and `indicators` `README.md` files, and settings', for the moved catalogs.

## 9. Questions for the owner

The owner answered on 2026-12-17: each recommendation below is accepted.

Product choices only; the rest is decided above. Each has a recommendation, which the spec already follows.

1. **The period Home shows first.** Until the person picks another in Preferencias (BAR-97), Home shows the change over one day. Recommended: one day, as the wireframe does.
2. **What the change counts, and the tour's words.** The change is how much more or less the person has than at the close of the day before the period: money they add, a balance they raise and a buy all count, since no stage yet tells new money from gain. The wireframe's tour says «cuánto ganaste o perdiste en las últimas 24 horas», which promises a gain over a rolling day. Recommended: keep the change as §3.10 measures it and say «cuánto cambió tu capital desde el cierre de ayer», «en 7 días», «en 30 días».
3. **A currency's move counts as change.** Each day's figures are converted at that day's rate, so a person who holds pesos and looks in dollars sees a change when the peso moves, with no movement of theirs. Recommended: yes; the change in the currency they look in is real, and comparing at today's rate would hide it.
4. **Where an account's balance counts.** Every account, the cash at an exchange or a broker included, counts in Bancos. The other way counts an exchange's cash in Crypto and a broker's in Acciones. The payload's shape is the same either way. Recommended: every account in Bancos; the classes then say what is invested and what is not.
5. **50 accounts and 50 investments.** The limit is the same for Lite and Pro, and keeps Home within its budget. Recommended: 50 for everyone; a plan's own limit, if ever, comes with the Pro stage.
6. **A buy moves no account.** Recording a purchase of BTC leaves the Binance account's balance as the person set it. Linking the two would move the balance, and a person who also lowers it by hand would count it twice. Recommended: no link this stage; C-02 decides it with income and expenses. **Since 2026-12-24** (BAR-114): the owner decided that a buy asks which account the money came from and a sale where it went, an account or none, and so do a deposit and a withdrawal ([BAR-43 spec](BAR-43-capital.md) §9 Q2; ADR-0055).
7. **No accounts made from the financial profile.** Onboarding asked which banks and exchanges the person uses (BAR-96 spec §3.6); the server makes no account from it. Recommended: the app may offer them first in the + sheet; the server creates nothing on its own.
8. **The bolívar while it has no source.** If the spike finds no source of the BCV's rate, VES stays a display currency, its holdings shown apart as unconverted, and the dashboard answers no VES block. Recommended: so, rather than taking VES off the list.
9. **The classes and the kinds of account.** Crypto, stocks and bank; bank, exchange, broker and cash. Funds, pensions and property wait. Recommended: these.

## 10. Left to the plan

- The bounds of a quantity and a unit price, so that every stored figure reads back into `rust_decimal` and their product is exact to the cent, with a test of the extremes (§3.7, §11).
- How the limit of 50 holds when two creates arrive at once: a lock per person in the create's transaction, with no read of identity's table.
- The SQL of the dashboard's statements, and whether four can be fewer.
- The cursor's encoding.
- The jobs' exact times, and whether `fx_pairs` waits for the day's TRM.
- The size of a snapshot batch, measured against the 5 seconds a statement has.
- The names of the DTOs and of the document's schemas.
- The load test's data generator, and the machine it runs on.

## 11. Risks

- **The budget is not measured yet.** Two reads, one of up to four statements, within 80 ms at p95 and 200 requests a second, is a design until BAR-26's load test runs. A miss reopens §3.11, starting with a cache of the day's rates in memory.
- **A missed snapshot run** leaves a day without rows, and each change that compares with it `null` 1, 7 and 30 days later; no later run can rebuild it. `ingest_job_last_success_timestamp_seconds` of `capital_snapshots` is the alert, and the runner's catch-up at start covers a restart.
- **Stale rates.** A source down for days keeps an old rate in force, and the payload does not say how old. The jobs' metric is the alert; a later stage may show the rate's day.
- **The bolívar's source is unverified** (§3.6): Home may ship with VES unconverted (§9 Q8).
- **`numeric(38,18)` holds numbers `rust_decimal` cannot**, whose 96 bits keep about 28 digits. A quantity the database accepts but the mapper cannot read would break its investment's reads: the plan's bounds go into the CHECKs too.
- **A back-dated movement shows as recent change** (§3.9), since no snapshot is rewritten: a person who records last month's buy today sees it in today's change.
- **The nightly load test runs on a shared machine**, so its failures can be noise: a failure is read twice before it is believed.
- **Moving the catalogs to the kernel touches settings**: its behaviour must not change, and its tests must pass unchanged.

## Sources

- [ADR-0003](../adr/0003-hexagonal-layers-enforced-by-crates.md), [ADR-0004](../adr/0004-two-deployables-one-workspace.md), [ADR-0005](../adr/0005-http-contract.md), [ADR-0006](../adr/0006-errors-as-typed-results.md), [ADR-0007](../adr/0007-data-access.md), [ADR-0008](../adr/0008-money-time-and-ids.md), [ADR-0010](../adr/0010-authorisation-and-entitlements.md), [ADR-0011](../adr/0011-realtime-gateway.md), [ADR-0012](../adr/0012-outside-systems-are-ports.md), [ADR-0013](../adr/0013-ingestion-jobs.md), [ADR-0014](../adr/0014-performance-budgets.md), [ADR-0017](../adr/0017-definition-of-done.md), [ADR-0020](../adr/0020-market-data-sources.md), [ADR-0029](../adr/0029-http-contract-details.md), [ADR-0030](../adr/0030-database-foundation.md), [ADR-0035](../adr/0035-the-ingest-foundation.md), [ADR-0042](../adr/0042-fixed-codes-for-the-lists-a-person-picks-from.md), [ADR-0043](../adr/0043-valuation-conversion-and-rounding-of-money.md).
- The [foundation design](2026-11-15-barras-foundation-design.md), lines 90, 105, 107, 109, 415, 424 and 518 to 523; the [work plan](../backlog/work-plan.md), lines 41 to 47, 86 and 90 to 91; the [schema](../schema/barras-schema.md); the [performance standard](../standards/performance.md), line 33; the [module anatomy](../standards/module-anatomy.md), line 55; the [BAR-96 spec](BAR-96-onboarding-and-financial-profile.md).
- The Trello cards of BAR-21 to BAR-27, read on 2026-12-17.
- The owner's wireframe v4: Home, its tour, the + sheet, Capital and Preferencias.
