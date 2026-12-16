# Working rules

These rules bind every contributor, human or agent. They restate the accepted ADRs in [`docs/adr/`](docs/adr/README.md), the foundation design ([the spec](docs/specs/2026-11-15-barras-foundation-design.md)) and the checks this repository runs. Most rules cite their source in parentheses: the ADR they restate, a section of the spec or a standard, or the check that enforces them. When a rule here and an ADR disagree, the ADR wins, and this file is fixed in the same pull request. Everything in this repository is in English: code, comments, commits, pull requests and docs (ADR-0018).

## What this repository is

- The backend of Barras, a mobile app for people in Colombia who invest. The app lives in the separate repository `barras-frontend`; the committed `openapi.json` is the contract between the two (ADR-0002).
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
     barras-ingest ⇄ Binance, Buda, El Espectador, datos.gov.co, DANE, equities vendor
```

Valkey 9, the BSD-licensed fork of Redis, takes the place of Redis 8, which the design first named (ADR-0032).

**Performance is the product** (ADR-0014; details in [`docs/standards/performance.md`](docs/standards/performance.md)):

- Home loads in one request: `GET /api/v1/dashboard` returns everything the screen needs.
- One query per read model, or an explicit batch. Never one query per row.
- Nothing builds a multi-megabyte JSON in a request. Exports stream.
- Server time: `GET /api/v1/dashboard` p95 ≤ 80 ms and p99 ≤ 200 ms; any other read p95 ≤ 150 ms; any write p95 ≤ 200 ms.
- Response body ≤ 64 KB compressed. Tick from source to phone p95 ≤ 1 s.
- Feedback loop: incremental `cargo check` after a one-line change in a module ≤ 5 s; `just test` ≤ 30 s; `just verify` and CI ≤ 10 min.
- Release builds use thin LTO and one codegen unit (`[profile.release]` in `Cargo.toml`). A hot path has a criterion benchmark.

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
| `just` | Lists the recipes (the `default` recipe) |
| `just setup` | Fails before anything installs when uv is missing. Installs the toolchain that `rust-toolchain.toml` names, with its components (`rustup toolchain install`); installs cargo-nextest 0.9.152, cargo-deny 0.20.2, cargo-hakari 0.9.39, cargo-llvm-cov 0.9.1 and watchexec 2.8.0, then sqlx-cli 0.9.0 with Postgres support alone and its `sqlx-toml` feature, without which it refuses to run beside `sqlx.toml` (`cargo install --locked`); installs OpenTofu 1.13.11 in cargo's bin folder from its release archive for macOS or Linux, on arm64 or x86-64, refused unless it has the SHA-256 the justfile pins; installs the git hooks; last, installs crapper, dryer and mutator in `tools/quality/.venv/` on Python 3.13.18, exactly as `tools/quality/uv.lock` pins them, and fetches the Rust grammar, checked against `tools/quality/parsers.json` (ADR-0034) |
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
| `just quality [paths…]` | Runs `just test-cov`, then crapper, dryer and mutator over the production sources that `test-cov` measures, or those that the given paths name or hold: the CRAP score of each function, the pairs of functions alike at 0.8 or above, and the mutants each function's tests killed, those that survived and those no test reaches. mutator leaves `crates/xtask` out and runs crate by crate, each mutant against its own crate's tests, building in `target/mutation`. The snapshots go to `.metrics/`, which git ignores. Exits 0 once the three reports are written, whatever the scores; fails on a path that holds no production source, when `test-cov` fails, or when a tool cannot run. No hook, no `just verify` and no CI job runs it (ADR-0034) |
| `just load-smoke [connections]` | The load smoke of the realtime gateway, `apps/api/examples/load_smoke.rs`, in a release build: a Valkey container of the testkit and one node of the app of `barras-api`, built as an example, which holds 10,000 websockets, or as many as given, delivers a sample of user events, has its resident memory read, and closes every socket with 1001 on SIGTERM; it prints a summary, and fails when any step did. Needs Docker running. Never in `just verify` nor a pull request's CI: `.github/workflows/load-smoke.yml` runs it every night (BAR-5 spec §3.4; ADR-0033) |
| `just build` | Release build of the workspace without `barras-testkit` and `xtask`, which only the tests and the checks use: cargo unifies the features of every package it builds, so the testkit's would reach the binaries (ADR-0030). A plain `cargo build` leaves them out too: they are not among the `default-members` of the root `Cargo.toml` |
| `just infra-check` | `tofu fmt -check` on `infra/`, then `tofu init -backend=false -lockfile=readonly` and `tofu validate` on `infra/bootstrap` and `infra/staging`, with no AWS account: fails on unformatted or invalid code, or on a provider the root's `.terraform.lock.hcl` does not pin with a hash for the machine, never rewriting it. Its working folders and the providers it downloads stay under `target/tofu/`. Also fails when a file of `infra/` that git tracks, or would track as not ignored, names `cluster_name`, the setting by which the local-database guard knows the local Postgres (ADR-0030). Needs the network the first time, for the providers |
| `just verify` | `check-arch`, `check-structure`, `hakari-check`, `fmt-check`, `deny`, `infra-check`, `lint`, `openapi-check`, `db-check`, `test-cov`, `test-doc`, `build`, in that order, which is CI's: the first five compile no member, so they read the workspace before any build script of the change runs, and before `infra-check` starts the providers the lock files pin. It needs Docker running, for `db-check` and `test-cov`. It is what CI runs, apart from the branch, commit and pull request checks, the tree check and the `image` and `deploy-staging` jobs |

- `cargo xtask` subcommands: `check-branch [name]`, `check-commit-msg <file>`, `check-commits <range>`, `check-pr <file>`, `check-arch`, `check-structure`, `check-coverage <lcov-file> [workspace-root]` and `new-module <name> [workspace-root]`, whose root is this repository unless a test gives another. Each exits 1 with one line per problem on standard error, and 2 on a command line it does not know; `check-coverage` also prints each crate's figure, and `new-module` each file it wrote.
- The `db-*` commands that connect (`db-deploy`, `db-status`, `db-seed`, `db-reset`) read their database from `.env`, as `just dev` does, so they act on whatever database it names; `barras-api seed` and `reset` refuse one that is not the local one (ADR-0030). `db-prepare` and `db-check` never use the database of `.env`: each starts a throwaway Postgres of its own, labelled `barras-throwaway=1`.
- The images: `docker build --target api --tag barras-api .` and `docker build --target ingest --tag barras-ingest .`, from the `Dockerfile`. cargo-chef caches the dependencies in a layer; the builder runs `cargo build --release --locked`, the packages of `just build`, offline from `.sqlx/`; each runtime is distroless `cc` for Debian 13, as `nonroot` (65532), with no shell, and carries the RDS certificate bundle of `infra/certs/` at `/etc/barras/rds-global-bundle.pem`, owned by root and readable by all, the path the deployed database URLs name as their `sslrootcert`. Every base image and cargo-chef are pinned there. `.dockerignore` lets in the manifests, `rust-toolchain.toml`, `.cargo/`, `apps/`, `crates/`, `migrations/`, `.sqlx/` and `infra/certs/` alone, so `seeds/`, `.env`, `target/` and the rest of `infra/` never reach an image. CI's `image` job builds both on arm64 and pushes nothing: the `api` image must pass `openapi --check` on `openapi.json`, the `ingest` image with no environment must fail naming `INGEST_DATABASE_URL`, and both must run as `65532:65532`. No `just` recipe and no hook builds them (ADR-0036).
- Staging runs on AWS in us-east-1: ECS on Fargate, arm64, behind an Application Load Balancer, with RDS for Postgres 18 and ElastiCache for Valkey 9.1, all described by `infra/`. The owner applies `infra/` by hand, never CI, following `infra/README.md`. CI's `deploy-staging` job calls `.github/workflows/deploy-staging.yml` on a push to `develop`, after `checks`, `test`, `build` and `image` pass, while the repository variable `STAGING_DEPLOY` is `on`. It builds and pushes the commit's two images unless ECR has them already, runs `barras-api migrate` as a one-off task, registers each family's latest revision with the new image, rolls out `barras-ingest` then `barras-api`, and fails unless `GET /api/v1/health` answers 200 with `ok`. The same workflow, started by hand from `develop` with a commit's full SHA, is the rollback: both images of that commit must be in ECR, and it neither builds nor migrates (ADR-0037, proposed).

Git hooks (lefthook, installed by `just setup`; ADR-0018): `pre-commit` runs `just fmt-check`, `just lint`, `just check-arch` and `just check-structure`; `commit-msg` runs `cargo xtask check-commit-msg`; `pre-push` runs `cargo xtask check-branch` and `just verify`, so it needs the network, as `just deny` does and `just infra-check` does until its providers are under `target/tofu/`, Docker running, and every tool `just setup` installs but the quality tools of `just quality`. Never bypass them: `--no-verify` is not allowed, and neither is `LEFTHOOK=0`, which turns lefthook off.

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
                        127.0.0.1:1027 and its web UI on 127.0.0.1:8027; the one place that names their images
Dockerfile              the images of barras-api and barras-ingest, the targets `api` and `ingest`
.dockerignore           what the image build may read, and nothing else
sqlx.toml               sqlx-cli's name for the history table, public._sqlx_migrations
.env.example            every variable the binaries read, with a value for a developer machine
.cargo/config.toml      the `cargo xtask` alias; SQLX_OFFLINE=true for every cargo command
.claude/skills/         the agent skills ub-mode and pr, each with its licence and credits
.config/
  hakari.toml           how cargo-hakari generates crates/workspace-hack
  nextest.toml          the time limit of a test
.github/
  workflows/ci.yml      CI: the checks, the tests, the build and the images of every pull request and push
  workflows/load-smoke.yml
                        the load smoke, every night and by hand
  workflows/deploy-staging.yml
                        the deploy of staging, which ci.yml calls on a push to develop, and its
                        rollback, by hand
  pull_request_template.md
apps/
  api/                  binary barras-api: composition root only; examples/load_smoke.rs, the load smoke
  ingest/               binary barras-ingest: composition root only
crates/
  kernel/               shared kernel: AppError, ErrorKind, Money, Currency, ids, Page and Cursor,
                        Entitlements, the permission catalog, Clock port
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
                        sets of Apple and Google, store, model; the SMTP mailer; the sample provider
                        behind the `testing` feature
    jobs/               the job runner of barras-ingest: schedules, a lock per run, retries, catch-up,
                        feeds, the record of each run, the shutdown; the ports it declares
    crypto/             the access tokens, signed and verified on jsonwebtoken; Apple's and Google's ID
                        tokens, verified against their key sets; the email codes and refresh tokens,
                        drawn and digested on ring; the passkeys, verified on webauthn-rs; test keys
                        and a passkey's authenticator in software behind `testing`
  testkit/              test-only helpers: a Postgres, a Valkey and a Mailpit container per test, plain or over TLS,
                        `TestAuthority` for the TLS ones, the websocket client, the process helper, the
                        env file reader, `RecordedSource` for the providers' contract tests; fixtures,
                        fakes
  workspace-hack/       generated by cargo-hakari: unifies the features of third-party crates; holds no code
  xtask/                repository checks: architecture, structure, coverage, commit and branch names;
                        the module generator of `just new-module` and its templates
migrations/             plain SQL migrations (sqlx), forward-only, embedded in barras-adapter-postgres
.sqlx/                  offline query metadata, committed
seeds/                  local development data in SQL files, from BAR-15
tools/quality/          the pinned environment of crapper, dryer and mutator: pyproject.toml, uv.lock,
                        .python-version, and parsers.json, the manifest of the grammars
infra/                  the infrastructure in OpenTofu, checked by `just infra-check`; no domain or account
                        is named in it, each is a variable
  README.md             the owner's guide: bringing staging up, the rollback, the RDS bundle
  bootstrap/            once per AWS account, by the owner: the state bucket and its key, GitHub's OIDC
                        provider and the deploy role
  staging/              staging: network, load balancer, Postgres, Valkey, secrets, image repositories,
                        the cluster and its services, the migrate and roles tasks; sql/roles.sql
  modules/              what the roots share: names, network, alb, ecs_service, postgres, valkey,
                        secrets, ecr
  certs/                rds-global-bundle.pem, the root certificates of Amazon RDS from AWS's trust
                        store, which both images carry
docs/                   the plan: specs, plans, ADRs, standards, schema, analysis, backlog
  glossary.md           the domain terms, each with its meaning and its source
```

