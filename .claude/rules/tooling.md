---
paths:
  - "justfile"
  - "lefthook.yml"
  - "crates/xtask/**"
  - "tools/**"
  - ".config/**"
  - ".github/workflows/ci.yml"
  - "compose.yaml"
  - "clippy.toml"
  - "rust-toolchain.toml"
  - ".cargo/config.toml"
---

# Commands and layout

## Commands

| Command | What it does |
| --- | --- |
| `just` | Lists the recipes (the `default` recipe) |
| `just setup` | Fails before anything installs when uv is missing. Installs the toolchain that `rust-toolchain.toml` names, with its components (`rustup toolchain install`); installs cargo-nextest 0.9.152, cargo-deny 0.20.2, cargo-hakari 0.9.39, cargo-llvm-cov 0.9.1 and watchexec 2.8.0, then sqlx-cli 0.9.1 with Postgres support alone and its `sqlx-toml` feature, without which it refuses to run beside `sqlx.toml` (`cargo install --locked`); installs the git hooks; last, installs crapper, dryer and mutator in `tools/quality/.venv/` on Python 3.13.18, exactly as `tools/quality/uv.lock` pins them, and fetches the Rust grammar, checked against `tools/quality/parsers.json` (ADR-0034) |
| `just dev` | Fails with `copy .env.example to .env` when `.env` is missing. Otherwise exports the variables of `.env` and runs `barras-api` under watchexec, which restarts it with SIGTERM whenever a `.rs` file or a `Cargo.toml` changes. It serves while the database is down, readiness answering 503. `.env` is read line by line, never run as a script: each line is blank, a `#` comment, or `NAME=value` with a value that follows the rule of `.env.example`, exported as written; any other line fails it, named by its number alone |
| `just dev-ingest` | The same for `barras-ingest` |
| `just db-up` | Starts the local Postgres, Valkey and Mailpit: the `postgres` service of `compose.yaml` on `127.0.0.1:5433`, its `valkey` service on `127.0.0.1:6380`, and its `mailpit` service, which receives every email sent locally, SMTP on `127.0.0.1:1027` and the web UI on `127.0.0.1:8027`; it waits until each answers (`docker compose up --detach --wait`) |
| `just db-down` | Stops all three; Postgres's data stays in its volume, and Valkey and Mailpit keep none |
| `just db-migrate <name>` | Creates `migrations/<UTC timestamp>_<name>.sql` with sqlx-cli, with no script that undoes it; refuses a name that is not snake_case before any file exists |
| `just db-deploy` | `barras-api migrate` against the database of `.env`: applies the pending migrations |
| `just db-status` | sqlx-cli's `migrate info` against the `API_DATABASE_URL` of `.env`: the migrations applied, those pending, and those changed after they ran. It creates `public._sqlx_migrations` in a database that lacks it. The URL reaches sqlx-cli's environment alone, never an argument or the output. A failure shows sqlx-cli's own error text, which can name the database user, as a refused password does |
| `just db-seed` | `barras-api seed seeds` against the database of `.env`; refused unless `APP_ENV` is `local` and the database is the local one |
| `just db-reset` | `barras-api reset seeds` against the database of `.env`: drop, create, every migration, the seeds; refused unless `APP_ENV` is `local` and the database is the local one |
| `just fmt` | Formats the workspace with rustfmt |
| `just fmt-check` | Fails on unformatted code |
| `just lint` | clippy on every crate and target; any warning fails, cargo's own too (`build.warnings="deny"`), such as a member without `[lints]` or a dependency no code uses |
| `just deny` | cargo-deny: advisories, licences, bans and sources. Needs the network |
| `just check-arch` | `cargo deny check bans`, then `cargo xtask check-arch` |
| `just check-structure` | `cargo xtask check-structure`: ADRs, module crates, and the names and versions of migrations and seeds |
| `just new-module <name>` | `cargo xtask new-module <name>`, then `just hakari`: creates `crates/modules/<name>` with the files and folders of the module anatomy, a README to fill, and an example port, `ExampleSource`, and use case, `GetExample`, tested to every line, to be replaced; lists it in `members` and `default-members` of the root `Cargo.toml`, every other byte of it kept. The first crate that takes the module declares it in `[workspace.dependencies]`: cargo warns on a workspace dependency no member takes, which fails `just lint`. Refuses, writing nothing, a name that is not snake_case, a folder that exists already, and a root manifest that does not parse, lacks one of the two lists or lists the module already |
| `just hakari` | Regenerates `crates/workspace-hack` (`cargo hakari generate`) and every member's line to it (`cargo hakari manage-deps`) |
| `just hakari-check` | Reads `Cargo.lock` with `--locked`, so a stale one fails it rather than being rewritten. Fails when `crates/workspace-hack` or a member's line to it is out of step with the dependency tree, or when, on a platform of `.config/hakari.toml`, the release build of `just build` compiles a crate or a feature it would not compile without the generated crate, naming each. Writes nothing in the repository |
| `just openapi` | Rewrites `openapi.json` from `barras-api openapi`, through a temporary file, so a failed build leaves it whole |
| `just openapi-check` | `barras-api openapi --check openapi.json`: fails when the file is not the document the code generates |
| `just db-prepare` | Rewrites `.sqlx/` with `cargo sqlx prepare`, against a throwaway Postgres from the image of `compose.yaml` with every migration applied; the container is removed afterwards |
| `just db-check` | The same throwaway Postgres: fails when a migration does not apply to an empty database, when `cargo sqlx prepare --check` finds `.sqlx/` stale, or when `.sqlx/` holds a file that no query produces |
| `just test` | With cargo-nextest, every test target not named `e2e_` or `int_`, then `just test-doc`; no Docker |
| `just test-doc` | The doctests, with `cargo test --doc`: nextest does not run them, and cargo-llvm-cov cannot measure them on stable |
| `just test-int` | With cargo-nextest, the test targets named `e2e_` or `int_`; needs Docker running, for the tests that start a Postgres or a Valkey container |
| `just test-cov` | Every test once under cargo-llvm-cov, into a fresh `target/coverage/lcov.info`; fails on a `.profraw` file outside `target/`; then `cargo xtask check-coverage` holds the thresholds. It runs the `e2e_` and `int_` tests too, so it needs Docker running |
| `just test-cov-part <n>/<m>`, `just check-cov-parts <m>` | The same in CI, in parts that run at once: one part's tests and its report, in `target/coverage/parts/`; then the thresholds over the reports of all, which fails when one is missing (BAR-121 spec) |
| `just quality [paths…]` | Runs `just test-cov`, then crapper, dryer and mutator over the production sources that `test-cov` measures, or those that the given paths name or hold: the CRAP score of each function, the pairs of functions alike at 0.8 or above, and the mutants each function's tests killed, those that survived and those no test reaches. mutator leaves `crates/xtask` out and runs crate by crate, each mutant against its own crate's tests, building in `target/mutation`. The snapshots go to `.metrics/`, which git ignores. Exits 0 once the three reports are written, whatever the scores; fails on a path that holds no production source, when `test-cov` fails, or when a tool cannot run. No hook, no `just verify` and no CI job runs it (ADR-0034) |
| `just load-smoke [connections]` | The load smoke of the realtime gateway, `apps/api/examples/load_smoke.rs`, in a release build: a Valkey container of the testkit and one node of the app of `barras-api`, built as an example, which holds 10,000 websockets, or as many as given, delivers a sample of user events, has its resident memory read, and closes every socket with 1001 on SIGTERM; it prints a summary, and fails when any step did. Needs Docker running. Never in `just verify` nor a pull request's CI: `.github/workflows/load-smoke.yml` runs it every night (BAR-5 spec §3.4; ADR-0033) |
| `just load-dashboard` | The load test of Home, `apps/api/examples/load_dashboard.rs`, in a release build: a Postgres container of the testkit filled with 10,000 people and one more at every limit, part of whose investments follow the listed cryptos, with their quotes and bars, and one node of the app of `barras-api`, built as an example, in a process of its own; it sends `GET /api/v1/dashboard` 200 times a second for a minute, then fails unless every answer is a 200, the node's own histogram holds the budget, p95 ≤ 80 ms and p99 ≤ 200 ms, the investments that follow a crypto answer `valuedBy` `market`, the activity holds movements, transactions and transfers, and the largest person's answer is at most 64 KB compressed. Needs Docker running and about 8 GB of its disk. Never in `just verify` nor a pull request's CI: `.github/workflows/load-dashboard.yml` runs it every night (BAR-22 spec §3.17; BAR-36 plan, task 6; ADR-0014) |
| `just build` | Release build of the workspace without `barras-testkit` and `xtask`, which only the tests and the checks use: cargo unifies the features of every package it builds, so the testkit's would reach the binaries (ADR-0030). A plain `cargo build` leaves them out too: they are not among the `default-members` of the root `Cargo.toml` |
| `just infra-check` | `infra/check.sh`: fails when a file of `infra/` that git tracks, or would track as not ignored, names `cluster_name`, the setting by which the local-database guard knows the local Postgres (ADR-0030); when `infra/staging/compose.yaml` runs another image of Postgres or Valkey than the root `compose.yaml`, so than the tests; or when that file, or the Caddyfile, is not valid, or the Caddyfile is not formatted. Needs Docker running, for the pinned Caddy image. Reads no secret |
| `just verify` | `check-arch`, `check-structure`, `hakari-check`, `fmt-check`, `deny`, `infra-check`, `lint`, `openapi-check`, `db-check`, `test-cov`, `test-doc`, `build`, in that order, which is CI's: the first five compile no member, so they read the workspace before any build script of the change runs. It needs Docker running, for `infra-check`, `db-check` and `test-cov`. It is what CI runs, with the tests in parts, apart from the branch, commit and pull request checks, the tree check and the `image` and `deploy-staging` jobs |

