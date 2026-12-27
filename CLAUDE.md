# Working rules

These rules bind every contributor, human or agent. They restate the accepted ADRs in [`docs/adr/`](docs/adr/README.md), the foundation design ([the spec](docs/specs/2026-11-15-barras-foundation-design.md)) and the checks this repository runs. Most rules cite their source in parentheses: the ADR they restate, a section of the spec or a standard, or the check that enforces them. When a rule here and an ADR disagree, the ADR wins, and this file is fixed in the same pull request. Everything in this repository is in English: code, comments, commits, pull requests and docs (ADR-0018).

This file is what every change needs. Each area's rules are in `.claude/rules/`, listed in [Rules by area](#rules-by-area), and bind as much as these (ADR-0053).

## Rules by area

Before you plan or change an area, read its file in `.claude/rules/`, unless it is already in front of you. A session loads one by itself only when it reads or writes a file of that area: not on every shell command, and not in a copy of the repository. Whoever hands work to a subagent or a reviewer names the files that apply.

| Area | Read | When you touch |
| --- | --- | --- |
| Modules, ports and errors | `modules.md` | a module, the kernel, a port or an error |
| Crates and dependencies | `dependencies.md` | a `Cargo.toml`, `deny.toml`, a new crate or library |
| The HTTP adapter | `http.md` | a route, a DTO, the envelope, validation, the bearer guard, `openapi.json` |
| Data access | `data.md` | a query, a repository, a migration, a seed |
| Valkey | `valkey.md` | the Valkey adapter, a key or a channel |
| Outside systems | `providers.md` | an outside source, email, a recorded source |
| The job runner | `jobs.md` | a scheduled job or a feed |
| The realtime gateway | `realtime.md` | the websocket gateway, a frame, an event |
| Wiring of barras-api | `wiring.md` | `build_app` and its `Dependencies` |
| Logs, health and metrics | `observability.md` | a log line, a health probe, a metric |
| Configuration | `configuration.md` | a variable, a secret, a database or Valkey URL, the shutdown |
| Tests | `testing.md` | a test, a container, the testkit, a benchmark |
| Coverage | `coverage.md` | where test code may live, the coverage check |
| Identity | `identity.md` | sign-in, sessions, passkeys, permissions, account deletion |
| Settings and push notifications | `settings.md` | settings, push notifications, `notify` |
| Capital | `capital.md` | accounts, investments, Home, snapshots |
| Pro | `billing.md` | subscriptions, RevenueCat, its webhook |
| Budgets | `budgets.md` | budgets, progress |
| Goals | `goals.md` | goals, contributions |
| Markets and trends | `markets.md` | instruments, quotes, bars, trends, favourites |
| News | `news.md` | headlines |
| Official figures, bank rates and exchange rates | `indicators.md` | official figures, bank rates, exchange rates |
| Commands and layout | `tooling.md` | a recipe, a hook, `xtask`, the full layout |
| Images, staging and the deploy | `staging.md` | `infra/`, the images, the workflows |
| Decision records | `decisions.md` | an ADR |

A new rule goes in its area's file, and here only when every change needs it. This file and each of those stay under 20,000 bytes (ADR-0053).

## What this repository is

- The backend of Barras, a mobile app with which people in Colombia organize their personal finances: accounts, spending, budgets, goals and, for those who have them, investments. It also shows prices, official figures and headlines. The app lives in the separate repository `barras-frontend`; the committed `openapi.json` is the contract between the two (ADR-0002).
- One Cargo workspace builds two binaries, each a composition root only, under `apps/` (ADR-0004):
  - `barras-api`: axum. HTTP under `/api/v1` and the websocket gateway in one process. Stateless, so it scales horizontally.
  - `barras-ingest`: the long-lived feed connections and the scheduled jobs that talk to outside sources.
  - The chatbot runs inside `barras-api` and reaches the language model through a port.
- Each app has a library target, and its `main.rs` only hands it the command line, so the tests reach the same code as the binary. Both build and run only on Unix: they stop on SIGTERM and SIGINT (ADR-0026).

```
app ⇄ barras-api ⇄ Postgres 18 (schema `barras`)
          ▲
        Valkey 9 (live ticks, latest-quote cache, replay buffer, rate limits)
          ▲
     barras-ingest ⇄ Bitstamp, El Espectador, datos.gov.co, open.er-api.com, the OECD, equities vendor
```

Valkey 9, the BSD-licensed fork of Redis, takes the place of Redis 8, which the design first named (ADR-0032).

**Performance is the product** (ADR-0014; details in [`docs/standards/performance.md`](docs/standards/performance.md)):