- Modules: `identity`, `settings`, `billing`, `capital`, `budgets`, `goals`, `markets`, `news`, `indicators`, `assistant` (spec §6.2).

## Module anatomy

```
crates/modules/<module>/        snake_case; plural for collections
  README.md                     routes, use cases, ports, owned and read tables (required)
  Cargo.toml                    no web, database, HTTP-client or runtime dependency
  src/
    lib.rs                      the module's public surface
    domain/
      <entity>.rs               struct or enum that owns its invariants; constructors return Result
      errors.rs                 one enum <Module>Error, one variant per failure case
    ports/
      <name>_<role>.rs          a trait named for the role: UserRepository, QuoteFeed
    application/
      <use_case>.rs             one struct, one `execute`, its own input and output types
      services/                 only for a decision shared by two or more use cases of the module
```

- A module's package is `barras-<module>` ([module anatomy](docs/standards/module-anatomy.md); `package-name`, `check-arch`).
- `cargo xtask check-structure` fails a module whose folder name is not snake_case, or that lacks `README.md`, `src/lib.rs`, `src/domain/errors.rs`, `src/ports/` or `src/application/`.
- It also fails a `src/ports/` or `src/application/` with no `.rs` file directly inside: git does not track an empty folder, so the module would fail in CI.
- It also fails any `.rs` file at any depth under `src/domain/` or `src/application/` that contains no `#[cfg(test)]`, except a `mod.rs`, a `tests.rs`, a file under a `tests` folder, and `errors.rs` directly in `src/domain/`. Hidden files and folders are ignored, and a symlinked folder is not followed. Such a source that is a symlink or a special file fails without being read, and so does a required file or folder of a module that is one.
- The hooks check the working tree, not the commit: a file that exists on disk but is not committed passes locally and fails in CI.
- Adapters mirror the modules: `crates/adapters/postgres/src/<module>/<name>_repository.rs` with an explicit mapper in both directions, and `crates/adapters/http/src/<module>/` with `routes.rs` and `dto/<action>.rs` (spec §6.3).

### Dependency rule

- The "May depend on" column is the design rule (ADR-0003). The "Enforced by" column names what a check enforces (ADR-0024, ADR-0026); review enforces the rest.
- `just check-arch` runs two checks: `cargo deny check bans`, then `cargo xtask check-arch`, which reads `cargo metadata` and the manifests. Each failure names the rule it breaks.
- A dependency on a workspace member is recognised by the member's package name and judged by the member's folder, never by a name written in a rule. The package in each known folder has its expected name: `barras-kernel`, `barras-<module>`, `barras-adapter-<name>`, `barras-<app>`, `barras-bootstrap`, `barras-testkit`, `workspace-hack` and `xtask` (`package-name`). So renaming a package slips no rule, and a `git` copy of a member is caught as the member is (`check-arch`; ADR-0024).
- An allowed member counts only as the path dependency at its own folder: `barras-kernel` at `crates/kernel`, `workspace-hack` at `crates/workspace-hack`. Every other allowed name counts only from crates.io (`check-arch`; ADR-0024).
- For every crate, in any kind of dependency: no path dependency outside the members' folders (`path-outside-members`), and no dependency on a crate under `apps/` (`apps-are-roots`) (`check-arch`; ADR-0024).
- A member's `testing` feature is turned on only in a dev-dependency, and in a crate's own `[features]` only its `testing` feature may turn on `testing`, `<dep>/testing` or `<dep>?/testing`, never `default` or another feature. The testkit is no exception (`testing-dev-only`, `check-arch`; ADR-0024).
- No `[patch]` or `[replace]` table in the root `Cargo.toml`, and no `[patch]` table in `.cargo/config.toml` or in the legacy `.cargo/config`, which cargo reads in its place when both exist. The check parses each file as TOML, so a key is found however it is written, and a file that does not parse fails it (`no-patch`, `check-arch`; ADR-0024).
- Every folder directly under `apps/`, `crates/modules/` and `crates/adapters/` that holds a `Cargo.toml`, and `crates/kernel`, `crates/bootstrap`, `crates/testkit`, `crates/workspace-hack` and `crates/xtask`, is listed in `members` (`not-a-member`); a crate in any other folder fails (`unknown-location`) (`check-arch`; ADR-0024).
- `cargo deny check bans` lets only these crates depend directly on a technology crate; every other crate, apps included, fails, and an app reaches them through its adapter (`deny.toml`; ADR-0024):
  - `sqlx`: `barras-adapter-postgres` and `barras-testkit`.
  - `sqlx-core`, `sqlx-postgres`, `sqlx-macros` and `sqlx-macros-core`: their parents inside sqlx alone, so that no crate reaches the driver past the ban on `sqlx`.
  - `h2`: `hyper` and `tonic` alone, so that no crate serves or calls HTTP/2 past the ban on `hyper`; no release build takes it (ADR-0030).
  - `axum`: `barras-adapter-http` and `barras-adapter-realtime`, and the third-party `utoipa-axum` and `tonic`, a crate of the Docker client (below).
  - `axum-core`, `hyper` and `hyper-util`: the HTTP and realtime adapters, and the third-party crates that wrap them (`axum`; `hyper-util` for `hyper`; `reqwest` and `wiremock` for `hyper` and `hyper-util`; the crates of the Docker client) (ADR-0035).
  - `utoipa-axum`: `barras-adapter-http`.
  - `tokio-tungstenite`: `axum`, `barras-adapter-realtime` and `barras-testkit`; and `tungstenite`: `tokio-tungstenite` alone, so that no crate serves or opens a websocket past the ban on `axum` (ADR-0033).
  - `reqwest`: `barras-adapter-providers`.
  - `lettre`: `barras-adapter-providers`, which sends email over SMTP (ADR-0040, proposed).
  - `wiremock`: `barras-testkit`, for the recorded sources of the providers' contract tests; it serves through `hyper` and `hyper-util`, so that no crate serves HTTP past their bans (ADR-0035).
  - `redis`: `barras-adapter-redis` alone; the testkit takes no Valkey client (ADR-0032).
  - `jsonwebtoken`: `barras-adapter-crypto` alone, which signs and verifies the access tokens (ADR-0039, proposed).
  - `ring`: `barras-adapter-crypto`, and `rustls`, `rustls-webpki` and `rcgen`, which take it as their crypto provider: random values, digests and keys live in the crypto adapter (ADR-0039, proposed).
  - `webauthn-rs`: `barras-adapter-crypto` alone, which verifies the passkeys; and `webauthn-rs-core`, `webauthn-rs-proto`, `webauthn-attestation-ca` and `crypto-glue` their parents inside the library alone, so that no crate reaches it past the ban on `webauthn-rs` (ADR-0041, proposed).
  - `testcontainers`: `barras-testkit`. Each crate of the Docker client under it (`bollard`, `bollard-stubs`, `bollard-buildkit-proto`, `tonic`, `tonic-prost`, `hyper-named-pipe`, `hyper-rustls`, `hyper-timeout`, `hyperlocal`) is banned with its parents on that path as its wrappers, so that only the testkit reaches them and no crate reaches `hyper`, `hyper-util` or `axum` through them (ADR-0030). `hyper-rustls` is the one exception: `reqwest` takes it too, as its TLS connector (ADR-0035).
  - `astral-tokio-tar`: `testcontainers` alone, which scopes the advisory `deny.toml` ignores (ADR-0030).
- No crate, an adapter included, depends on `actix-web`, `rocket`, `warp`, `poem`, `salvo`, `tide`, `tokio-websockets`, `fastwebsockets`, `soketto`, `fred`, `diesel`, `sea-orm`, `tokio-postgres`, `ureq`, `surf`, `isahc` or `curl`: each would be a second way to do what one adapter owns. A `*` version requirement fails, a path dependency between our crates aside. cargo-deny reads every feature of every member, so a banned crate cannot hide behind an optional dependency (`deny.toml`; ADR-0024).
- No crate turns on axum's `json`, `query` or `form` feature, nor its `default`, which turns on all three: they bring axum's own `Json`, `Query` and `Form` extractors, whose rejections are not envelopes and quote the caller's input (`[[bans.features]]` in `deny.toml`; ADR-0024, ADR-0029).

| Crate | May depend on | Enforced by |
| --- | --- | --- |
| `crates/kernel` | `std` and the small pure crates `thiserror`, `uuid`, `time`, `rust_decimal` | `check-arch`: normal and build dependencies only from that list and `workspace-hack`; dev dependencies from them plus `tokio`, `mockall`, `insta` (`kernel-allowlist`, `kernel-dev-allowlist`); no build script (`no-build-script`) |
| `crates/modules/<m>` | `barras-kernel`, the same pure crates and `async-trait`. Never another module, an adapter, axum, sqlx, reqwest, redis, tokio's runtime or serde_json | `check-arch`: normal and build dependencies only from that list and `workspace-hack`; dev dependencies from them plus `tokio`, `mockall`, `insta` (`module-allowlist`, `module-dev-allowlist`); no build script (`no-build-script`) |
| `crates/adapters/*` | `barras-kernel`, the module crates and its own technology. Never another adapter | `check-arch`: no other adapter (`adapter-isolation`). cargo-deny bans: a technology crate only in its own adapter. Any other library is left to review |
| `crates/bootstrap` | the start-up the binaries share: configuration, logs, panic hook, runtime, shutdown signal, failures told on standard error. No workspace crate but `workspace-hack` | `check-arch`: no other member (`bootstrap-isolation`); only `apps/*` depend on it, in any kind (`bootstrap-apps-only`). cargo-deny bans: no technology crate. Any other library is left to review (ADR-0026) |
| `apps/*` | everything. The only place where a concrete adapter meets a port | cargo-deny bans: no direct `sqlx`, `axum`, `axum-core`, `hyper`, `hyper-util`, `utoipa-axum`, `tokio-tungstenite`, `tungstenite`, `reqwest`, `lettre`, `redis`, `jsonwebtoken`, `ring`, `webauthn-rs`, `testcontainers` or `wiremock`. `check-arch`: `barras-testkit` only as a dev dependency (`testkit-dev-only`); no crate depends on an app (`apps-are-roots`) |
| `crates/testkit` | test-only helpers: containers, the test certificate authority, the websocket client, the recorded sources, fixtures, fakes, the process helper | cargo-deny bans: `sqlx`, `testcontainers`, `tokio-tungstenite` and `wiremock` allowed directly, the other technology crates, `redis` among them, not. `check-arch` sets no list; every crate that uses it takes it only as a dev dependency (`testkit-dev-only`) |
| `crates/workspace-hack` | generated by cargo-hakari: third-party crates and their features, no code | `check-arch`: every dependency from crates.io (`hack-isolation`); one library at `src/lib.rs` holding doc comments at most, at most a `build.rs` holding `fn main() {}`, nothing else (`hack-is-a-stub`). `just hakari-check`: in step with the dependency tree, and changing no release build |
| `crates/xtask` | no workspace crate | `check-arch`: no member, `workspace-hack` included (`tool-isolation`) |

Reject on sight: a framework type in a module crate; a database row type in a use case signature; a handler calling a repository; a module depending on another module; `unwrap`, `expect` or `panic!` outside tests (ADR-0003, ADR-0006).

### Adding a crate or a dependency

- List the crate in `members` of the root `Cargo.toml`. The list is explicit, with no globs (`Cargo.toml`). A crate folder of the table left out of it fails (`not-a-member`, `check-arch`).
- List it in `default-members` too, unless only the tests or the checks use it, as `barras-testkit` and `xtask`: a plain `cargo build` builds the default members alone, so the features of those two never reach the binaries there (ADR-0030).
- Its folder decides its layer: `crates/kernel`, `crates/modules/<module>`, `crates/adapters/<name>`, `apps/<name>`, `crates/bootstrap`, `crates/testkit`, `crates/workspace-hack` or `crates/xtask`. A crate anywhere else fails (`unknown-location`, `check-arch`).
- Its folder also decides its package name: `barras-<module>` for a module, `barras-adapter-<name>` for an adapter, `barras-<name>` for an app (`package-name`, `check-arch`).
- Give its `Cargo.toml` the fields every member has, under that name:

```toml
[package]
name = "barras-<module>"
version.workspace = true
edition.workspace = true
rust-version.workspace = true
publish.workspace = true

[lints]
workspace = true
```

- A module crate has the files and folders `check-structure` requires (see Module anatomy). `just new-module <name>` writes them and lists the crate in the root `Cargo.toml`.
- Declare each dependency once, with its version, in `[workspace.dependencies]` of the root `Cargo.toml`, and take it in the crate with `<name>.workspace = true`. Enable only the features you use (spec §6.2, spec §6.12).
- Its licence, and every licence it brings, is on the allowlist of `deny.toml`: MIT, Apache-2.0, Apache-2.0 WITH LLVM-exception, BSD-2-Clause, BSD-3-Clause, ISC, Unicode-3.0 and Zlib. BSL-1.0 is allowed for `xxhash-rust` alone, which redis-rs requires, through `[[licenses.exceptions]]`: another crate under it is refused, and reviewed for itself (`just deny`; ADR-0032). CDLA-Permissive-2.0 is allowed for `webpki-root-certs` alone, the same way: Mozilla's root-certificate data, which `rustls-platform-verifier` takes on wasm32 alone, so no binary builds it (ADR-0035). 0BSD, more permissive than MIT, is allowed for `quoted_printable` alone, which lettre's message builder takes (ADR-0040, proposed). MPL-2.0, copyleft by file, is allowed for the five crates of the passkeys' library alone, `webauthn-rs`, `webauthn-rs-core`, `webauthn-rs-proto`, `webauthn-attestation-ca` and `crypto-glue`, on the owner's condition that the rest of its tree is clean (ADR-0041, proposed).
- A workspace crate is declared there too, with its `path`, as in `barras-kernel = { path = "crates/kernel" }`, and taken with `barras-kernel.workspace = true` like any other dependency.
- After adding a member, or changing a dependency or its features, run `just hakari` and commit what it changes: `crates/workspace-hack/Cargo.toml`, the members' `workspace-hack.workspace = true` lines and `Cargo.lock`. `just hakari-check` fails while the generated crate or a member's line to it would change; `just verify` and CI run it (ADR-0024).
- Every member that depends on the generated crate takes whatever it holds into its release build. `just hakari-check` fails, naming the crate and the feature, when the generated crate changes what the release build of `just build` compiles. When only tests ask for that feature, the crate joins `third-party` under `[traversal-excludes]` in `.config/hakari.toml`, never `[final-excludes]`; then run `just hakari`. Only hakari writes `crates/workspace-hack/Cargo.toml`, its `[lints.cargo]` table aside (ADR-0024).
- `barras-testkit` and `xtask` are left out of hakari's traversal (`workspace-members` under `[traversal-excludes]`): they take no line to the generated crate, and their dependencies never shape it (ADR-0024).
- A banned crate that two members take with different features would enter the generated crate, past its ban: `hyper`, `hyper-util`, `axum` and `ring` are under `third-party` in `[traversal-excludes]` for that, so that the generated crate never takes them directly (ADR-0024, ADR-0033, ADR-0039).
- A new member that depends on the generated crate names it once, in `lib.rs`, or in `main.rs` when it has no library. Without that line, cargo can report it as a dependency no code uses, which fails `just lint` (ADR-0024):

```rust
// Taken for its features, not code; named so that cargo never reports it as an unused dependency.
use workspace_hack as _;
```

- If `cargo deny check bans` names `workspace-hack` under a ban, add it to that ban's wrappers in `deny.toml`, with a comment that says why (ADR-0024).
- A member's test support lives behind a feature named `testing`, under `#[cfg(any(test, feature = "testing"))]`, and other crates turn it on only in their dev-dependencies (`testing-dev-only`, `check-arch`).
- Refresh `Cargo.lock` with a plain `cargo build` before committing. The checks run with `--locked`, so the hooks fail on a stale lock file (`justfile`, `.cargo/config.toml`).

### Ports and wiring

- Ports are traits named for the role. Use cases hold `Arc<dyn Port>`; `main.rs` builds every adapter and use case by hand (ADR-0003).
- Async port traits use `async-trait`. Native async traits may replace it if they work behind `dyn` on the pinned toolchain (ADR-0003).
- A step that must happen whole, such as a sign-in's account and session or a refresh token's rotation, is one port method, which the Postgres adapter runs in one transaction. Its decision stays a pure function of the domain, such as `rotation::decide`, which the adapter calls inside the transaction and the fakes call too. A use case reads what can fail before the step that spends a code or a token, so that an outage of a read spends nothing; a write that only the spend allows, as a sign-in's account and session, comes after it (ADR-0039, proposed).
- A module that needs another module declares its own port; the composition root supplies a bridge that calls the other module's use case. Example: `capital` declares `ExchangeRates`; the bridge calls `indicators` (ADR-0003).
- An adapter that needs another adapter does the same: the realtime adapter declares `EventFeed`, `EventHistory`, `Quotes` and `ConnectLimiter`, which `apps/api/src/realtime.rs` bridges to the Valkey adapter, call for call. Valkey not answering in time, not reached, or refusing for a while with `LOADING`, `BUSY` or `READONLY` is `PortError::Unavailable`; anything else is `Failed`. A test makes such a refusal with `ValkeyError::refused_with`, behind the Valkey adapter's `testing` feature (ADR-0003, ADR-0033).

## Rules of the API

### Contract with the app

- Every route is under `/api/v1` (ADR-0005). The one exception planned is the two association files of the passkeys, under `/.well-known/` at the root of the app's domain (ADR-0038).
- Success: `{ success: true, message, data, code }`. Error: `{ success: false, message, data: null, code, error: { code, fields? } }` (ADR-0005).
- The top-level `code` is the HTTP status as a number. `error.code` is the stable `SCREAMING_SNAKE_CASE` string of the error variant (ADR-0005, ADR-0006).
- `message` is English and for developers. The app shows its own translated text chosen by `error.code` (ADR-0005).
- Messages never contain SQL, stack traces, tokens or another user's data. A 5xx answers with a generic message; the detail goes to the logs (ADR-0005).
- JSON field names are camelCase (ADR-0029).
- A route with nothing to return answers 200 with `data: null` and documents `SuccessEnvelope<NoData>`; never 204 (ADR-0029; `metadata_problems`).
- Money and any integer above 2^53 travel as strings (ADR-0005, ADR-0008).
- Every answer the application gives on the public port carries `x-request-id`: the caller's when it is 1 to 64 characters of `A-Z a-z 0-9 . _ -`, a new UUID v7 otherwise. hyper answers a request head it cannot read itself (400, 414 or 431), with an empty body: no envelope, no request id, nothing logged or counted (ADR-0029).
- A request body is a JSON object, sent as `application/json`, of at most 1 MiB. An answer of 1 KiB or more is compressed with gzip or brotli when `Accept-Encoding` allows (ADR-0029).
- A request has 5 seconds from its arrival to the head of its answer, the reading of its body included; then its handler is dropped. A body that streams out after the head is not limited. The layer sits inside the request log, the request id, the metrics and the safety net, and outside compression, the panic handler and the body limit (ADR-0031).
- Between that layer and compression, a request that carries an `Upgrade` header loses `Accept-Encoding`: compression would turn an upgrade's 101 into a 406, and hyper would still upgrade the connection (ADR-0033).
- The server hands every request its peer's address, which a handler takes as `ConnectInfo<SocketAddr>`; `TestClient` hands it `127.0.0.1:0` (ADR-0033). The first layer of the public port's middleware replaces it with the client's address: with `API_PROXY_HOPS` at `n`, the `n`-th entry from the right of the request's `X-Forwarded-For` headers read in order, at port 0, when that entry is an IP address alone; the peer's otherwise, and always when `API_PROXY_HOPS` is `0`. So no later layer or handler, the realtime door included, reads a proxy's address as the client's. The internal port has no such layer (ADR-0036).
- The HTTP adapter's own codes, besides those of the module errors (ADR-0029, ADR-0031, ADR-0033). All but `VALIDATION_FAILED`, `UNAUTHENTICATED`, `TOKEN_EXPIRED`, `PERMISSION_DENIED`, `PLAN_REQUIRED`, `SERVICE_UNAVAILABLE` and `RATE_LIMITED` are the nine codes any route can return, listed once in `openapi.json` as `x-common-error-codes`:

| `error.code` | Status | When |
| --- | --- | --- |
| `VALIDATION_FAILED` | 422 | A body or query field is missing, has the wrong type or breaks a rule; `error.fields` says which |
| `MALFORMED_REQUEST` | 400 | The body is not UTF-8, not JSON or not a JSON object, or the query string cannot be read |
| `UNSUPPORTED_MEDIA_TYPE` | 415 | A body not sent as `application/json` or `application/<x>+json` |
| `PAYLOAD_TOO_LARGE` | 413 | A body over 1 MiB |
| `UNAUTHENTICATED` | 401 | A signed-in route's request carries no accepted access token: none, two `Authorization` headers, another scheme, or a token the verifier refuses. The bearer guard answers it, with the kernel's `AuthError`'s code, before the handler runs; `ApiRouter::route` adds it to each signed-in route's codes |
| `TOKEN_EXPIRED` | 401 | The access token was accepted but has expired; the same guard, the same routes |
| `PERMISSION_DENIED` | 403 | The access token was accepted, but its role does not grant the signed-in route's permission. The same guard answers it after the 401s, with the kernel's `AccessError`'s code, before the handler runs; `ApiRouter::route` adds it to each signed-in route's codes |
| `PLAN_REQUIRED` | 403 | The role grants the permission, but the token's plan, as it stands at the time the guard judged the token, does not include the route's plan feature; the same guard, after `PERMISSION_DENIED`. `ApiRouter::route` adds it to the codes of a route whose access names a feature |
| `NOT_ACCEPTABLE` | 406 | `Accept-Encoding` refuses every encoding, the plain body included |
| `ROUTE_NOT_FOUND` | 404 | No route matches the path |
| `METHOD_NOT_ALLOWED` | 405 | The path exists, the method does not |
| `REQUEST_BODY_TIMEOUT` | 408 | At the 5 seconds, the handler was waiting for more of a body the client had not finished sending. The answer carries `connection: close`, and logs no `request failed` |
| `REQUEST_TIMEOUT` | 503 | No answer had started within the 5 seconds, and the handler was not waiting for the client's body: it had none, had read it all, or never read it or stopped reading it |
| `SERVICE_UNAVAILABLE` | 503 | `GET /api/v1/health` with a critical probe failing |
| `RATE_LIMITED` | 429 | A limit on the rate refused the request, as the realtime gateway's limit on upgrades does; the safety net keeps its `Retry-After`. The upgrade's own code, listed in `x-realtime`, not a common one |
| `INTERNAL_ERROR` | 500 | A handler panicked |