- `cargo xtask` subcommands: `check-branch [name]`, `check-commit-msg <file>`, `check-commits <range>`, `check-pr <file>`, `check-arch`, `check-structure`, `check-coverage <lcov-file> [workspace-root]` and `new-module <name> [workspace-root]`, whose root is this repository unless a test gives another. Each exits 1 with one line per problem on standard error, and 2 on a command line it does not know; `check-coverage` also prints each crate's figure, and `new-module` each file it wrote.
- The `db-*` commands that connect (`db-deploy`, `db-status`, `db-seed`, `db-reset`) read their database from `.env`, as `just dev` does, so they act on whatever database it names; `barras-api seed` and `reset` refuse one that is not the local one (ADR-0030). `db-prepare` and `db-check` never use the database of `.env`: each starts a throwaway Postgres of its own, labelled `barras-throwaway=1`.

## Repository layout

```
Cargo.toml              workspace; [workspace.dependencies] pins each version once; [workspace.lints]; edition 2024
Cargo.lock              committed; the checks and builds run with --locked
rust-toolchain.toml     Rust 1.100.0 with rustfmt, clippy and llvm-tools
clippy.toml             test exemptions and disallowed methods
deny.toml               cargo-deny: licences, advisories, sources, and the bans that guard the layers
justfile                every command
lefthook.yml            git hooks
openapi.json            the OpenAPI document, written by `just openapi`: the contract with the app
compose.yaml            the local Postgres, on 127.0.0.1:5433, Valkey, on 127.0.0.1:6380, and Mailpit, SMTP on
                        127.0.0.1:1027 and its web UI on 127.0.0.1:8027
Dockerfile              the images of barras-api and barras-ingest, the targets `api` and `ingest`
.dockerignore           what the image build may read, and nothing else
sqlx.toml               sqlx-cli's name for the history table, public._sqlx_migrations
.env.example            every variable the binaries read, with a value for a developer machine
.cargo/config.toml      the `cargo xtask` alias; SQLX_OFFLINE=true for every cargo command
.claude/rules/          the rules of each area, loaded by path (ADR-0053)
.claude/skills/         the agent skills ub-mode and pr, each with its licence and credits
.config/
  hakari.toml           how cargo-hakari generates crates/workspace-hack
  nextest.toml          the time limit of a test
.github/
  workflows/ci.yml      CI: the checks, the tests, the build and the images of every pull request and push
  workflows/load-smoke.yml
                        the load smoke, every night and by hand
  workflows/load-dashboard.yml
                        the load test of Home, every night and by hand
  workflows/deploy-staging.yml
                        the deploy of staging, which ci.yml calls on a push to develop, and its
                        rollback, by hand
  pull_request_template.md
apps/
  api/                  binary barras-api: composition root only; examples/load_smoke.rs, the load smoke,
                        and examples/load_dashboard.rs, the load test of Home
  ingest/               binary barras-ingest: composition root only; benches/trend_scores.rs, the
                        benchmark of the trends' ranking
crates/
  kernel/               shared kernel: AppError, ErrorKind, Money, `round_money`, Currency, ids, Page
                        and Cursor, Entitlements, the permission catalog, Clock port, the Bogotá
                        day, the fixed codes, the institutions, the list of currencies and
                        `both`, two reads at once
  bootstrap/            the start-up the binaries share: configuration, logs, panic hook, runtime,
                        shutdown signal, failures told on standard error
  modules/<module>/     one crate per bounded context: domain, ports and use cases
  adapters/
    postgres/           sqlx: the pools and their checks, the embedded migrations, seed, reset and the
                        local-database guard; the repositories and mappers from the first table; the
                        jobs' advisory locks and the record of their runs, `ingest_runs`
    http/               axum: routers, DTOs, extractors, the bearer guard, envelope, error mapping,
                        OpenAPI, health, internal port, metrics, server; the test client behind the
                        `testing` feature
    realtime/           the websocket gateway: handshake, channels, coalescing, replay, the close on
                        shutdown, the schemas of its frames; the ports it declares
    redis/              Valkey: pub/sub, the cache of latest quotes, the capped streams that replay user
                        events, the rate limiter; the email codes' challenges, the nonces, the
                        passkeys' ceremonies and the sign-in limits
    providers/          outbound clients, each built from one template: exchanges, feeds, DANE, the key
                        sets of Apple and Google, Expo's push service, store, model; the SMTP mailer;
                        the sample provider behind the `testing` feature
    jobs/               the job runner of barras-ingest: schedules, a lock per run, retries, catch-up,
                        feeds, the record of each run, the shutdown; the ports it declares
    crypto/             the access tokens, signed and verified on jsonwebtoken; Apple's and Google's ID
                        tokens, verified against their key sets; the email codes and refresh tokens,
                        drawn and digested on ring; the passkeys, verified on webauthn-rs; test keys
                        and a passkey's authenticator in software behind `testing`
  testkit/              test-only helpers: a Postgres, a Valkey and a Mailpit container per test, plain or over TLS,
                        `TestAuthority` for the TLS ones, the websocket client, the process helper, the
                        env file reader, `RecordedSource` and `RecordedStream` for the providers' contract tests; fixtures,
                        fakes
  workspace-hack/       generated by cargo-hakari: unifies the features of third-party crates; holds no code
  xtask/                repository checks: architecture, structure, coverage, commit and branch names;
                        the module generator of `just new-module` and its templates
migrations/             plain SQL migrations (sqlx), forward-only, embedded in barras-adapter-postgres
.sqlx/                  offline query metadata, committed
seeds/                  local development data in SQL files
tools/quality/          the pinned environment of crapper, dryer and mutator: pyproject.toml, uv.lock,
                        .python-version, and parsers.json, the manifest of the grammars
infra/                  staging's machine, checked by `just infra-check`; no domain, account or address is
                        named in it
  README.md             the owner's guide: bringing staging up, the rollback, the secrets, the restore
  check.sh              what `just infra-check` runs
  staging/              compose.yaml, its services; caddy/, the proxy; sql/roles.sql, the database's
                        roles; setup.sh, secrets.sh, deploy.sh and backup.sh, which run on the machine;
                        system/, what setup.sh installs for sshd, sudo, systemd, journald and apt
docs/                   the plan: specs, plans, ADRs, standards, schema, analysis, backlog
  glossary.md           the domain terms, each with its meaning and its source
```