- Home loads in one request: `GET /api/v1/dashboard` returns everything the screen needs.
- One query per read model, or an explicit batch. Never one query per row.
- Nothing builds a multi-megabyte JSON in a request. Exports stream.
- Server time: `GET /api/v1/dashboard` p95 ≤ 80 ms and p99 ≤ 200 ms; any other read p95 ≤ 150 ms; any write p95 ≤ 200 ms.
- Response body ≤ 64 KB compressed. Tick from source to phone p95 ≤ 1 s.
- Feedback loop: incremental `cargo check` after a one-line change in a module ≤ 5 s; `just test` ≤ 30 s; `just verify` and CI ≤ 10 min.

**Never ship** what makes Barras a failure even if it works (spec §2):

- A suggestion or a chatbot answer that reads as advice tailored to the user (ADR-0022).
- News article text (ADR-0021).
- Money as a floating-point number (ADR-0008).
- Pro unlocked by the app alone, without the server agreeing (ADR-0010).
- A slow Home screen or a multi-megabyte JSON response (ADR-0014).
- A split into more services before a measured need (ADR-0004).

**Where the plan lives:**

- [`docs/README.md`](docs/README.md) is the plan; start there. It links the spec, the [ADR index](docs/adr/README.md), the standards in `docs/standards/`, the [schema](docs/schema/barras-schema.md) and the [work plan](docs/backlog/work-plan.md), which mirrors the Trello board BARRAS.
- Work starts with a spec in `docs/specs/BAR-<n>-<topic>.md`: one per stage of the work plan, on the stage's spec card, covering every backend ticket of the stage and governing its contract; a ticket outside the nine stages, such as a Foundations ticket, has its own, unless it changes docs alone. No code before the owner approves it (spec §12). Each ticket's implementation plan is `docs/plans/BAR-<n>-<topic>.md` (BAR-3 spec §3.5).
- [`docs/glossary.md`](docs/glossary.md) defines the domain terms that the code, the specs and the pull requests use, each with its source. A change that brings a new domain term adds it there in the same pull request (ADR-0034).

## Commands

Every command runs from the repository root through `just`.

| Command | What it does |
| --- | --- |
| `just setup` | Installs the toolchain, the pinned tools and the git hooks |
| `just db-up`, `just db-deploy`, `just db-seed` | Start the local services; apply the migrations; load the demo data |
| `just dev`, `just dev-ingest` | Run `barras-api` or `barras-ingest`, restarted on each change |
| `just test`, `just test-int` | The tests without Docker; the `e2e_` and `int_` ones, with it |
| `just openapi`, `just db-prepare`, `just hakari` | Regenerate what is committed: after a route, a query or migration, or a dependency changes |
| `just quality <paths>` | CRAP, duplicates and mutants of the paths of the change |
| `just verify` | Everything CI runs; needs Docker |

`tooling.md` describes every recipe.

Git hooks (lefthook, installed by `just setup`; ADR-0018): `pre-commit` runs `just fmt-check`, `just lint`, `just check-arch` and `just check-structure`; `commit-msg` runs `cargo xtask check-commit-msg`; `pre-push` runs `cargo xtask check-branch` and `just verify`, so it needs the network, for `just deny`, Docker running, and every tool `just setup` installs but the quality tools of `just quality`. Never bypass them: `--no-verify` is not allowed, and neither is `LEFTHOOK=0`, which turns lefthook off.

## Repository layout

- `apps/api`, `apps/ingest`: the binaries, composition roots only. `crates/kernel`: the shared kernel. `crates/bootstrap`: the binaries' start-up. `crates/modules/<module>`: domain, ports and use cases. `crates/adapters/<name>`: one technology each. `crates/testkit`, `crates/xtask`: the tests' helpers and the checks.
- `migrations/`, `seeds/`, `.sqlx/`: the database. `openapi.json`: the contract with the app. `infra/`: staging. `docs/`: the plan.
- Modules: `identity`, `settings`, `billing`, `capital`, `budgets`, `goals`, `markets`, `news`, `indicators`, `assistant` (spec §6.2).

## Module anatomy

- A module depends on the kernel alone, an adapter on the kernel and the modules, and only an app joins them ([module anatomy](docs/standards/module-anatomy.md); `modules.md`, `dependencies.md`).

Reject on sight: a framework type in a module crate; a database row type in a use case signature; a handler calling a repository; a module depending on another module; `unwrap`, `expect` or `panic!` outside tests (ADR-0003, ADR-0006).

## Data, money and errors

- An answer's `message` never contains SQL, stack traces, tokens or another user's data. A 5xx answers with a generic message; the detail goes to the logs (ADR-0005).

- The `Display` of a module error never interpolates a source or a value the caller sent: a 4xx body carries it verbatim. A 5xx answers a generic message and logs the error with its chain of sources (ADR-0029).
- Never swallow an error. Handle it, wrap it with its source, or return it (ADR-0006).

