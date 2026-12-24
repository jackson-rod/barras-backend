# Contributing

How we work day to day. The rules themselves are in [CLAUDE.md](CLAUDE.md), with each area's in `.claude/rules/`, and bind every contributor, human or agent; this file is the routine around them. To set up your machine, follow [README.md](README.md).

## Tickets

- Every piece of work is a card on the Trello board BARRAS. The card number is the ticket id: card 15 is `BAR-15`, and `BAR-15` goes into the branch name and every commit subject.
- The order of work is in [`docs/backlog/work-plan.md`](docs/backlog/work-plan.md), which mirrors the board.
- Move the card as its state changes:

| Column | When |
| --- | --- |
| `EN PROCESO` | When work starts |
| `EN PRUEBA` | When it is implemented and under review, or its pull request is open |
| `APROBADA`, `PRODUCCIÓN` | Only after the owner approves or the pull request is merged; never on your own judgment |

## From ticket to code

1. The ticket's stage starts with one spec in `docs/specs/BAR-<n>-<topic>.md`, which covers each backend ticket of the stage: intent, behaviour, routes, schema changes, error codes, tests. A ticket outside the stages, such as a Foundations ticket, has its own, unless it changes docs alone.
2. The owner approves the spec.
3. An implementation plan is written from the spec, in `docs/plans/BAR-<n>-<topic>.md`.
4. The code is written test first, and `just verify` passes.
5. The pull request updates the module `README.md`, the [schema doc](docs/schema/barras-schema.md) and any ADR it touches.

