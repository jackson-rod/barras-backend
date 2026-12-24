# BAR-110: CLAUDE.md becomes a short index, with rules by path

Date: 2026-12-23. Status: approved by the owner on 2026-12-23, on the condition that nothing important is given up (§3.1).

Ticket: BAR-110 (F-25), <https://trello.com/c/EYIBlGbN>. Changes docs alone: no code, no check, no route.

**Call** marks a decision of this spec for the owner to confirm; approving the spec accepts them.

## 1. Intent

An agent session loads `CLAUDE.md` whole when it starts, again after each compaction, and again in most subagents. The file was 27,450 bytes on 2026-11-15 and is 169,792 today, in 294 blocks of rules. After this ticket a session starts with what every change needs, and gets an area's rules when it works in that area. No rule is lost and none is weakened. The move adds a few lines: pointers from one area to another, and one sentence in `CLAUDE.md` that gathers the personal data no log may hold.

## 2. What was measured (2026-12-23)

**Tokens at the start.** Two copies of the repository at `a38fa46`, the same one-word request, no tool used, the sum of the input tokens reported:

| `CLAUDE.md` | Tokens at the start |
| --- | --- |
| today's | 110,479 |
| one line | 44,023 |

So the file costs about 66,000 tokens, 60% of the start. The rest is the tool's own and the user's settings, which this ticket does not touch.

**When a rule by path loads.** In a throwaway project, with a hook that logs each instruction file loaded:

| Action on a file the rule names | Loads |
| --- | --- |
| Read, whole or a part; creating a file; the same inside a subagent | yes |
| A rule in a subfolder of `.claude/rules/`; a pattern with `{a,b}` and `**` | yes |
| A second file of the same area in one session | not again |
| After a compaction, on the next read | yes, again |
| `cat` or `sed -n` in the shell | yes |
| `cat` or `head` when a local tool rewrites the command; `grep` | **no** |
| Reading a copy of the repository in another folder, as the reviews at the end of a ticket do | **no** |

The last two rows are why the index also names each rules file (§3.2).

**What a whole ticket would load.** Applying the final `paths` to the files of merged pull requests, if one session touched them all, `CLAUDE.md` included:

| Ticket | Bytes of rules, of 169,792 today |
| --- | --- |
| BAR-113, the testkit alone | 30,601 |
| BAR-37 | 121,746 |
| BAR-39 | 125,450 |
| BAR-38 | 140,328 |

A ticket that crosses every layer still meets most rules, a few at a time. The gain is in every start, every compaction and every subagent with a narrow task.

## 3. Design

### 3.1 `CLAUDE.md`, the index

At most 20,000 bytes. It keeps, whole: what the repository is, the performance budgets, the never-ship list, where the plan lives, the git hooks, the modules' list, "reject on sight", the sources and the rule of suggestions, agent skills, definition of done, code style, git and pull requests, and when something is not covered. On the owner's condition it also keeps, whole, the rules that guard data and money: what never reaches a log or a message, errors, money, time and ids, and forward-only migrations.

It gains three short texts: a table of the everyday commands, a layout of the top folders with the layers in a few lines, and the index of §3.2. Each heading that another document links to stays, or the link is updated: `CONTRIBUTING.md` and `README.md` link to `#commands`, `#data-access`, `#module-anatomy`, `#agent-skills`, `#definition-of-done` and `#git-and-pull-requests`.

### 3.2 The index of areas

One row per rules file: the area, the file, and when to read it. Above it, one instruction: before planning or changing an area, read its rules file unless it was already loaded; and whoever hands work to a subagent or a reviewer names the files that apply.

### 3.3 `.claude/rules/`, one file per area

- Each starts with `paths`, the patterns of the files it is for, chosen by where the rule is needed.
- Each stays under 20,000 bytes. The tool cuts a longer file at 40,000 characters without failing.
- The text moves as it is, with its citations. Rewriting 170 KB would make "none is lost" impossible to check.

### 3.4 Links instead of copies (**Call**)

The card asks that a rule an ADR or a standard already states become a link. A link is not loaded, so a rule behind one is a rule an agent may not see. So only text that a standard repeats becomes a link: the module tree and the dependency table, both in `docs/standards/module-anatomy.md`, whose table is first brought up to date: two of its rows were older than those of `CLAUDE.md`. Every other rule moves whole and keeps citing its ADR.

### 3.5 Where a new rule goes (**Call**)

ADR-0053 records the decision: a new rule goes in its area's file, and in `CLAUDE.md` only when every change needs it; the limits are the 20,000 bytes above. An ADR still outranks both. No check enforces the limits: this ticket changes no code, and review holds them.

### 3.6 Not chosen

- **A `CLAUDE.md` in each folder.** It loads the same way, but the rules of one area live in up to five crates, so they would be split or copied.
- **Imports from `CLAUDE.md`.** They load at the start, all of them: nothing is saved.
- **Rules in `docs/`, with links alone.** Nothing would load by itself.