- Migrations are forward-only: no script undoes one. Fix a mistake with a new migration, and never edit one that has been merged: `barras-api migrate`, the deploy step, applies nothing when its history holds a migration changed since it ran, missing from the binary, or recorded as failed. A change that would break the running code goes in two releases: expand, adding the new shape and keeping the old, then contract, removing the old (ADR-0030).

- Money is `rust_decimal::Decimal` in Rust and `numeric` in Postgres, always with its currency. Fiat uses `numeric(20,2)`; quantities use `numeric(38,18)` (ADR-0008).
- Money has one rounding: to 2 decimals, half away from zero, as Postgres's `round(numeric, 2)` does. In Rust it goes through the kernel's `round_money` alone; clippy refuses `Decimal::round_dp` and `Decimal::round`, whose ties go to the even digit (BAR-22 spec §3.8; `clippy.toml`).
- Timestamps are `timestamptz` in UTC. The user's time zone applies only when presenting or grouping, such as a budget's month (ADR-0008).
- Ids are UUID version 7 (ADR-0008).

- Never log credentials, tokens or request bodies (ADR-0015). Nor an email address, or a person's name, phone number or device name (BAR-96 spec §3.4; `identity.md`, `providers.md`). The request log records the method, the route template (or `unmatched`), the request id, the status and the duration, never a header, the query string or the body (ADR-0029).

- A panic message never formats a value the caller sent: every panic is logged with its payload, by the panic hook and, for a handler's, in the detail of `request failed` (ADR-0026, ADR-0029).

## Sources and suggestions

- Sources are those of ADR-0051, which supersedes ADR-0050 for crypto: Bitstamp for crypto, El Espectador for headlines, datos.gov.co and open.er-api.com for the rates, datos.gov.co for the banks' rates too, and DANE's figures through the OECD. Colombian stocks are end-of-day only until a licence is bought. Yahoo is not used (ADR-0051).

- Suggestions are informational, the same for every user, and carry the disclaimer. The chatbot never recommends buying or selling. Lite sees the top 8 suggestions and the 8 latest headlines; Pro sees at most 50 suggestions and every headline (ADR-0021, ADR-0022; BAR-32 spec §3.11).

## Agent skills

- `.claude/skills/` holds two skills, which a session in this repository lists (ADR-0034):
  - `ub-mode`, adapted from Robert C. Martin's: how to make a change. First make it work, then make it right, and follow practice.
  - `pr`, adapted from Matt Pocock's: how to write a pull request's description.
- `ub-mode` applies whenever an agent writes or changes code here, without being asked, and runs on `/ub-mode` (ADR-0034).
- The `pr` skill writes every pull request description, on the template, `.github/pull_request_template.md`, and runs `cargo xtask check-pr` on the title and the description before the owner sees them (ADR-0034).
- Where a skill and this file, an ADR or a check differ, the repository wins (ADR-0034).
- `ub-mode`'s figures, a CRAP score under 10, no duplicate pair at 0.8 or above and no surviving mutant, are targets for the code an agent writes or changes, measured with `just quality` and the paths of the change. They are not gates: nothing fails on a score until the owner sets thresholds (ADR-0034).
- crapper, dryer and mutator run only through `just quality`, never by hand: the recipe names the production files, keeps mutants off the target folder of other builds, and points the grammars at the committed manifest (ADR-0034).
- Each skill's folder holds its `LICENSE` and a `CREDITS.md` that names its source, its commit and what was adapted. A copy of a skill takes both with it: the MIT licence asks that its notice travel with every copy (ADR-0034).

## Definition of done

A change is done only when the same pull request contains (ADR-0017):

1. **Tests per layer.** Domain types tested directly. Use cases with fake ports. Mappers round trip in both directions. Routes through e2e tests against the real app. Every adapter to an outside system with a contract test. Errors asserted by `code`, never by message.
2. **OpenAPI metadata on every route**, including the error codes it can return and the permission and plan feature it needs.
3. **Docs.** The module `README.md` is current. A new or changed decision is an ADR, listed in the index.
4. **`just verify` is green** locally and in CI.

- The pull request template, `.github/pull_request_template.md`, carries the sections Ticket, Summary, Evidence and Merge Danger, then the four items as checkboxes; a test in `crates/xtask/tests/pr_text.rs` pins them (ADR-0034).
- Coverage: at least 95% of the production lines of the kernel and of each module, and 85% of all (`coverage.md`).

## Code style

- Follow [`docs/standards/code-standard.md`](docs/standards/code-standard.md): comments, duplication, naming, size, error handling. Where it and the module anatomy disagree on structure or naming, the module anatomy wins (spec §9).
- Comment why, never what (code standard).
- `unsafe` is forbidden (`unsafe_code = "forbid"` in `Cargo.toml`; spec §9).
- clippy runs with zero warnings. It denies `unwrap`, `expect`, `panic!`, `dbg!` and printing to stdout or stderr outside tests, and `todo!`, `unimplemented!` and reading the environment with `std::env::var`, `var_os`, `vars` or `vars_os` everywhere (`[workspace.lints]`, `clippy.toml`; spec §9).