What "done" means is the definition of done in [CLAUDE.md](CLAUDE.md#definition-of-done).

## Branches and commits

The full rules are in [CLAUDE.md](CLAUDE.md#git-and-pull-requests); the git hooks and CI check them.

| | Good | Bad |
| --- | --- | --- |
| Branch | `feat/BAR-15-email-sign-up` | `feature/bar-15-Email_SignUp`: `feature` is not a type, `bar` is lower case, the slug has capitals and an underscore |
| Commit subject | `feat(BAR-15): add email sign-up with a verification code` | `Added email sign-up`: no type, no ticket, starts with a capital |
| Pull request title | `feat(BAR-15): add email sign-up with a verification code` | `BAR-15 Email sign-up`: no type, the ticket is not in parentheses, the description starts with a capital |

- A pull request is merged by squash, so its title becomes the subject of the one commit that lands on `develop` and follows the commit subject rule, without the exemption of the merge and revert subjects that git and GitHub write: a revert's pull request is retitled `type(BAR-n): description`. Its description may become that commit's body, so it carries no AI attribution either.
- `git commit --fixup` is refused by the `commit-msg` hook, because a `fixup!` subject does not match the subject rule. Write an ordinary commit instead.
- A commit message, a pull request title and a pull request description never hold a marker that makes GitHub skip CI: `[skip ci]`, `[ci skip]`, `[no ci]`, `[skip actions]`, `[actions skip]` or a `skip-checks: true` trailer. The `commit-msg` hook refuses them in a commit message. CI refuses them in the pull request's title and description and in the commits of the branch, but only in a run that starts: GitHub starts none for a pull request whose head commit holds one, so there nothing but the hook refuses it. To write about one in a message, describe it in words.
- After adding or changing a dependency, refresh `Cargo.lock` with a plain `cargo build` before committing: `cargo xtask` and `cargo deny` run with `--locked`, so the hooks fail on a stale lock file.
- After adding a crate, or changing a dependency or its features, run `just hakari` and commit what it changes: `crates/workspace-hack/Cargo.toml`, the `workspace-hack` lines of the members and `Cargo.lock`. `just hakari-check`, in `just verify` and in CI, fails while either would change, and when the generated crate changes what a release build compiles: a crate to which only tests ask for more then joins `third-party` under `[traversal-excludes]` in `.config/hakari.toml`.
- After adding or changing a route, run `just openapi` and commit `openapi.json`. `just openapi-check` fails until then, in `just verify` and in CI.

## The database

The rules are in [data.md](.claude/rules/data.md), [CLAUDE.md](CLAUDE.md#data-money-and-errors) and [ADR-0030](docs/adr/0030-database-foundation.md); the [README](README.md#the-local-database) sets up the local database.

- A new migration: `just db-migrate <name>`, with a snake_case name such as `create_users`, creates `migrations/<timestamp>_<name>.sql`. Write its SQL, naming the schema of every table (`barras.users`). `just db-deploy` applies it to the database of `.env`, and `just db-status` shows what is applied and what is pending.
- Migrations are forward-only: fix a mistake with a new migration. Never edit one that has been merged: `barras-api migrate` refuses a database that ran it before the change. One you are still writing on your branch you may edit; `just db-reset` then rebuilds your local database, which ran the old text.
- After changing a query or adding a migration, run `just db-prepare` and commit what it changes in `.sqlx/`. `just db-check` fails until then, in `just verify` and in CI. Both start a throwaway Postgres of their own, so the local database may be down, but Docker must be running.
- Seeds hold local development data, in `seeds/`, named like migrations. Reference data that every environment needs goes in a migration or in its module's code, never in a seed. A seed never ends the transaction the files run in, with `COMMIT` or `ROLLBACK`: the run fails on it.

## The load smoke

One `barras-api` node must hold 10,000 websockets, and `just load-smoke` checks that it does ([ADR-0033](docs/adr/0033-realtime-gateway-protocol-and-limits.md)). It is in neither `just verify` nor a pull request's CI, which keep to their 10 minutes.

- Run it by hand before you push a change that can alter what a socket costs the node, or how the gateway opens, holds or closes one: the realtime adapter, the Valkey adapter, the HTTP adapter's stack, the wiring of `barras-api`, the testkit's websocket client, or a version of a crate under them, such as axum, tungstenite, redis-rs or tokio.
- It needs Docker running, and nothing else of the local routine: no `.env`, no `just db-up`. It starts a Valkey container and a node of its own, on a port of `127.0.0.1` the system picks: the app of `barras-api`, wired and served as the binary does, but built as an example, so with the features of the dev-dependencies, which the binary's release build leaves out. Its release build takes about a minute the first time; a run then takes a few seconds. `just load-smoke 2000` opens 2,000 websockets instead of 10,000.
- It raises its open-files limit as far as the system lets it, and refuses to start, saying how many files it needs, when that is still too few. On macOS the limit stops at `kern.maxfilesperproc`, 61,440 on the owner's machine.
- It prints a summary: the websockets opened and how long their handshakes took, the sample of user events that reached their sockets, the node's resident memory at rest and with the sockets held, and the closes after SIGTERM. It ends with `passed`, or with `failed`, each failure counted by its message and followed by the node's warnings and errors, and then exits 1.
- The plan of BAR-5 records what the owner's Apple M4 measured, in its Task 8, to compare a run with: 10,000 websockets opened in about a quarter of a second, and about 170 MiB held by the node.
- Two runs back to back both pass: the node closes every socket first, so what the closed sockets leave behind (TIME_WAIT) sits on the node's port, and the next run's ports are free.
- `.github/workflows/load-smoke.yml` runs it every night, at 04:17 UTC, and when started by hand from the repository's Actions tab. GitHub runs a scheduled workflow, and offers to start one by hand, only once its file is on the default branch. A run's log prints the runner's limits, then the summary.

## The load test of Home

`GET /api/v1/dashboard` must answer within its budget, p95 ≤ 80 ms and p99 ≤ 200 ms, with 10,000 people in Postgres and 200 requests a second, and `just load-dashboard` checks that it does ([BAR-22 spec](docs/specs/BAR-22-home.md) §3.17, [ADR-0014](docs/adr/0014-performance-budgets.md)). Like the load smoke, it is in neither `just verify` nor a pull request's CI.

- Run it by hand before you push a change that can alter what Home costs: the queries of `dashboard_repository.rs` or of the rates, the tables and the indexes under them, the use case `GetDashboard`, the bearer guard, the HTTP adapter's stack, the pools, or a version of a crate under them, such as axum, sqlx or tokio.
- It needs Docker running, with about 6 GB of disk free for its data, and nothing else of the local routine: no `.env`, no `just db-up`. It starts a Postgres container, fills it, and starts a node of its own in a second process: the app of `barras-api`, built as an example, as the load smoke's is. The container, and the data with it, is removed at the end. Stop it with Ctrl-C, which reaches both processes: a `kill` of the first alone leaves the node running.
- Everyone holds 10 accounts and 20 investments with 50 movements each; one more person stands at every limit, for the size of their answer.
- It prints a line per check, `ok` or `FAILED` with its figures, then ends with `passed`, or exits 1 saying how many failed. The times are the node's own, read from the histogram of its `/metrics`: the server time that the budget is about.
- Close what else is working on the machine first: it shares the processors with the test. A miss is read twice before it is believed, and a budget changes only through an ADR.
- `.github/workflows/load-dashboard.yml` runs it every night, at 06:17 UTC, and when started by hand from the repository's Actions tab, once its file is on the default branch.

## When a new advisory blocks

`just deny` checks the advisories in every pull request, so an advisory published today fails every pull request, yours included, until someone deals with it (ADR-0030, and the comment of `[advisories]` in `deny.toml`):

1. Fix it in a pull request of its own, usually with `cargo update -p <crate>`, which rewrites `Cargo.lock`.
2. When no fix exists, ignore it in `[advisories]` of `deny.toml`, with a reason and the date, in a pull request of its own. Ban its crate in `[bans]` with the crates that bring it as its only wrappers, so that the ignore covers no other crate.
3. The one exception is an advisory that your pull request's own new dependency brings. An ignore that matches no crate fails the check, so it cannot land first: ignore the advisory in that pull request, scoped by a ban whose only wrapper is that dependency.

sqlx-cli is a tool, not a member of the workspace, so `just deny` never reads its dependencies: it is built from the lock file it was published with. When you change its pinned version, in `just setup` and in CI, run `cargo deny check` on the lock of the new version before the change lands. ADR-0030 lists what the lock of each pinned version holds, 0.9.1 the latest, and why it is accepted. Compare too which environment variables the two versions of sqlx read, and what each does: a new one could choose the database.

## Your `.env`

- `just dev` and the `db-*` commands that connect export the variables of `.env`, your copy of `.env.example`. When `.env.example` gains a variable, add it to your `.env`: a binary refuses to start without it, naming it.
- They read `.env` line by line and never run it as a script, so a value is exported exactly as written. A line that is not blank, a `#` comment or `NAME=value` with a value as below stops them before anything runs, named by its number alone, never by its text, which may hold a password.
- The sqlx query macros read every `.env` from the crate's folder up to `/` when they compile, offline too. One that their parser cannot read fails every build, with `error reading dotenv file` and its path, not the line, and that includes a `.env` above the checkout, such as one in your home folder. Keep each line a comment or `NAME=value`, with a value of letters, digits and `. _ : / @ % + , = [ ] -` only, as `.env.example` has: a blank or an unclosed quote in a value breaks it.

## Agent skills and the quality report

The rules are in [CLAUDE.md](CLAUDE.md#agent-skills) and [ADR-0034](docs/adr/0034-agent-skills-and-local-quality-tools.md).

- An agent follows the `ub-mode` skill whenever it writes or changes code here, without being asked; `/ub-mode` runs it. The `pr` skill writes pull request descriptions, as the next section says.
- `just quality [paths…]` reports on the production code. Give it the files or folders your change touched, or nothing for the whole workspace. It runs `just test-cov` first, so Docker must be running. Its three reports:
  - crapper: the CRAP score of each function, worst first. It grows with the function's complexity and with the share of it that no test runs; `ub-mode` aims under 10.
  - dryer: the pairs of functions whose structure is alike, at 0.8 or above, closest first, with their similarity.
  - mutator: for each function, the mutants its crate's tests killed, those that survived, each a change to the code that no test noticed, and those on lines no test reaches. It leaves `crates/xtask` out.
- Nothing fails on a score until the owner sets thresholds: `just quality` exits 0 once the three reports are written, survivors included, and neither the hooks, `just verify` nor CI runs it.
- `.metrics/` holds the snapshots, and git ignores it. mutator's next run starts from them, and redoes only the functions whose text changed and the mutants not killed; deleting `.metrics/` makes the next mutation run start over.

crapper, dryer and mutator have no releases: each is pinned by commit in `tools/quality/pyproject.toml`, and `tools/quality/uv.lock` pins every Python package they need by version and hash. `just deny` never reads them, as it never reads sqlx-cli: no binary links them. To move a tool to a newer commit, read its changes since the pinned one, change its commit in `tools/quality/pyproject.toml`, move `exclude-newer` there past the newest file the new lock needs, run `uv lock` in `tools/quality/` with the git settings that `_quality-tools` in the `justfile` exports, and commit both files, in a pull request of its own. `tree-sitter-language-pack` moves to a newer version the same way, its version in `constraint-dependencies`, and only with its manifest: replace `tools/quality/parsers.json` with the `parsers.json` of that release, and give in the pull request the SHA-256 that the release shows for it; the recipes refuse to run while the two versions differ. ADR-0034 says what each pin trusts.

## Pull requests

1. Push your branch. The `pre-push` hook checks the branch name and runs `just verify`, which needs the network, and Docker running: `just db-check` and the `int_` and `e2e_` tests start Postgres containers, and the tests Valkey containers too.
2. Open the pull request against `develop`. When the branch has more than one commit, GitHub pre-fills the title from the branch name, which `cargo xtask check-pr` refuses: replace it with `type(BAR-n): description`, as in the table above. Fill in the template's sections, as `.claude/skills/pr/SKILL.md` describes: Ticket, the ticket id and its Trello card; Summary, the smallest view that makes the change clear; Evidence, before and after; Merge Danger, whether the merge is a one-way or a two-way door, and its blast radius; and the four definition of done checkboxes, each ticked only when true. The description is public, and editing it later does not erase it: Evidence never holds a token, a password, a database URL, a `.env` value or anyone's personal data. A squash merge may take the description as the commit's body, so remove the template's comments from it.
3. Move the card to `EN PRUEBA`.
4. CI runs `checks`, `test`, `build` and `image`. All four must pass. `checks` also checks the branch name, every commit message of the branch (not only the last one), and the pull request title and description. Editing the title or the description runs CI again. The README says what [each job runs](README.md#branches-pull-requests-and-ci).
5. The owner reviews and merges by squash.
6. After the owner approves or merges, the card moves on as the table under [Tickets](#tickets) says.