- `openapi.json` is generated from the code and committed with the change: run `just openapi` after any route change, or `just openapi-check` fails. It is the contract with the app, the realtime gateway's included: the schemas of its frames in `components.schemas`, and `x-realtime` at the root, with its path, its channels and the events of each, the client's frames, its close codes and the upgrade's error codes (ADR-0002, ADR-0028, ADR-0033).
- Add a route only with `ApiRouter::route(routes!(handler), access, codes)`: its `#[utoipa::path]` handlers, an `Access` value with the permission and the plan feature it needs (`Access::public()` for none, `Access::to(permission)` for an accepted access token whose role grants the kernel's `Permission`, `Access::to_with_feature(permission, feature)` for that and a plan that includes the feature; no access needs a feature without a permission), and its own error codes, without the nine codes every route can return (`x-common-error-codes`). The HTTP adapter's crate doc shows one (ADR-0028, ADR-0031).
- A route whose access is not public is a signed-in route: it sits behind the bearer guard, and `route` adds `UNAUTHENTICATED`, `TOKEN_EXPIRED` and `PERMISSION_DENIED` to its codes, `PLAN_REQUIRED` too when its access names a feature, and the guard's 401 and 403 to each of its operations, each unless the operation documents that status itself. `HttpAppBuilder::build` refuses an app with a signed-in route until `authentication(verifier, clock)` hands it the verifier and the clock by which the guard judges a token (BAR-14 spec §3.7; BAR-17 plan R5).
- Only `ApiRouter::route` adds a route to the public API, the realtime door aside (below): `ApiRouter`'s fields are private, and `undocumented_route`, which serves a route the document lacks, exists only behind the adapter's `testing` feature. The gap left: `route` takes the tuple `routes!` makes, and a tuple built by hand can serve a method its document lacks, which only `TestClient`'s route guard sees, on a request a test sends (ADR-0028).
- The realtime door, `HttpAppBuilder::realtime(route, schemas, description)`, is the one other way, for the gateway's upgrade, whose 101 no operation can describe. It serves the route and documents it in one call: at the path of its description, with the middleware of every route, GET and HEAD alone reaching it; the schemas join `components.schemas`, and the description the root as `x-realtime`. `build` refuses a second call, a path outside `/api/v1`, with a parameter or a wildcard, or of a documented route, a schema name the document holds with another shape, and a `$ref` to a schema the document lacks; `metadata_problems` fails a name in `x-realtime` that `components.schemas` lacks, and a common code among its `errorCodes` (ADR-0033).
- The handler's `#[utoipa::path]` has one tag, a summary (the first line of its doc comment), a description on every response, `SuccessEnvelope<T>` on its 2xx and `ErrorEnvelope` on every error status it can return. `metadata_problems`, run by an e2e test, fails an operation that lacks one or has more than one tag, and an operationId used twice (ADR-0017, ADR-0028).
- `TestClient` fails a test when a documented route answers an error envelope whose `error.code` neither its `x-error-codes` nor `x-common-error-codes` lists, or whose status its operation does not document (as itself, as its range such as `4XX`, or with `default`), unless the answer is a common code at the status the adapter gives it: `INTERNAL_ERROR` 500, `MALFORMED_REQUEST` 400, `METHOD_NOT_ALLOWED` 405, `NOT_ACCEPTABLE` 406, `PAYLOAD_TOO_LARGE` 413, `REQUEST_BODY_TIMEOUT` 408, `REQUEST_TIMEOUT` 503, `ROUTE_NOT_FOUND` 404 or `UNSUPPORTED_MEDIA_TYPE` 415. So a route's own code at one of those statuses, such as a module error of kind `Unavailable` at 503, needs its status documented (ADR-0028, ADR-0031).
- `TestClient` lets the realtime door through by GET and HEAD alone, and fails a test when it answers an error envelope whose code neither the `errorCodes` of `x-realtime` nor `x-common-error-codes` lists, or a common code at another status than its own. An upgrade is tested on a real socket: in process no connection can upgrade, so axum answers 426, which the safety net makes `MALFORMED_REQUEST` at 426, and the guard fails it (ADR-0033).
- A schema name is registered once: when two modules have a type of the same name, one takes `#[schema(as = …)]`. The app refuses to build with a route the document cannot describe (ADR-0028).

### Errors

- Every use case, and every port that can fail, returns `Result<T, <Module>Error>`; a port that cannot fail, as the kernel's `Clock` or identity's `Digester`, answers a plain value. No exceptions, and no `anyhow` outside `main.rs` (ADR-0006; ADR-0039, proposed).
- `<Module>Error` is one enum per module, in `src/domain/errors.rs`, with one variant per failure case (ADR-0006; spec §6.3).
- Each variant has a stable `SCREAMING_SNAKE_CASE` code and an `ErrorKind`: validation, unauthenticated, forbidden, not found, conflict, rate limited, unavailable or internal (ADR-0006).
- A module error that knows when a request may succeed again, as a limit on the rate does when its window ends, says so through `AppError::retry_after`; the HTTP adapter sends it as `Retry-After`, in whole seconds, rounded up and at least 1, so that a client that waits as told never comes back early (BAR-14 spec §3.9).
- The code is public API: renaming it is a breaking change (ADR-0006).
- The domain does not know HTTP. Only the `http` adapter maps `ErrorKind` to a status. A handler returns `ApiResult<T>`, and `?` turns any `AppError` into its answer (ADR-0006, ADR-0029).
- The `Display` of a module error never interpolates a source or a value the caller sent: a 4xx body carries it verbatim. A 5xx answers a generic message and logs the error with its chain of sources (ADR-0029).
- Never swallow an error. Handle it, wrap it with its source, or return it (ADR-0006).

### Validation

- A handler is thin: validate the DTO, convert it into the use case's input, call one use case, map the output (spec §6.3).
- A handler takes its body with `ValidatedJson<T>` and its query with `ValidatedQuery<T>`, never axum's `Json` or `Query`, whose rejections are not envelopes. Every crate that takes axum keeps `default-features = false`, and cargo-deny refuses axum's `json`, `query` and `form` features, so those extractors exist nowhere (ADR-0029; `deny.toml`).
- A route that takes a validating extractor lists `VALIDATION_FAILED` among its codes and documents a 422 (ADR-0029; review).
- Validate at the boundary. Inner layers trust their inputs (code standard).
- A domain type owns its invariants: its constructor returns `Result` (spec §6.3), with an error of its own, such as `EmailAddressError`, that has no code and names the rule broken, never the input; the DTO's validation turns it into a field of `VALIDATION_FAILED` (ADR-0039, proposed).
- A validation failure answers 422 `VALIDATION_FAILED` with `error.fields`, a map from each field's JSON path (`address.zip`, `tags[1]`) to messages. A module error of kind `Validation` answers 422 with its own code and no `error.fields` (ADR-0005, ADR-0029).
- Every DTO, body and query alike, takes `#[serde(rename_all = "camelCase")]` and never renames a field one by one: garde 0.23 parses `#[garde(rename(…))]` but never applies it (ADR-0029).
- A DTO holds no map keyed by caller data, such as a `HashMap<String, _>`: its keys would come back as field keys. A list of objects takes its place (ADR-0029).
- An error message states what failed and on which input, never the value the caller sent, which may be a secret. A field's message comes from a fixed set (`is required`, `expected <type>`, `has the wrong type`, `is not one of the accepted values`, `has a field it does not accept`, `is not valid`) or is garde's rule message. A DTO type's own `Deserialize` or `TryFrom` error and a garde `custom` rule's message reach the client as written, so they never quote their input (code standard; ADR-0029).
- A handler that validates a JSON body itself keys its errors by paths in that body, JSON names in camelCase. `TestClient` fails a test whose 422 has a key with `_` in a name or, answering a JSON body, a key that names nothing that was sent and no field missing from it (ADR-0029).

### Authentication and authorisation

- Barras owns identity, without passwords: a person gives consent to the processing of their personal data first, then signs up with Apple, Google or a code sent to their email, and is offered a passkey. They sign in with the passkey first, Apple or Google, or the email code as the fallback; the email code and a new passkey recover an account. No password is stored, reset or changed (ADR-0038). A passkey signs in by discoverable credentials, so the person types nothing: the passkey the phone offers names its user, and its sign-in answers `newUser` false. A person holds at most 5 passkeys, and registers one only within 10 minutes of a sign-in, as the access token's `auth_time` says, else 403 `RECENT_SIGN_IN_REQUIRED`; a sixth's options answer 409 `PASSKEY_LIMIT_REACHED` (BAR-95 plan Q1, Q2, R6).
- A passkey is bound to the app's domain, which must be kept for as long as its passkeys are in use: its two association files are served under `/.well-known/` at the root of that domain. The server keeps a passkey's public key and its id, never a biometric (ADR-0038).
- Apple and Google sign-in verify the provider's ID token against the provider's keys: issuer, audience, nonce and expiry (ADR-0038). The provider's subject finds its user first; without one, an email the provider vouches for links to the user who holds it, or makes one; a token whose subject is unknown and whose email the provider does not vouch for answers 403 `EMAIL_NOT_VERIFIED`. The provider must call the email verified: Apple's word is taken, and Google's only for an address that ends in `@gmail.com` or on a token that carries a non-empty `hd`, a Workspace account (BAR-16 plan R5, Q1).
- The app sends `Authorization: Bearer <access token>`. Access tokens are signed JWTs that live 15 minutes (ADR-0038). A 401 carries `WWW-Authenticate: Bearer` (ADR-0029); a 403 carries none, since the app reads `error.code` (BAR-17 plan).
- The HTTP adapter reads the token from the one `Authorization` header that says `Bearer`, in any case, then one or more spaces, then the token; never from a URL, a cookie or a body, and never logs, echoes or keeps it. The bearer guard, in front of every signed-in route, answers before the handler runs, its body unread: 401 unless the token is accepted, then 403 `PERMISSION_DENIED` unless its role grants the route's permission, then 403 `PLAN_REQUIRED` unless its plan includes the route's feature. It decides with the kernel's `authorize`, and reads the clock once, so the token's expiry and the plan's are judged at the same time. A handler takes the token's user with the extractor `SignedIn`, which hands over the principal the guard verified; on a route that is not signed in it answers 500, a mistake of the app, without reading the token, so that no handler gets a user whom no permission let in. The guard verifies with the app's `AccessTokenVerifier` at the time of its clock; a request that reaches it in an app without authentication answers 500, never passes (BAR-14 spec §3.7; ADR-0039, proposed; BAR-17 plan R6, R10).
- The crypto adapter's `AccessTokens` signs the access tokens with the first key of `API_ACCESS_TOKEN_KEYS`, EdDSA on Ed25519, its kid in the header, and verifies each with the key its kid names: a rotation adds the new key second, moves it first, and removes the old one 15 minutes later, once every token it signed has expired (BAR-14 spec §3.4).
- Refresh tokens rotate on every use and are stored hashed. Reuse of an old one revokes the session. No cookies, no CSRF (ADR-0038).
- The access token carries the role, the plan's entitlements and `auth_time`, the time its session started, which every refresh keeps; no request reads the database to authorise. When a plan changes, the server sends a realtime event and the app refreshes its token (ADR-0010).
- A new user starts on Lite. Entitlements can carry an expiry, so a Pro trial ends on its own (ADR-0010).
- Permissions are a catalog in code: the kernel's `Permission`, each with a stable code `<resource>:<action>` in lower case, such as `account:read`, and `Role::permissions`, which names each permission a role grants, so a permission new to the catalog is granted to no role until its stage names it there. A migration writes them as SQL literals into `barras.permissions` and `barras.role_permissions`, never a seed file (ADR-0030), and no request reads them; `int_permissions` of the Postgres adapter fails when those tables or `barras.roles` differ from `Permission::ALL`, `Role::permissions` and `Role::ALL`. A stage that adds a permission adds the migration of its rows. Each route declares the permission and the plan feature it needs, through its `Access` value (ADR-0010, ADR-0028; BAR-17 plan).
- The server is the only authority on what a user may use. Pro is bought through the stores; store events arrive by webhook and are stored idempotently in `subscription_events` (ADR-0010, ADR-0023).

### Data access

- sqlx 0.9 with hand-written SQL, checked at compile time in offline mode. No ORM. Commit the offline query metadata in `.sqlx/` (ADR-0007).
- A query is a compile-time checked macro: `query!`, `query_as!` or `query_scalar!`. Only SQL the compiler cannot see takes a string at run time, marked with sqlx's `AssertSqlSafe`: a seed file, and the statements that drop and create a database (ADR-0030).
- Every cargo command compiles offline, with `SQLX_OFFLINE=true` from `.cargo/config.toml`, or from the postgres adapter's build script when it is unset: no build connects to a database (ADR-0030).
- After changing a query or adding a migration, run `just db-prepare` and commit what it changes in `.sqlx/`. `just db-check` fails until then, in `just verify` and in CI (ADR-0030).
- Two pools: primary for writes and for reads that follow a write; a read pool for read models (a replica when one exists) (ADR-0007). They are built without connecting. Each opens at most `API_DATABASE_POOL_SIZE` connections and keeps none while idle, gives up getting one after 2 seconds, and gives each statement 5 seconds (`statement_timeout`). When the two URLs are the same, one pool serves both roles (ADR-0030).
- Read models aggregate in SQL. Lists use cursor pagination, never `OFFSET`, with at most 50 items per page (ADR-0007).
- Each repository has an explicit mapper in both directions (ADR-0007).
- SQL names the schema of every table it touches (`barras.users`): no query depends on a connection's `search_path` (ADR-0030).
- The schema changes only through migrations in `migrations/` (ADR-0007). Every non-hidden entry in `migrations/` must be a regular file named `YYYYMMDDHHMMSS_snake_case.sql`, with ASCII digits, and no two may share a version; `migrations/` itself must be a folder, not a link (`check-structure`). `just db-migrate <name>` creates one.
- Migrations are forward-only: no script undoes one. Fix a mistake with a new migration, and never edit one that has been merged: `barras-api migrate`, the deploy step, applies nothing when its history holds a migration changed since it ran, missing from the binary, or recorded as failed. A change that would break the running code goes in two releases: expand, adding the new shape and keeping the old, then contract, removing the old (ADR-0030).
- A migration that cannot run inside a transaction, such as `CREATE INDEX CONCURRENTLY`, starts with sqlx's `-- no-transaction` line and a comment that says why (ADR-0030).
- sqlx's history table is `public._sqlx_migrations`, named in the postgres adapter's `migrate.rs` and, for sqlx-cli, in `sqlx.toml`; a test fails when the two differ (ADR-0030).
- SQL that looks odd (a partial index, a CHECK) carries a comment that says why (ADR-0007).
- Seeds are local development data, such as the demo user: SQL files in `seeds/`, named like migrations, no two sharing a version (`check-structure`). `barras-api seed` and `reset` apply them in name order, in one transaction, only when `APP_ENV` is `local` and the database is the local one. A seed never ends that transaction with `COMMIT` or `ROLLBACK`: the run fails naming it, and what it did may stay (ADR-0030).
- Reference data that every environment needs, such as the role `trader`, the permission catalog, the plans and the currencies, never goes in a seed: it comes in a migration or from its module's code, since seeds never reach production (ADR-0030).
- Money is `rust_decimal::Decimal` in Rust and `numeric` in Postgres, always with its currency. Fiat uses `numeric(20,2)`; quantities use `numeric(38,18)` (ADR-0008).
- Timestamps are `timestamptz` in UTC. The user's time zone applies only when presenting or grouping, such as a budget's month (ADR-0008).
- Ids are UUID version 7 (ADR-0008).

### Valkey

- Valkey 9 holds the live ticks, the latest quotes, the replay buffer, the rate limits, the email codes' challenges, the nonces of Apple's and Google's sign-in and the passkeys' ceremonies. `barras-adapter-redis`, which keeps the protocol's name, is the one way to it; its client is redis-rs (ADR-0032).
- Every key and channel is named under `barras:` (BAR-5 spec §7).
- `Valkey::new` builds the client from a `ValkeyUrl` without connecting, so `barras-api` serves while Valkey is down. Each connection, the commands' and the subscription's, retries without end, at most a second apart, whatever made it fail; every command gives up after one second, waiting for a connection included (`ValkeyError::NoAnswerInTime`). Each socket keeps itself alive: probed after 10 seconds of silence, then every 5 seconds, and given up after 3 unanswered probes; on Linux, `TCP_USER_TIMEOUT` ends it when data has waited 25 seconds unacknowledged (ADR-0032).
- `EventLog`: each user's events in a capped stream, `barras:rt:user:{id}`, about the last 1,000, which expires a day after its last event. `append` refuses data over 8 KiB as JSON or nested deeper than 32 levels, and a type the gateway sends itself (`RESERVED_TYPES`); its Lua script publishes `<user id> <event id>` on `barras:rt:user` in the same step. `replay` starts after an id, at an id or at the first entry, and answers the events with the stream's last id, the connection's baseline (`last_id` gives it at a join), or `Resync` with that id and a reason: `OlderThanTheStream`, `NewerThanItsLast`, `Recreated`, `NoStream`, `NotInTheStream` or `UnreadableEvent` (ADR-0032).
- `Fanout`: the node's one subscription, to `barras:rt:ticks`, `barras:rt:trends` and `barras:rt:user`. It says `Subscribed` when the subscription is up, the first time and after each drop, and `Dropped` when one that was up drops. At most 4,096 messages wait for it: past that it loses the oldest and says `Subscribed`, so that every connection replays. It pings its connection every 5 seconds, and makes it again when no answer comes (ADR-0032).
- `LatestValues`: each instrument's latest quote, kept as its tick, time included, at `barras:rt:quote:{symbol}` for a time to live (`set_quote`); `quotes` reads many in one `MGET` (ADR-0032).
- `RateLimiter`: fixed windows on Valkey's clock (`TIME`), each counted in one key, `barras:rl:{scope}:{key}:{window}`: right for one Valkey, while a cluster would refuse its script. A scope is 1 to 32 lower-case letters and underscores. A key is typed: `RateKey::peer`, an IPv6 address cut to its /64, an IPv4 address written as IPv6 counted as itself; `RateKey::digest`, a digest in lower-case hex (ADR-0032).
- `ValkeyCodeChallenges` and `ValkeySignInLimits`, identity's `CodeChallenges` and `SignInLimits`. An email code's challenge is a hash at `barras:auth:code:{address digest}`, of the code's digest, the attempts made and the consent version, which expires with the code. One Lua script stores it whole; another weighs a guess in one step, so that concurrent guesses spend exactly the code's attempts and a right code signs in once, and counts the address's wrong guesses of the UTC day at `barras:auth:wrong:{address digest}:{day}`, locked past 10 (`Attempt::Locked`). A guess with no live challenge counts nothing. The limits are the rate limiter's scopes `code_peer`, `code_email_hour`, `code_email_day`, `verify_peer` and `sign_in_peer`, 60 a minute from one client, which the nonce, Apple, Google and the two passkey options routes share. Every `ValkeyError` is `SIGN_IN_UNAVAILABLE`, with it as its source (BAR-14 spec §3.2, §3.9, §3.10).
- `ValkeyNonces`, identity's `NonceStore`: a nonce's digest at `barras:auth:nonce:{hex digest}`, kept with `SET NX PX` for the nonce's 10 minutes, so a digest held already is refused, and spent with `DEL`, which answers whether it was held: each one command, so two sign-ins with one nonce cannot both spend it, and no Lua script. A `DEL` that lands but has no answer within its second is `SIGN_IN_UNAVAILABLE` and leaves the nonce spent: the app asks for a new one (BAR-16 plan R2).
- `ValkeyCeremonies`, identity's `CeremonyStore`: a passkey's ceremony at `barras:auth:ceremony:{ceremony id}`, the id as it is, not digested, holding the ceremony as JSON: its kind, `registration` or `sign_in`, the user of a registration, and the passkey library's state. It is kept with `SET NX PX` for the ceremony's 5 minutes, so an id held already is refused, and taken with `GETDEL`, which answers it and deletes it: each one command, so two finishes with one ceremony cannot both have it, and no Lua script. A value that is not a ceremony, or a `GETDEL` that lands but has no answer within its second, is `SIGN_IN_UNAVAILABLE` and leaves the ceremony spent: the app asks for new options (BAR-95 plan R1).
- A `ValkeyError` is a sentence of a fixed set. Its source, `Cause`, says what lay behind it in the adapter's words and keeps the server's error code alone (`Cause::code()`), never the driver's or the server's text, which can quote a command's arguments (ADR-0032).

### Every outside system is a port

- Every system Barras does not own is reached through a port, implemented by an outbound adapter in `crates/adapters/providers/` (ADR-0012).
- Each outbound adapter has an explicit timeout, retries with backoff and jitter, maps failures to typed errors, shows the attribution its source requires, and has a contract test with recorded responses (ADR-0012).
- Each ingestion job runs on one instance at a time under its own Postgres advisory lock, and records each run in `ingest_runs` (ADR-0013). The jobs and their frequencies are listed in ADR-0013.
- Every outbound adapter is built from the template of `barras-adapter-providers` (ADR-0035):
  - `ProviderClient`: reqwest over rustls on `ring` with the operating system's roots, HTTP/1.1 alone; a connect timeout of 2 seconds, a request timeout of 10 and a body of at most 8 MiB unless the provider's `ClientSettings` say otherwise; the user agent the binary names, `<binary>/<version>`, as `barras-ingest/<version>` (`UserAgent::new`; ADR-0040, proposed); no proxy, and no redirect followed. Only an `https` URL, or an `http` one on a loopback host (`127.0.0.0/8`, `::1` or `localhost`), as a recorded source's, is requested: any other is refused before a request, `PROVIDER_INSECURE_ORIGIN`, and a provider refuses such a base URL when it is built (`BuildError::BaseUrl`). A provider's `Debug` names its source's host alone, never its URL.
  - Every request is a GET. A timeout, a connection error, a 5xx or a 429 is tried again: at most three attempts, each retry after a wait of full jitter, from 250 ms and doubling. A 429's `Retry-After` is waited for up to 30 seconds; a longer one goes back to the caller.
  - `ProviderError` has a stable code: `PROVIDER_TIMEOUT`, `PROVIDER_UNAVAILABLE`, `PROVIDER_RATE_LIMITED`, `PROVIDER_REJECTED` (any other 4xx), `PROVIDER_UNEXPECTED_RESPONSE` (a redirect or another status, too large, not JSON, not the document) or `PROVIDER_INSECURE_ORIGIN` (a URL that is not `https`, nor `http` on a loopback host, never sent). Its sentence quotes no body, query, header or URL, and its source keeps no text of reqwest's or serde_json's.
  - Each provider declares its `Attribution`: the source, the text and the link. A provider's name is snake_case.
  - Its contract tests run it against the testkit's `RecordedSource`, a wiremock server that answers from a recording: each exchange answers one request, those that match the same request in the recording's order, and it fails the test on a request it has no answer for or an exchange no request asked for. A recording names its `origin`, the source's URL and the capture date, or is refused. Recordings live in `tests/fixtures/<provider>/` of the adapter, captured by hand and scrubbed of secrets.
- Email is the template's second shape, `SmtpMailer` of `barras-adapter-providers`, on lettre (ADR-0040, proposed):
  - One URL, a `Secret`: `smtps://`, TLS from the first byte, on port 465 unless it says another; `smtp://`, STARTTLS required, on port 587 unless it says another. Only an `smtp://` URL on a loopback host goes in plaintext, when its server offers no STARTTLS; one that offers it is upgraded and verified, and a certificate refused fails the attempt, never falling back. A user and a password in the URL, percent-encoded, sign in; a path, a query string or a fragment is refused. It shows its host, its port and its mode alone.
  - A connect timeout of 2 seconds and a deadline of 10 on each attempt, up to the server's answer to the message, by which it has succeeded: the QUIT that follows gets what is left of the deadline, and its outcome changes nothing, so a message delivered is never sent again (`SmtpSettings`). The template's retries: a connection or TLS failure, a deadline passed or a 4xx reply is tried again, at most three attempts; a 5xx reply is `PROVIDER_REJECTED` at once. Its sentences quote no address, reply or message.
  - A send is not idempotent and is retried anyway: the message is built once, with its own `Message-ID`, and every attempt sends the same bytes. The sender and every recipient are addresses in ASCII.
  - Its contract tests run it against a scripted SMTP server, in its `src/tests/`, and against the testkit's `MailpitContainer`, in `tests/int_smtp.rs`, which reads the message back through Mailpit's API.
  - In `barras-api` the email codes go through a bounded queue, so that no request waits on the mail server: identity's `CodeMailer` is `QueuedCodeMailer`, which holds a place in the queue before the code is stored, so a full queue, of 1,024 emails, answers `SIGN_IN_UNAVAILABLE` and spends nothing. One task, `MailWorker`, sends them, at most 4 at a time, through `SmtpMailer`. A send that fails logs `a code email was not sent` with its stable code alone, `MAIL_NOT_AN_ADDRESS` for a recipient the mail server cannot take, a code of the log alone; never the address or the code. A message still queued when the process stops is lost (BAR-14 spec §3.3).
- In `barras-api` the key sets of Apple and Google, which identity's `IdTokenVerifier`, the crypto adapter's `IdTokens`, holds in memory, are kept by `KeySetRefresher`, of `apps/api/src/key_sets.rs`: a task per provider, which fetches its set through the providers adapter's `KeySetSource`, at `API_APPLE_KEYS_URL` or `API_GOOGLE_KEYS_URL`, at start, then every 6 hours, and at most once a minute when a token names a key the set lacks; never on a request's path. A fetched set replaces the old one whole; a fetch that fails leaves the set it had, and before the first load is tried again a minute later. Until a provider's set has loaded, its sign-in answers `SIGN_IN_UNAVAILABLE`. A fetch that fails logs `a key set was not fetched` at `warn`, with the provider and the failure's stable code alone: a `ProviderError`'s, or `KEY_SET_NO_USABLE_KEY` for a set in which the verifier can use no key, a code of the log alone (BAR-16 plan R7, R8).
- The jobs run under the runner of `barras-adapter-jobs`, a driving adapter that declares its ports, `JobLock`, `HeldLock` and `RunLog`, which `apps/ingest/src/runner.rs` bridges to the Postgres adapter (ADR-0035):
  - A `Job` has a snake_case, stable name, which names its lock, its metrics and its runs; a schedule; a `RetryPolicy`; a deadline; and a `run` that takes a cancellation token and returns `Result<(), JobError>`. A `JobError` carries a stable code; its message names the code alone. A `Feed` runs until it fails or is cancelled, with no deadline.
  - A job is idempotent: it writes with upserts keyed by natural keys, so a run done twice is harmless.
  - Schedules are in Bogotá time, UTC−5: `Every(interval)` on a grid counted from midnight of 1 January 1970 there, `Daily(time)` and `Monthly(day, time)`, whose day past the month's end is its last.
  - Each try of a slot takes the job's advisory lock without waiting, on a connection of its own detached from the primary pool, with TCP keepalives that free the lock of a dead holder within about 25 seconds. The client gives each wait for the server on that connection 2 seconds, a release's unlock and close together, and drops the connection when they run out, which frees the lock; the runner gives a release 3 seconds. A lock another instance holds skips the slot; so does a slot whose success is recorded already. Both count in `ingest_job_skipped_total`, and neither is recorded.
  - `barras.ingest_runs` holds one row per try and per connection of a feed: `running` at its start, then `succeeded`, `failed` with its code, or `interrupted`. `error_code` is a stable code, never a message. `barras-api migrate` applies its migration; `barras-ingest` migrates nothing. Its job `prune_ingest_runs` deletes, daily at 03:00, the runs that started more than 90 days ago.
  - A failed try is retried in its slot as the job's `RetryPolicy` says: `RetryPolicy::STANDARD`, unless the job sets its own, waits full jitter from a minute, doubling, up to an hour, for five tries in all. A job on `Every` never waits longer than its interval, and a retry that would reach the next slot is left to it.
  - At start, a `Daily` or `Monthly` job whose latest slot has no success runs it once. A panic is recorded `failed` with `JOB_PANICKED`. A try that reaches its job's deadline, `STANDARD_DEADLINE` of 10 minutes unless the job sets its own `deadline()`, is cancelled, aborted 2 seconds later if it has not ended, recorded `failed` with `JOB_TIMED_OUT` whatever it returned once cancelled, and its lock released; it is retried as any failed try is, and logs one warning. A run the shutdown cancelled before its deadline stays `interrupted`. On shutdown the runs are cancelled, then aborted at the end of the runner's grace, 6 seconds in `barras-ingest`, and recorded `interrupted`; the runner waits at most 2 more seconds for those records and releases. `serve` stops waiting for the drain and the runner 9 seconds after the signal, and the pool gets the last second to close.
  - A feed holds its lock for as long as the runner runs, tried every 10 seconds while another instance holds it, and starts again after a run ends, after full jitter from 1 second up to 60. While it runs, its lock is checked every 10 seconds and before each reconnection, by a round trip on the lock's connection within 2 seconds. A lost lock, a check that fails or has no answer within 3 seconds, cancels the run, aborts it 2 seconds later if it has not ended, records it `interrupted`, drops the lock and takes it again.
- Sources are those of ADR-0020. Colombian stocks are end-of-day only until a licence is bought. Yahoo is not used (ADR-0020).
- News is headline and link only: store title, link, date and section, never the body (ADR-0021).
- Suggestions are informational, the same for every user, and carry the disclaimer. The chatbot never recommends buying or selling. Lite sees the top 8 suggestions and the 8 latest headlines; Pro sees all (ADR-0021, ADR-0022).

### Realtime

- One websocket endpoint in `barras-api`, `GET /api/v1/realtime`, served through the realtime door (above). The first frame authenticates with the access token; tokens never appear in a URL, and the gateway never logs, echoes or keeps one (ADR-0011, ADR-0033).
- Tokens are verified through the kernel's `AccessTokenVerifier`. The binary wires the crypto adapter's `AccessTokens`, on the keys of `API_ACCESS_TOKEN_KEYS`, the same that sign identity's tokens, so the gateway and the signed-in routes accept the same tokens; `offline()` wires `RefuseEveryToken`. An in-process test hands in `FixedTokens`, of the kernel's `testing` feature, through `Dependencies`; a process test hands the binary keys of its own, `TestKeys` of the crypto adapter's `testing` feature, and signs its tokens with them (BAR-5 spec §3.3; BAR-14 spec §3.4; ADR-0033).
- Before the upgrade the limiter counts the client's address of `ConnectInfo` (above), canonicalized: 30 upgrades a minute, an IPv6 address by its /64, in Valkey under the scope `connect`. Over it: 429 `RATE_LIMITED` with `Retry-After`. While Valkey's limit cannot be checked, the node counts each address itself, 30 a minute, at most 10,000 addresses a window, 429 past either. A node holds at most 12,000 websockets, each from before its upgrade to its session's end. A node that cannot check the limit, whose subscription is not up, or that holds 12,000 websockets already, takes the upgrade and closes with 1013 at once, without waiting for the client's answer. Every check runs before `on_upgrade` (ADR-0033).
- The first frame, within 5 seconds, is `{"type":"auth","token":…,"lastEventId":…}`. Accepted, the connection joins its user's events, then gets `ready` with `expiresAt`: at once when it resumes with a `lastEventId`; otherwise once its baseline, the stream's last id, is read, and 1013 when that read misses the handshake's deadline. A first frame that is not a readable `auth`, a refused token, or nothing in time: `error` `UNAUTHENTICATED`, then close 4401 (ADR-0033).
- A later `auth` of the same user moves the expiry and is answered `ready` with the new `expiresAt`; any other is answered `UNAUTHENTICATED`, without a close. At the expiry: `error` `TOKEN_EXPIRED`, then close 4401 (ADR-0033).
- Channels: `user:{id}` (private changes and the chatbot stream), by the token alone; `market:{symbol}` (ticks) and `trends` (ranking changes), by `subscribe` and `unsubscribe`, all of a frame's channels or none (ADR-0011, ADR-0033).
- A symbol is 1 to 32 characters of `A-Z 0-9 . - _`. A name no client can ask for, a symbol without a latest quote, or quotes that cannot be read: `UNKNOWN_CHANNEL`. More than 50 market channels: `TOO_MANY_CHANNELS`. Neither closes the socket (ADR-0033).
- Envelope: `{ id, type, ts, data }`. A user event says what changed and the app refetches it; a lost event only delays freshness (ADR-0011). `ts` is RFC 3339 in UTC with exactly three digits of the second, cut rather than rounded. The gateway's own events carry a UUID v7 id; only a user's event carries the id of its stream, which a client can resume from. The document describes every user event with `UserEvent`, listed under `user:{id}`: that id, a `type` other than the gateway's five, `ts`, and `data` as an object (ADR-0033).
- `error`'s data is `{ code }` alone, and never quotes a frame: `UNAUTHENTICATED`, `TOKEN_EXPIRED`, `MALFORMED_FRAME`, `UNKNOWN_CHANNEL` or `TOO_MANY_CHANNELS`. `tick`'s data is `{ symbol, quote }`; `trend`'s is the producer's value as given. A member of a client frame that the gateway does not know is ignored (ADR-0033).
- A user event never takes a type of the gateway's own events, `ready`, `error`, `resync`, `tick` or `trend`: `EventLog::append` refuses it (`RESERVED_TYPES`), and the gateway drops it (`RESERVED_EVENT_TYPES`); a `barras-api` test keeps the two lists equal (ADR-0033).
- The app resumes with `lastEventId`; the replay buffer is a capped Valkey stream (ADR-0011, ADR-0032). Each user with a connection on a node has a hub there, which reads the user's stream one call at a time: replays in pages of 100, each read once the session has sent the last. A session never sends an id at or below the last it sent. A `lastEventId` that is no event id, or after which the stream no longer holds every event, is answered `resync`, and the connection stands at the stream's last id. A read that fails is made again after a backoff, from 1 second doubling up to 30 (ADR-0033).
- When the node's subscription comes back, every connection replays from where it stood, each hub's first read after a random wait of up to a second, however long its backoff had grown, and its backoff starts over (ADR-0033).
- Ticks are coalesced to at most one update per second per instrument per connection, always the newest; trends go as they come, the newest when the connection was busy. On subscribe the app gets the current value first: the newer, by its time, of the node's tick and the latest quote. Ticks and trends are never replayed (ADR-0011, ADR-0033).
- A slow connection loses old ticks and never blocks the others. User events wait in a queue of 256 per connection: a live event that finds it full closes the connection with 4008 (ADR-0011, ADR-0033).
- A ping every 25 seconds; 60 seconds without a frame from the client, a pong included, close with 4408. A frame or a message over 16 KiB closes with 1009; the read buffer is 4 KiB. After the handshake, three unreadable frames in a row close with 1008. So do messages past a client's budget, 64 at once and then one a second, pings and pongs included: tungstenite folds a message's frames into one, so the budget counts messages. So does a ninth connection of one user on a node, each counted until its session ends (ADR-0033).
- A socket keeps at most 64 KiB for writing, and the gateway sends no frame over 32 KiB. A send gives up after 60 seconds, and the session ends, counted as `lost`; before `ready`, at the handshake's deadline and the close's grace (ADR-0033).
- The close codes, which `x-realtime` lists with their meanings: 1001 shutdown; 1008 a rule broken; 1009 too big; 1013 try again later; 4008 fell behind; 4401 no accepted token, or an expired one; 4408 silent (ADR-0033).
- On shutdown each socket gets `Close(1001)` and up to 2 seconds for its answer; the gateway aborts the sessions still open 3 seconds after. `barras-api` runs it beside the HTTP drain, within its 10 seconds (ADR-0033).
- `barras-ingest` publishes ticks to Valkey; each API node subscribes once and fans out in memory (ADR-0011, ADR-0032).
- `build_app` takes `Dependencies`: the metrics, the probes, the `verifier`; `identity: IdentityPorts`, the ports of identity's use cases and the clock by which the app also judges an access token's expiry, which `IdentityPorts::wire` builds in the binary, on the pools, Valkey, `IdentityCrypto`, which holds the token keys, the crypto adapter's `IdTokens`, which the key-set refresher loads, the HMAC key and the relying party of the passkeys, on which it builds the crypto adapter's `Passkeys`, and the email queue, without connecting, and `IdentityPorts::offline()` builds answering `IDENTITY_UNAVAILABLE` or `SIGN_IN_UNAVAILABLE`, as Postgres or Valkey down would; `valkey: Option<Valkey>`, `connect_limiter: Option<Arc<dyn ConnectLimiter>>`, which takes the place of the limit the wiring builds: `None` in the binary and in `offline()`; only the load smoke hands one in; and `proxy_hops: ProxyHops`, from `API_PROXY_HOPS` in the binary. `offline()` has no Valkey: its gateway's ports answer unavailable, and it has no feed; no proxy, `ProxyHops::NONE`; and identity's offline ports (ADR-0033, ADR-0036; BAR-15 plan R15).
- The gateway's metrics: `realtime_connections_open`; `realtime_closes_total`, by `code`, a close code, `client`, `lost` or `aborted`, a session the shutdown aborted; `realtime_events_sent_total`, by `type`, `ready`, `error`, `resync`, `tick`, `trend` or `user`; and `realtime_ticks_dropped_total` (ADR-0033).

### Logging, observability and configuration

- `tracing` with JSON output in every deployed environment. Log at boundaries and on failure (ADR-0015).
- `APP_ENV=local` writes readable lines; any other value writes one JSON object per line with exactly the keys `timestamp` (RFC 3339, UTC), `level`, `target`, `fields` (the event's fields, `message` included) and, inside a span, `spans`. Whatever an event or a span records stays inside `fields` or `spans` (ADR-0026).
- Every event has a message, as in `tracing::info!(%addr, "listening")`: the process tests read `fields.message` of each line.
- sqlx's event for each statement has none, so the pools turn it off. A statement slower than 250 ms is logged at `warn`, target `sqlx::query`, with its SQL and its duration, never a value bound to it (ADR-0030).
- The logs drop every event and span of the passkeys library, under the targets that begin with `webauthn_rs`, `webauthn_rs_core`, `webauthn_attestation_ca` and `crypto_glue`, at every level: it logs the bytes of an authenticator data its parser refuses, a part of the request's body, and at `debug` and `trace` a ceremony's state and the platform's answer (ADR-0015, ADR-0041).
- Never log credentials, tokens or request bodies (ADR-0015). The request log records the method, the route template (or `unmatched`), the request id, the status and the duration, never a header, the query string or the body (ADR-0029).
- A 5xx logs one `error` event, `request failed`, with its code, status and detail; a handler panic also logs the panic hook's event (ADR-0026, ADR-0029).
- A panic message never formats a value the caller sent: every panic is logged with its payload, by the panic hook and, for a handler's, in the detail of `request failed` (ADR-0026, ADR-0029).
- `GET /api/v1/health` (ready: `ok`, `degraded`, or 503) and `GET /api/v1/health/live` are public and never name a dependency. Every probe runs at once, with 2 seconds to answer (ADR-0015, ADR-0029). Readiness requests share one run of the probes, on both ports, and the reports of a run that ended less than a second ago are given again (ADR-0031). `barras-api` has a critical probe per pool, `postgres` and `postgres-read`, or `postgres` alone when one pool serves both roles (ADR-0030), and an optional one, `valkey`: without Valkey the HTTP API still answers, so readiness is `degraded`, while the realtime gateway closes each new socket with 1013 (ADR-0033). `barras-ingest`'s internal `GET /health` has one probe, `postgres`, critical: no job runs without its lock and its record, so while Postgres is down it answers 503 and the binary goes on serving (ADR-0035).
- A probe's error is one sentence of a fixed set, such as `no connection within 2 seconds` or `the server refused it with SQLSTATE 28P01`: never a URL, a user name, a password, or a driver's or a server's text (ADR-0031). The `valkey` probe's are `no answer within 1 second`, `the connection was refused`, `the connection failed`, `the server refused it with <code>`, `the server refused it`, `the server answered outside the protocol` and `the client failed` (ADR-0032).
- Per-dependency detail and Prometheus metrics are only on an internal port: `GET /health` and `GET /metrics`, with no `/api/v1` prefix, no envelope and none of the public middleware, and not in `openapi.json` (ADR-0015, ADR-0029).
- The metrics live in a registry the composition root creates and hands over; nothing is global. A label takes bounded values: the route template, never the path (ADR-0029). The realtime gateway registers its own in the HTTP adapter's registry (`Metrics::registry()`), so that the internal `/metrics` serves both (ADR-0033). In `barras-ingest` the job runner registers its own in the same way, and `ProviderMetrics::register` the providers' in the registry it is handed: `ingest_job_runs_total` by `job` and `outcome`, `ingest_job_run_seconds`, `ingest_job_skipped_total`, `ingest_job_last_success_timestamp_seconds` and `ingest_feed_connected`, each by `job`; `provider_requests_total` by `provider` and `outcome`, one per attempt, and `provider_request_seconds` by `provider` (ADR-0035). `barras-api` registers the providers' in the HTTP adapter's registry, for its mail server, `smtp` (ADR-0040, proposed), and for the key sets, `apple_keys` and `google_keys` (BAR-16 plan S7).
- Each binary loads one typed configuration from the environment at start and refuses to boot when a variable is missing or not valid. It prints one line per problem to standard error, all at once, naming the variable and what is expected and never the value, and exits non-zero before it opens a socket (ADR-0016, ADR-0026).
- Every variable is required; there is no default in code. An empty value counts as missing (BAR-3 spec §8.1).
- The variables: `APP_ENV` (`local`, `staging` or `production`) and `LOG_LEVEL` (`trace`, `debug`, `info`, `warn` or `error`), read by both binaries; `API_BIND_ADDR`, `API_INTERNAL_BIND_ADDR`, `API_DATABASE_URL`, `API_DATABASE_READ_URL` (the primary's URL when there is no replica), `API_DATABASE_POOL_SIZE`, `API_VALKEY_URL`, `API_PROXY_HOPS` (how many proxies in front of the public port append to `X-Forwarded-For`, a whole number from 0 to 8: `0` locally, `1` behind the load balancer), `API_ACCESS_TOKEN_KEYS` (the keys of the access tokens, `<kid>:<standard base64 of the PKCS#8 DER of an Ed25519 key>`, one or more separated by commas, each kid of its own and 1 to 64 characters of `A-Z a-z 0-9 . _ -`: the first signs, every one verifies), `API_HMAC_KEY` (32 bytes in standard base64, the key of the HMACs of the addresses and the codes), `API_SMTP_URL` (the mail server, by the rule of `SmtpMailer`), `API_EMAIL_FROM` (the address the email codes come from), `API_APPLE_AUDIENCES` and `API_GOOGLE_AUDIENCES` (the audiences an ID token of each provider may name, the app's bundle id for Apple and its OAuth client ids for Google: one or more separated by commas, each 1 to 255 characters of `A-Z a-z 0-9 . _ -`), `API_APPLE_KEYS_URL` and `API_GOOGLE_KEYS_URL` (where each provider publishes the keys of its ID tokens, by the rule of `ProviderClient`: `https`, or `http` on a loopback host), `API_PASSKEY_RP_ID` (the relying party of the passkeys: a lower-case DNS name of 1 to 253 characters, its labels of 1 to 63 characters of `a-z 0-9 -`, neither starting nor ending with `-`, the last starting with a letter, so no IP address; `localhost` locally), `API_PASSKEY_ORIGINS` (the origins the apps send, one or more `https://<host>` separated by commas, each host the relying party or a name under it, by the same rule, without a port, a path, a query string or a fragment; an origin outside the relying party, which the passkeys' library refuses, is named under it), `API_ANDROID_APPS` (the Android apps that may use the passkeys, one or more `<package>@<fingerprint>` separated by commas: the package two or more segments joined by `.`, each a letter then letters, digits or `_`, at most 255 characters; the fingerprint the SHA-256 of its signing certificate, 32 pairs of hex digits joined by `:`, in either case; a package signed by two certificates listed twice; the Android origins come from it, so `API_PASSKEY_ORIGINS` holds `https://` origins alone) and `API_APPLE_APP_IDS` (the iOS apps that may use the passkeys, one or more `<team id>.<bundle id>` separated by commas: the team id 10 characters of `A-Z 0-9`, the bundle id 1 to 155 characters of `A-Z a-z 0-9 . -`), read by `barras-api`; `INGEST_INTERNAL_BIND_ADDR`, `INGEST_DATABASE_URL` and `INGEST_DATABASE_POOL_SIZE`, read by `barras-ingest`. `barras-api migrate` reads only `API_DATABASE_URL`, and `seed` and `reset` only `APP_ENV` and `API_DATABASE_URL` (ADR-0030, ADR-0032, ADR-0035, ADR-0036; BAR-14 spec §5; BAR-16 plan R3; BAR-95 plan R7).
- Outside `APP_ENV=local`, `barras-api` refuses the keys of `.env.example`, which are public, by their fingerprints: the SHA-256 of each access token key's public half, and of the HMAC key. Each is named as not valid, expecting a key of its own, through `Environment::refuse`, which records a problem for a variable whose value is one of its type but breaks a rule only the caller knows (BAR-14 spec §5).
- Every variable that holds a credential is a `Secret<T>` of `barras-bootstrap`: `Debug` and `Display` print `[redacted]`, it implements no `Serialize`, and only `expose()`, or `into_exposed()`, which hands the value over to the code that keeps it, as the token signer its keys, reach the value. So a configuration that derives `Debug` shows no password (ADR-0016). `API_ACCESS_TOKEN_KEYS`, `API_HMAC_KEY` and `API_SMTP_URL` are each a `Secret`, and none of their values has a `Debug` (BAR-14 spec §5).
- A database URL is a `postgres://` or `postgresql://` URL that names its host, port, user, password and database, one host and no IPv6 address in brackets. Its query string is absent, or exactly `sslmode=verify-full` and `sslrootcert=<absolute path>`, both or neither, each once: any other parameter or mode, one of the two alone, or an empty query string is refused. Any other URL is refused at start, by its variable's name. So no part of it comes from the `PG*` variables or `~/.pgpass`. With the two, every connection verifies the server against the system's roots plus that root, its name included; without them, it is plaintext. The adapter sets the mode itself, so `PGSSLMODE` and `PGSSLROOTCERT` never decide; sqlx still reads the variables of the settings no URL of ours carries, such as `PGSSLCERT`, `PGSSLKEY` and `PGOPTIONS`, so no environment of ours sets one (ADR-0030, ADR-0036). `INGEST_DATABASE_URL` follows the same rule. `barras-ingest` builds one pool from it, without connecting, of at most `INGEST_DATABASE_POOL_SIZE` connections, for the run records and the probe; the jobs' locks hold connections outside it (ADR-0035).
- `API_VALKEY_URL` is a `redis://` URL, or a `rediss://` one, which connects over TLS and verifies the server against the system's roots, its name included. It names its host and its port, with no query string, through which the driver would take settings the client sets itself, and no fragment, through which it would skip the check of the server (`#insecure`), an empty one of either included. Any other is refused at start, by its variable's name. It is a `Secret`, since a deployed one may carry a user and a password (ADR-0032, ADR-0036).
- The server, not the binary, refuses plaintext: a database URL without the two parameters, or a `redis://` URL, connects in plaintext in every `APP_ENV`, as the local services need, and a server that requires TLS refuses it: a Postgres that takes a network connection over `hostssl` alone answers SQLSTATE 28000. `.env` cannot carry a database URL with TLS, since its rule allows no `?` or `&`. A certificate refused reads as an outage, in a sentence of the probes' sets: `the connection failed: invalid data` for Postgres, `no answer within 1 second` for Valkey (ADR-0036).
- Every variable is listed in `.env.example`, with a value that works on a developer machine (ADR-0016). The e2e tests check it both ways: each binary's variables are in the file, and each variable in the file is read by `barras-api` or starts with `INGEST_`, and is read by `barras-ingest` or starts with `API_`. So a variable that one binary alone reads takes its prefix. A value holds only letters, digits and `. _ : / @ % + , = [ ] -`, which a shell and a dotenv loader read the same way (`env_file` in `barras-testkit`).
- Only `Environment::from_process` of `barras-bootstrap` reads the environment of a binary (ADR-0016, ADR-0026). clippy denies `std::env::var`, `std::env::var_os`, `std::env::vars` and `std::env::vars_os` (`clippy.toml`); that function carries one `#[allow(clippy::disallowed_methods)]`, and two more exist. One is the test-support exception: the testkit's process helper reads `LLVM_PROFILE_FILE` and passes it to each binary it starts, so that the binary's coverage is measured (`crates/testkit/src/process.rs`; ADR-0027). The other is the postgres adapter's build script, which reads `SQLX_OFFLINE` and, when it is unset, sets it to `true` for the adapter's own compilation: a build-time read, which no binary makes (`crates/adapters/postgres/build.rs`; ADR-0030). Review covers the rest, such as a library that reads a variable itself: `build_runtime` of `barras-bootstrap` gives tokio its worker count, so it never reads `TOKIO_WORKER_THREADS` (ADR-0029). The providers' client reads no proxy from the environment, while `rustls-platform-verifier` reads the system's roots, on Linux where OpenSSL would, `SSL_CERT_FILE` and `SSL_CERT_DIR` included: the system's own configuration of its roots (ADR-0035). sqlx and redis-rs read the system's roots through rustls-native-certs, for which `SSL_CERT_FILE` or `SSL_CERT_DIR`, when set, take the place of the system's store; sqlx adds a database URL's `sslrootcert` to them. The runtime image's base sets `SSL_CERT_FILE=/etc/ssl/certs/ca-certificates.crt`, the roots of all three clients there (ADR-0036).
- After SIGTERM or Ctrl-C a binary stops accepting connections, gives the requests in flight at most 10 seconds, and exits 0 (ADR-0029). The drain never waits for a websocket, so `barras-api` closes them with 1001 beside it, within the same 10 seconds (ADR-0033). After the drain, `barras-api` stops its email worker and ends the sends in flight: an email still queued is lost, and its person asks for a new code (BAR-14 spec §3.3). At the signal, before it logs `shutting down`, `barras-api` stops fetching the key sets of Apple and Google, a fetch in flight included, which logs nothing; the sets loaded stay for the requests in flight (BAR-16 plan R7).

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

### Test tiers

- A test target's file name decides its tier, so a new test has nothing to register (ADR-0027):
  - `tests/e2e_*.rs` drives a whole binary: its app in-process with the HTTP adapter's `TestClient`; its app in process, wired by `build_app` and served by `serve` on ports of `127.0.0.1`, reached on a real socket, as the realtime gateway's tests reach it, since no upgrade happens through `TestClient` (ADR-0033); or its real process with the testkit's `BinaryCommand`.
  - `tests/int_*.rs` drives one adapter against a real outside system: a throwaway Postgres container, from BAR-4, a Valkey one, from BAR-5, or a Mailpit one, from BAR-15.
  - `just test` runs every other test, with no Docker; `just test-int` runs the `e2e_` and `int_` targets. `just test-int` and `just test-cov`, and so `just verify` and the `pre-push` hook, need Docker running (ADR-0027, ADR-0030).
- A test that needs a database starts its own container with the testkit's `PostgresContainer::start()`: the image of `compose.yaml`, `fsync` off, its port on `127.0.0.1` alone, and an empty database `barras` that no other test touches. The test applies the migrations it needs (ADR-0030). `start_tls(&certificate)` serves TLS with a certificate of a `TestAuthority`, and takes a network connection over `hostssl` alone, so it refuses plaintext as a deployed server does; `verified_url(&authority)` is its URL with `sslmode=verify-full` and the authority's root (ADR-0036).
- A test that needs Valkey starts its own container with the testkit's `ValkeyContainer::start()`: the image and the command of the `valkey` service of `compose.yaml`, which turns persistence off (`--save "" --appendonly no`), and its port on `127.0.0.1` alone. `start_restartable()` publishes it at a port the testkit picks, so that `stop` and `start_again` keep it; `start_with_arguments` adds arguments to the command; `pause` and `unpause` freeze it with its connections open; `cli` runs `valkey-cli` inside it (ADR-0032). `start_tls(&certificate)` listens for TLS alone, at a `rediss://` URL, without client certificates, and its `cli` speaks TLS (ADR-0036).
- A test that needs an SMTP server starts its own with the testkit's `MailpitContainer::start()`: the image of the `mailpit` service of `compose.yaml`, holding no message, its SMTP and API ports on `127.0.0.1` alone; `start_tls(&certificate)` requires STARTTLS with a certificate of a `TestAuthority`. It gives its URLs alone: the testkit takes no HTTP client, so a test reads Mailpit's API with the providers adapter's reqwest (ADR-0040, proposed).
- `TestAuthority::new(env!("CARGO_TARGET_TMPDIR"))` is a certificate authority of one test, made with rcgen on `ring`, its root in a file, `root_path()`, removed when it is dropped. `server_certificate()` names `127.0.0.1` and `localhost`; `server_certificate_for(name)` names another host, which a client must refuse. A test cannot change its own environment without `unsafe`, so a process test hands the binary `SSL_CERT_FILE` at the authority's root, as `e2e_tls` of `barras-api` does (ADR-0036).
- The container is removed when the value is dropped, a panic included, and when the test is stopped with SIGTERM or SIGINT. Only SIGKILL leaves one behind, which the label `barras-test=1` finds (ADR-0030).
- Docker not running fails the test; no test skips itself (ADR-0030).
- No test reaches the local database, the local Valkey or the local Mailpit, nor Apple or Google: every URL a test connects to comes from a container or a recorded source it started, the testkit reads no environment variable but the coverage profile its process helper hands on, and the process tests hand each binary its whole environment, `API_VALKEY_URL`, `API_SMTP_URL`, `API_APPLE_KEYS_URL`, `API_GOOGLE_KEYS_URL` and `INGEST_DATABASE_URL` at a closed port, at a container of their own or, for the key sets, at a recorded source of their own, and `API_ACCESS_TOKEN_KEYS` and `API_HMAC_KEY` from the crypto adapter's `TestKeys`, so that a test that runs `barras-api` outside `APP_ENV=local` starts it (ADR-0030, ADR-0032, ADR-0035; BAR-14 spec §5; BAR-16 plan R3).
- The testkit's `WebSocketClient` is the websocket client of the tests and the load smoke: one `ws://` connection with a read buffer of 4 KiB, which sends JSON, raw and oversize frames, and reads the server's frames and its close, each within a deadline; `try_connect_with_headers` adds headers to the upgrade, as a proxy adds `X-Forwarded-For`. An upgrade is tested on a real socket, never through `TestClient` (ADR-0033, ADR-0036).
- The gateway closes every socket with 1013 until the node's subscription is up, so a test of a node that has just started tries again on 1013, as the `e2e_` tests of the gateway do (ADR-0033).
- The load smoke is an example, `apps/api/examples/load_smoke.rs`: no tier runs it, coverage does not measure it (ADR-0027) and `check-structure` does not read it, but `just lint` lints it. Its node is the app of `barras-api` as `build_app` wires it and `serve` serves it, not the binary as deployed: an example builds against the dev-dependencies, so it carries their features, `barras-kernel`'s `testing` and hyper-util's `http2` and `server-auto` among them, which the release build of `just build` leaves out (ADR-0030, ADR-0033).
- An adapter's tests that need its `testing` feature live in `src/tests/`, declared `#[cfg(test)] mod tests;`: under `tests/` they would need a dependency of the adapter on itself (ADR-0027).
- A provider's contract tests run it against the testkit's `RecordedSource`, a wiremock server on `127.0.0.1`. They need the providers adapter's `testing` feature, so they live in its `src/tests/`; they need no Docker, so `just test` runs them, not `just test-int`. A job's test in `barras-ingest` hands its own jobs to `build_app` through `Dependencies`, as the binary hands in none (ADR-0035).
- A test still running after two minutes is killed and fails under its own name (`.config/nextest.toml`).

### Coverage

- At least 95% of the production lines of `crates/kernel` and of each module crate, each on its own, and 85% of the production lines of the measured crates together (ADR-0017, ADR-0027).
- `just test-cov` measures every test once with cargo-llvm-cov; then `cargo xtask check-coverage` prints each crate's figure and fails under either bar. `just verify` and CI run it.
- Production lines leave out every item marked exactly `#[cfg(test)]`, at any depth. Measured: the `src/` of the kernel, the modules, the adapters, `crates/bootstrap`, `crates/xtask` and the apps, a binary started by a process test included. Not measured: `barras-testkit`, `workspace-hack`, `tests/`, `benches/`, `examples/`, `build.rs` and the doctests (ADR-0027).
- A source that holds a function body outside test code must be in the report, so a crate whose tests never run fails (ADR-0027).
- `check-coverage` refuses these shapes in a measured `src/`, naming the file and the line (ADR-0027):
  - Outside test code: `#[cfg(test)]` on anything but an item; a `cfg` that names `test` in another form than `test` or `any(test, feature = "…")`; a `cfg` or `cfg_attr` predicate built from anything but `test`, `feature = "…"`, `debug_assertions`, `unix`, `windows` and the `target_*` keys with `all`, `any` and `not`, or with `not` around a feature or `debug_assertions`; a predicate that names `coverage`, a `coverage(…)` attribute, a `cfg_attr` that applies `cfg`; a test attribute (`#[test]`, `#[tokio::test]`) outside a `#[cfg(test)]` item; a module named `tests`, or an out-of-line one named `*_tests`, without `#[cfg(test)]`; the keyword `mod` or a test attribute in a `macro_rules!` body.
  - Anywhere: `#[path]`; `include!` other than `include!(concat!(env!("OUT_DIR"), "…"))`, and a `use` that names `include`; an out-of-line `#[cfg(test)]` module not named `tests`, or an out-of-line module inside test code that is not named `tests` and does not sit in a module named `tests`.
  - Files: a `*_tests.rs` or `*-tests.rs` file, an `examples` or `benches` folder, a symlink or a special file; a source over 1 MiB; brackets nested deeper than 256 levels.
- So test code is inline under `#[cfg(test)]`, in a `tests.rs` file, or under a `tests/` folder in `src/`. Such a file is read only for `#[path]` and `include` (ADR-0027).
- The kernel and the modules have no build script (`no-build-script`, `check-arch`; ADR-0024).

## Code style

- Follow [`docs/standards/code-standard.md`](docs/standards/code-standard.md): comments, duplication, naming, size, error handling. Where it and the module anatomy disagree on structure or naming, the module anatomy wins (spec §9).
- Comment why, never what (code standard).
- `unsafe` is forbidden (`unsafe_code = "forbid"` in `Cargo.toml`; spec §9).
- clippy runs with zero warnings. It denies `unwrap`, `expect`, `panic!`, `dbg!` and printing to stdout or stderr outside tests, and `todo!`, `unimplemented!` and reading the environment with `std::env::var`, `var_os`, `vars` or `vars_os` everywhere (`[workspace.lints]`, `clippy.toml`; spec §9).
- Every crate inherits the workspace lints with `[lints] workspace = true` (`Cargo.toml`). `crates/workspace-hack` is the exception: it holds no code, and its own `[lints.cargo]` table allows cargo's unused-dependency lint (ADR-0024).
- No `#[allow]` without the reason on the same line, as in `#![allow(clippy::print_stdout, clippy::print_stderr)] // a CLI: its output is the product` (spec §9).
- clippy's test exemption covers only `#[test]` functions and `#[cfg(test)]` modules. So an integration-test crate (`tests/*.rs`), `barras-testkit` and a member's `testing` module need a crate- or module-level `#![allow(clippy::unwrap_used, clippy::expect_used)]`, its reason on the same line, to use `unwrap` or `expect` in their helpers, as the files in `crates/xtask/tests/` do (`clippy.toml`).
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
- An ADR is `docs/adr/NNNN-kebab-case-title.md` with the next free number: numbers start at 0001, are unique and leave no gap. Its first line is `# ADR-NNNN: Title` (ADR-0001; `check-structure`).
- Its status line is `Status: Proposed` until the owner accepts it, then `Status: Accepted`, or `Status: Superseded by ADR-NNNN`, which names another ADR that exists (ADR-0001; `check-structure`).
- It has the sections Context, Decision and Consequences (ADR-0001).
- Add its row to the index [`docs/adr/README.md`](docs/adr/README.md) in the same pull request. The index links no ADR that does not exist, and `docs/adr/` holds regular files alone: no folder, link or special file (ADR-0001; `check-structure`).
- A decision changes only through a new ADR. The old one gets `Superseded by ADR-NNNN`, and its Decision is not rewritten (ADR-0001).