## 4. Where each rule goes

Sections are those of today's file. Sizes are the text as first split, before the links of §3.4 and the rules that §3.1 keeps in `CLAUDE.md`. Four small groups went elsewhere in the move: how to write an ADR to `decisions.md`, which loads with `docs/adr/**`; the benchmarks and clippy's exemption for tests to `testing.md`; the workspace lints to `dependencies.md`. The reviews widened several patterns to the files that need a rule outside its area's folders; the `paths` of each file are the final word.

| File | Takes | Bytes | Loads with |
| --- | --- | --- | --- |
| `CLAUDE.md` | the parts of §3.1 | 15,109, plus the new texts | every session |
| `tooling.md` | Commands: the full table, `xtask`, the `db-*` note; Repository layout: the full tree | 17,254 | `justfile`, `lefthook.yml`, `crates/xtask/**`, `tools/**`, `.config/**`, `ci.yml` |
| `staging.md` | Commands: images, staging, the deploy, `roles.sql` | 4,011 | `infra/**`, `Dockerfile`, `.dockerignore`, `.github/workflows/**` |
| `modules.md` | Module anatomy; Ports and wiring; Errors | 5,254 | `crates/modules/**`, `crates/kernel/**` |
| `dependencies.md` | Dependency rule; Adding a crate or a dependency | 13,689 | every `Cargo.toml`, `deny.toml`, `.config/hakari.toml`, `crates/workspace-hack/**` |
| `http.md` | Contract with the app, but its areas' routes; Validation; the bearer header and guard | 15,463 | `crates/adapters/http/**`, `openapi.json` |
| `data.md` | Data access | 4,490 | `crates/adapters/postgres/**`, `migrations/**`, `seeds/**`, `.sqlx/**`, `sqlx.toml` |
| `valkey.md` | Valkey, but identity's three stores | 3,007 | `crates/adapters/redis/**` |
| `providers.md` | Outside systems: the port rule, the template, streams, email | 9,521 | `crates/adapters/providers/**` |
| `jobs.md` | Outside systems: the runner, schedules, locks, retries, feeds | 3,784 | `crates/adapters/jobs/**`, ingest's `runner.rs` and `lib.rs` |
| `realtime.md` | Realtime, but `build_app` | 7,335 | `crates/adapters/realtime/**`, the api's `realtime.rs` |
| `wiring.md` | Realtime: `build_app` and `Dependencies` | 3,629 | the api's `lib.rs` and `main.rs` |
| `observability.md` | Logging, health, metrics | 4,948 | `crates/bootstrap/**`, every `metrics.rs`, the HTTP adapter's `health/` |
| `configuration.md` | The variables, secrets, URLs, shutdown | 12,802 | both `config.rs`, `.env.example`, `crates/bootstrap/**`, `infra/staging/**` |
| `testing.md` | Test tiers | 9,826 | every `tests/` and `examples/`, `crates/testkit/**` |
| `coverage.md` | Coverage | 2,408 | the coverage check of `xtask` |
| `identity.md` | Authentication and authorisation, but the guard; identity's Valkey stores; key sets; the security events and the deletion trail; the purge job | 15,182 | identity's module and its folders in the adapters, `crates/adapters/crypto/**`, its files in the apps |
| `settings.md` | Push notifications, `notify`, the push tokens' job | 3,762 | the same, for settings |
| `capital.md` | The market value of investments; the snapshots' job | 1,699 | the same, for capital |
| `markets.md` | The routes of markets, trends and favourites; the feed, bars and trends jobs | 7,547 | the same, for markets, and the Bitstamp provider |
| `news.md` | The headlines' route, provider, rule and job | 3,079 | the same, for news |
| `indicators.md` | The routes of figures and bank rates, their providers, and the jobs of rates and figures | 5,431 | the same, for indicators and its providers |

`CLAUDE.md` keeps one line of the coverage bars, since they bind every change.

## 5. Checks

- **Nothing lost.** A throwaway script compares today's `CLAUDE.md` at `a38fa46` with the result: each non-blank line is in `CLAUDE.md` or in a rules file. The pull request lists every line that is not, with the standard that states it.
- **Every pattern works.** Each one matches at least one tracked file, and every source under `apps/` and `crates/` loads at least one rules file.
- **It loads.** In a new session `CLAUDE.md` alone loads at the start; then one file read per area loads that area's rules.
- **Tokens before and after,** measured as in §2, in the pull request. Expected: from 110,479 to about 52,000.
- `just verify` is green. No check or test reads `CLAUDE.md`, so it proves only that nothing else broke.

## 6. Other documents

`CONTRIBUTING.md`, `README.md` and ADR-0053 with its row in the index. ADRs, plans and older specs that mention `CLAUDE.md` keep their text.