- No `#[allow]` without the reason on the same line, as in `#![allow(clippy::print_stdout, clippy::print_stderr)] // a CLI: its output is the product` (spec §9).

- Files are snake_case (spec §9). Format with `just fmt`.

## Git and pull requests

- Every change belongs to a ticket on the Trello board BARRAS. The card number is the ticket id `BAR-<n>`. One ticket per branch (ADR-0018).
- **Branch:** from `develop`, named `type/BAR-<n>-short-slug`, at most 50 characters. The slug is lower-case letters and digits in words joined by single hyphens. Types: `feat`, `fix`, `refactor`, `perf`, `test`, `docs`, `chore`, `ci`, `build`. `main`, `develop` and a detached `HEAD` pass the check. A `HEAD` given as the name is refused: a remote can hold a branch named `HEAD`, so `check-branch HEAD` would let one through (ADR-0018; `cargo xtask check-branch` in `pre-push` and CI).
- **Commit subject:** `type(BAR-<n>): short description starting in lower case`, at most 100 characters, with the same types. Only the merge and revert subjects that git and GitHub write are exempt: `Merge pull request #<n> from …`, `Merge branch '…'…`, `Merge remote-tracking branch '…'…`, `Merge tag '…'…`, `Merge <hex> into <hex>` and `Revert "…"…` (ADR-0018; `cargo xtask check-commit-msg` in `commit-msg`, `cargo xtask check-commits` on every commit of a pull request in CI).
- **No AI attribution** in commits or pull requests: no trailer that credits an AI tool (`Co-authored-by:`, `Signed-off-by:`, `Generated-by:`, `Assisted-by:`, in any case, with any dash, an underscore or a space between its words, spaces before its colon, plain or fullwidth, and after a quote's `>` or a list mark too, one letter or a roman numeral such as `a)` or `iv.` included), no "Generated with", "Generated by", "Made with" or "Made by" line that names one, with any space between the two words, and `with` or `by` as a whole word: "Made without" begins no such line, no link to an AI tool's session (ADR-0018). The `commit-msg` hook and CI catch the patterns and the tool names listed in `crates/xtask/src/git_rules.rs`, each as a whole word: "precursor" passes, and so does a person's name that holds a listed one inside it, while a name followed by digits does not. Review catches the rest, such as a name glued inside a made-up word.
- **No skip-CI marker** in a commit message or in a pull request's title or description: `[skip ci]`, `[ci skip]`, `[no ci]`, `[skip actions]` and `[actions skip]`, in any case and with any spaces inside the brackets, and a `skip-checks: true` trailer wherever it stands. The `commit-msg` hook reads the whole file git hands it for them, the lines that start with `#` and those from git's scissors line on included: `git commit -m` keeps them all in the commit, and nothing in the file tells them from a `git commit -v` diff, so that command fails when its diff shows a marker. GitHub would start no CI run, so no check would see the change (ADR-0018; `check-commit-msg`, `check-commits`, `check-pr`).
- Pull requests target `develop`. `main` and `develop` are protected: no direct push, no force push. Merge only when the checks pass; GitHub enforces that only once `checks`, `test` and `build` are required status checks on both branches, an open owner decision. The owner merges, by squash (ADR-0018, ADR-0025).
- **Pull request title and description:** a squash merge makes the title the subject of the commit on `develop` and may take the description as its body. So the title follows the commit subject rule, without the exemption of the merge and revert subjects that git and GitHub write: a revert's pull request is retitled `type(BAR-<n>): …`. The description follows the attribution and skip-CI rules. GitHub pre-fills the title from the branch name when the branch has more than one commit: replace it. CI checks both on every pull request, and again when either is edited (ADR-0025; `cargo xtask check-pr` in CI).
- Agents never push, open pull requests or touch production unless the owner asks in that conversation (ADR-0018).
- **Move the ticket's card as its state changes** (set by the owner; ADR-0025):
  - `EN PROCESO` when work starts.
  - `EN PRUEBA` when it is implemented and under review, or its pull request is open.
  - `APROBADA` and `PRODUCCIÓN` only after the owner approves or the pull request is merged, never on the contributor's own judgment.

## When something is not covered

- Read the ADR for the area. If the decision does not exist, stop and ask, or propose an ADR. Do not invent a new pattern in one module (ADR-0001).

- A decision changes only through a new ADR. The old one gets `Superseded by ADR-NNNN`, and its Decision is not rewritten (ADR-0001).
- `decisions.md` says how to write an ADR.
