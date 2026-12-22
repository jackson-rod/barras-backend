# barras-backend

Barras is a mobile app with which people in Colombia organize their personal finances: accounts, spending, budgets, goals and, for those who have them, investments. It also shows prices, official figures and headlines. This repository is its backend, one Rust Cargo workspace whose hexagonal layers are separate crates. It builds two binaries: `barras-api` serves the app over HTTP and websockets, and `barras-ingest` reads the outside data sources. The [work plan](docs/backlog/work-plan.md) lists the tickets that build it, in order. The rules every contributor follows are in [CLAUDE.md](CLAUDE.md), and how we work day to day is in [CONTRIBUTING.md](CONTRIBUTING.md).

> **Keep this file current.** A new developer must be able to run the project on the first try from this README. Whenever a step, a service, a port or a command changes, change this README in the same pull request.

## What you need

| Tool | Version | Why |
| --- | --- | --- |
| Rust, through rustup | Rust 1.100.0 with rustfmt, clippy and llvm-tools, pinned by `rust-toolchain.toml`; rustup 1.28.0 or newer | Compiles, formats, lints and measures the workspace. `just setup` runs `rustup toolchain install` with no argument, which installs the pinned toolchain from rustup 1.28.0 on |
| just | Set up with 1.59.0; a newer one is expected to work | Runs every command in the `justfile` |
| lefthook | Set up with 2.2.2; a newer one is expected to work | Runs the git hooks in `lefthook.yml` |
| uv | Set up with 0.13.10; a newer one is expected to work | Installs Python and the quality tools (`just setup`), and runs them (`just quality`) |
| cargo-nextest | 0.9.152, installed by `just setup` | Runs the tests |
| cargo-deny | 0.20.2, installed by `just setup` | Checks advisories, licences, sources and the layer bans (`just deny`, `just check-arch`) |
| cargo-hakari | 0.9.39, installed by `just setup` | Generates `crates/workspace-hack` (`just hakari`, `just hakari-check`) |
| cargo-llvm-cov | 0.9.1, installed by `just setup` | Measures coverage (`just test-cov`) |
| watchexec | 2.8.0, installed by `just setup` | Restarts a binary when the code changes (`just dev`, `just dev-ingest`) |
| sqlx-cli | 0.9.1, installed by `just setup`, with Postgres support and its `sqlx-toml` feature | Creates migrations and shows their status (`just db-migrate`, `just db-status`); applies them to a throwaway database and writes or checks `.sqlx/` (`just db-prepare`, `just db-check`) |
| OpenTofu | 1.13.11, installed by `just setup` from its release archive, refused unless it has the SHA-256 the `justfile` pins; macOS or Linux, on arm64 or x86-64 | Checks the infrastructure code of `infra/` (`just infra-check`) |
| Python | 3.13.18, installed by uv from `tools/quality/.python-version`: nothing to install | Runs the quality tools |
| crapper, dryer and mutator | Pinned by commit in `tools/quality/pyproject.toml`, installed by `just setup`; they need macOS 15 or newer, or Linux with glibc 2.34 or newer, where their parser has wheels | The quality report, run by `just quality`: the CRAP score of each function, functions alike in structure, and the mutants the tests miss |
| Docker | Required, with `docker compose`; Docker Desktop has both | Runs the local Postgres and Valkey of `compose.yaml` (`just db-up`), the throwaway Postgres of `just db-prepare` and `just db-check`, the containers of the `int_` and `e2e_` tests, the Valkey of the load smoke (`just load-smoke`), and the Postgres of the load test of Home (`just load-dashboard`) |
| Postgres | 18, run by Docker from `compose.yaml`: nothing to install | The database |
| Valkey | 9, run by Docker from `compose.yaml`: nothing to install | Live ticks, latest-quote cache, replay buffer, rate limits: the BSD-licensed fork of Redis, in place of Redis 8 ([ADR-0032](docs/adr/0032-valkey-in-place-of-redis.md)) |

- Install rustup, just, lefthook, uv and Docker yourself. On macOS with Homebrew: `brew install rustup just lefthook uv`, and Docker Desktop from Docker's site.
- Homebrew's rustup is keg-only: `cargo` is not on your `PATH` until you add `$(brew --prefix rustup)/bin` to it. Tools installed by `cargo install` (cargo-nextest, cargo-deny, cargo-hakari, cargo-llvm-cov, watchexec, sqlx-cli) live in `$HOME/.cargo/bin`, which must be on the `PATH` too; `just setup` puts OpenTofu's `tofu` there as well.
- In a checkout you already have, run `just setup` again whenever the `setup` recipe changes: `just verify`, and so the `pre-push` hook, needs every tool it installs but the quality tools, which only `just quality` runs. Since BAR-4 it installs sqlx-cli; since BAR-93 it needs uv, and installs the quality tools; since BAR-12 it installs OpenTofu; since BAR-109 it installs sqlx-cli 0.9.1.
- An editor's Rust support may want the source of the standard library. `rustup component add rust-src`, run inside the repository, adds it to the pinned toolchain; nothing else needs it, so `rust-toolchain.toml` leaves it out.

## First run

```bash
git clone https://github.com/jackson-rod/barras-backend.git  # get the code
cd barras-backend                                           # every command runs from the repository root
git switch develop                                          # the integration branch: every work branch starts here
just setup                                                  # installs the pinned Rust toolchain, the cargo tools, sqlx-cli, OpenTofu, the git hooks and the quality tools
just verify                                                 # every check, the tests under coverage and the release build; must end without error
cp .env.example .env                                        # the variables the binaries read, with values for this machine
just db-up                                                  # starts the local Postgres and Valkey of compose.yaml, on 127.0.0.1:5433 and 127.0.0.1:6380
just db-reset                                               # rebuilds it: every migration, then the seeds
just dev                                                    # runs barras-api, and restarts it when the code changes
```

The first `just setup` compiles the cargo tools from source and takes several minutes. `just verify` needs the network, for cargo-deny's advisory database and, until they are under `target/tofu/`, the providers of `just infra-check`, and Docker running, for the throwaway Postgres containers of `just db-check` and the Postgres and Valkey containers of the tests.

With the values of `.env.example`, `barras-api` listens on two addresses:

| Address | What answers |
| --- | --- |
| `http://127.0.0.1:8080/api/v1` | The public API. `GET /api/v1/health/live` answers while the process runs; `GET /api/v1/health` answers whether it can take traffic. The realtime gateway answers on the same port, at `ws://127.0.0.1:8080/api/v1/realtime`: until BAR-15 it refuses every token, so a socket that sends one gets `UNAUTHENTICATED` and closes with 4401 |
| `http://127.0.0.1:9080` | The internal port, for operators: `GET /health`, the health of each dependency, and `GET /metrics`, the Prometheus metrics |

`just dev-ingest` runs `barras-ingest`, whose internal port, `http://127.0.0.1:9081`, answers the same `GET /health` and `GET /metrics`. It keeps its jobs' locks and runs in the database of `INGEST_DATABASE_URL`, the local one in `.env.example`, and serves while that is down too, its `GET /health` answering 503. A binary that misses a variable, or reads one it cannot use, names each such variable and does not start; `just dev` stops before it builds anything when `.env` is missing, or holds a line that is not blank, a `#` comment or `NAME=value` with a value of letters, digits and `. _ : / @ % + , = [ ] -`, which it names by its number.

## The local database

- The local database is the `postgres` service of `compose.yaml`: Postgres 18 in Docker, on `127.0.0.1:5433`, so that it never clashes with a Postgres of your own on 5432. Its user, password and database are all `barras`, as `.env.example` says.
- The routine: `just db-up` starts it and waits until it accepts connections; `just db-reset` drops the database and creates it again, with every migration and then the seeds; `just dev` serves against it. `just dev` serves while the database is down too: `GET /api/v1/health` then answers 503, and the internal `GET /health` says why.
- `just db-down` stops it, and its data stays in a Docker volume. It does not start on its own when Docker or the machine restarts: run `just db-up` again.
- A checkout from before the database: run `just setup` again, which installs sqlx-cli; add the three `API_DATABASE_*` variables of `.env.example` to your `.env`, since `barras-api` refuses to start without them; then `just db-up`.
- A Postgres of your own instead, such as a native one: point `API_DATABASE_URL`, `API_DATABASE_READ_URL` and `INGEST_DATABASE_URL` at it. `just db-seed` and `just db-reset` change a database only when `APP_ENV` is `local`, the database is on this machine, and its server started with `cluster_name = 'barras-local'`: add that line to its `postgresql.conf`, then restart it. A port of this machine can lead to another machine, so they refuse any other server.
- A `.env` from before the job runner: add `INGEST_DATABASE_URL` and `INGEST_DATABASE_POOL_SIZE` of `.env.example` to it. Without them `barras-ingest` refuses to start, naming each, and so `just dev-ingest` serves nothing. Then run `just db-deploy`, which creates the table of the runs, `ingest_runs`: `barras-ingest` applies no migration itself.
- Seeds are local development data, such as the demo user, `demo@barras.test`, who signs in with an email code and has accepted the consent. `just db-reset` applies them after the migrations, and `just db-seed` again on a database that has them.

## The local Valkey

- The local Valkey is the `valkey` service of `compose.yaml`: Valkey 9 in Docker, on `127.0.0.1:6380`, so that it never clashes with a Redis or a Valkey of your own on 6379. It asks for no password, as `API_VALKEY_URL` of `.env.example` says, and keeps nothing on disk: whatever it holds is gone once it stops.
- `just db-up` starts it beside Postgres and waits until both accept connections; `just db-down` stops both.
- `just dev` serves while Valkey is down too: `GET /api/v1/health` then answers `degraded`, the internal `GET /health` says why, and the realtime gateway closes each new socket with 1013 until Valkey is back.
- A `.env` from before Valkey: add `API_VALKEY_URL` of `.env.example` to it. Without it `barras-api` refuses to start, naming the variable, and so `just dev` serves nothing. Then run `just db-up`, which starts Valkey too.
- A `.env` from before the proxy count: add `API_PROXY_HOPS` of `.env.example` to it, `0` on a developer machine, where no proxy stands in front of `barras-api`. Without it `barras-api` refuses to start, naming the variable.

## The local mail server

- The local mail server is the `mailpit` service of `compose.yaml`: Mailpit in Docker, which receives every email `barras-api` sends locally, the email codes and the notice of a new passkey, and delivers none. Its SMTP server is on `127.0.0.1:1027`, as `API_SMTP_URL` of `.env.example` says, and its web UI, where you read each email, on `http://127.0.0.1:8027`. It keeps nothing on disk.
- `just db-up` starts it beside Postgres and Valkey; `just db-down` stops it. While it is down, `barras-api` still serves, and a code request or a passkey's registration is answered but its email is not sent: the log says `an email was not sent`, with the email's kind.
- To sign in locally as the demo user: `GET /api/v1/consent` gives the consent's `version`; `POST /api/v1/auth/email/code` with `{"email":"demo@barras.test","consentVersion":…}` sends the code; read it in Mailpit's web UI; `POST /api/v1/auth/email/verify` with `{"email":"demo@barras.test","code":…}` answers the session, whose `accessToken` goes in `Authorization: Bearer …` for `GET /api/v1/me`.
- A `.env` from before email code sign-in: add `API_ACCESS_TOKEN_KEYS`, `API_HMAC_KEY`, `API_SMTP_URL` and `API_EMAIL_FROM` of `.env.example` to it. Without them `barras-api` refuses to start, naming each. The keys of `.env.example` are public: they serve `APP_ENV=local` alone, and `barras-api` refuses them in any other.
- A `.env` from before Apple and Google sign-in: add `API_APPLE_AUDIENCES`, `API_GOOGLE_AUDIENCES`, `API_APPLE_KEYS_URL` and `API_GOOGLE_KEYS_URL` of `.env.example` to it. Locally too, `barras-api` fetches Apple's and Google's key sets from those URLs; without the network it still serves, and the log says `a key set was not fetched`.
- A `.env` from before passkeys: add `API_PASSKEY_RP_ID`, `API_PASSKEY_ORIGINS`, `API_ANDROID_APPS` and `API_APPLE_APP_IDS` of `.env.example` to it. Without them `barras-api` refuses to start, naming each.

## Everyday commands

| Command | What it does |
| --- | --- |
| `just verify` | The checks, the tests under coverage, the doctests and the release build that CI runs; run it before you push (the `pre-push` hook runs it too). Needs the network and Docker running |
| `just test` | The tests that need nothing outside the process, then the doctests; no Docker |
| `just test-int` | The `e2e_` and `int_` test targets: a whole binary, in process or as a real process, and the adapters against throwaway Postgres and Valkey containers; needs Docker running |
| `just test-cov` | Every test once under coverage, then the coverage thresholds; needs Docker running |
| `just quality [paths…]` | A report on the production code: the CRAP score of each function, the pairs of functions alike at 0.8 or above, and the mutants each function's tests killed, those that survived and those no test reaches. It runs `just test-cov` first, so it needs Docker running. It gates nothing: no score fails it, and neither the hooks, `just verify` nor CI runs it. Mutation leaves `crates/xtask` out. Over the whole workspace it takes about a quarter of an hour, most of it mutation. Paths narrow it to the production sources they name or hold: one file takes under a minute, `just test-cov` included, once the first mutation run has compiled the dependencies into `target/mutation` |
| `just load-smoke` | One node of the app of `barras-api`, with Valkey, holds 10,000 websockets, in a release build of an example, which carries the features of the dev-dependencies too; `just load-smoke 2000` opens 2,000. Needs Docker running, but no `.env` and no local service: it starts its own Valkey container and its own node. Not part of `just verify`; [CONTRIBUTING.md](CONTRIBUTING.md#the-load-smoke) says when to run it |
| `just load-dashboard` | `GET /api/v1/dashboard` holds its budget with 10,000 people in Postgres and 200 requests a second for a minute, in a release build of an example. Needs Docker running and about 6 GB of its disk, but no `.env` and no local service: it starts its own Postgres container and its own node. Not part of `just verify`; [CONTRIBUTING.md](CONTRIBUTING.md#the-load-test-of-home) says when to run it |
| `just fmt` | Formats the code |
| `just lint` | clippy; any warning fails, cargo's own too |
| `just check-arch` | The dependency rule between crates |
| `just check-structure` | ADRs, module crates, and the names and versions of migrations and seeds |
| `just hakari` | Regenerates `crates/workspace-hack`; run it after any dependency or feature change |
| `just infra-check` | Checks the format of the OpenTofu code in `infra/` and validates both roots, `bootstrap/` and `staging/`, with no AWS account and no backend; the providers it downloads stay under `target/tofu/` |
| `just openapi` | Rewrites `openapi.json`; run it after any route change |
| `just dev` / `just dev-ingest` | Runs `barras-api` / `barras-ingest` with the variables of `.env`, and restarts it when the code changes |
| `just db-up` / `just db-down` | Starts the local Postgres and Valkey and waits until both accept connections / stops both, keeping Postgres's data |
| `just db-reset` | Rebuilds the database of `.env`: drop, create, every migration, the seeds; only a local database |
| `just db-seed` | Loads the seeds into the database of `.env`; only a local database |
| `just db-migrate <name>` | Creates a migration, `migrations/<timestamp>_<name>.sql`; the name is snake_case |
| `just db-deploy` | Applies the pending migrations to the database of `.env` |
| `just db-status` | Which migrations the database of `.env` has applied, which are pending, and which changed after they ran. It creates the history table, `public._sqlx_migrations`, in a database that lacks it. A failure shows sqlx-cli's own error text, which can name the database user |
| `just db-prepare` | Rewrites `.sqlx/` against a throwaway Postgres; run it after changing a query or adding a migration |
| `just db-check` | Fails when `.sqlx/` is stale, or when a migration does not apply to an empty database |

`just` lists every recipe, and [CLAUDE.md](CLAUDE.md#commands) describes each one.

## Branches, pull requests and CI

- Work happens on a branch from `develop` named after its ticket. The pull request targets `develop`, and the owner merges it. `main` and `develop` are protected. The rules are in [CLAUDE.md](CLAUDE.md#git-and-pull-requests); the routine is in [CONTRIBUTING.md](CONTRIBUTING.md).
- CI (`.github/workflows/ci.yml`) runs four jobs in parallel on every pull request, again when its title or description is edited, and on every push to `develop` and `main`. All four must pass before a merge. On a pull request a newer run cancels the older one; on `develop` and `main` it does not. On a push to `develop`, a fifth job, `deploy-staging`, follows them, only while the repository variable `STAGING_DEPLOY` is `on`.

| Job | What it runs, in order |
| --- | --- |
| `checks` | Once the tools are installed, the Postgres image of `compose.yaml`, pulled in a step bounded to 5 minutes. On a pull request, the branch name (`cargo xtask check-branch`) and every commit message of the branch (`cargo xtask check-commits`). Then `just check-arch check-structure`; `just hakari-check`, which also fails when the generated `crates/workspace-hack` would change what a release build compiles; `just fmt-check` and `just deny`. None of them compiles a member, so no build script of the change runs before they have read the workspace. On a pull request, its title and description (`cargo xtask check-pr`). Then `just infra-check`, whose `tofu validate` starts the providers that the lock files of `infra/` pin. Last, `just lint`, then `just openapi-check` and `just db-check`, each bounded to 10 minutes |
| `test` | Once the tools are installed, the Postgres and the Valkey images of `compose.yaml`, each pulled in a step bounded to 5 minutes, so that a slow pull is charged to no test. Then `just test-cov`, then `just test-doc`, bounded to 5 minutes |
| `build` | `just build` |
| `image` | On an arm64 runner, the images of `barras-api` and `barras-ingest` from the `Dockerfile`, with Buildx; nothing is pushed. Then the `api` image checks `openapi.json` (`openapi --check`), the `ingest` image, run with no environment, must fail naming `INGEST_DATABASE_URL`, and both must run as user `65532:65532` |
| `deploy-staging` | `.github/workflows/deploy-staging.yml`, in the GitHub environment `staging`, on an arm64 runner: takes the deploy role through OIDC; builds and pushes both images to ECR, tagged with the commit's SHA, unless they are there already; runs the migrate task and fails unless it exits 0; registers the latest revision of each service's family again with the new image, so that what an apply changed reaches the service; updates `barras-ingest`, then `barras-api`, waits until both are stable on their new revisions; and fails unless `GET /api/v1/health` answers 200 with `ok`. One deploy at a time: the newest waits, and replaces any older one waiting. The same workflow, started by hand from `develop` with a commit's SHA, is the rollback: it checks that both images of that commit are in ECR, then rolls out without building and without migrating |

- A second workflow, `.github/workflows/load-smoke.yml`, runs `just load-smoke` every night at 04:17 UTC and when started by hand, never on a pull request or a push ([CONTRIBUTING.md](CONTRIBUTING.md#the-load-smoke)). A third, `.github/workflows/load-dashboard.yml`, runs `just load-dashboard` the same way at 06:17 UTC ([CONTRIBUTING.md](CONTRIBUTING.md#the-load-test-of-home)).
- Every check runs even when one before it failed, so one finding never hides another.
- Every job but `image` and `deploy-staging` ends by failing when a step changed a tracked file or wrote any file outside `target/`, before `checks` saves the providers' cache, ignored ones included, such as `.env` or `lcov.info`. This catches mistakes, not a hostile build script, which can undo its writes first.
- Every action is pinned to a commit: `actions/checkout` v7.0.1, `actions-rust-lang/setup-rust-toolchain` v2.0.1, `mozilla-actions/sccache-action` v0.0.11, which installs sccache v0.19.0, and `taiki-e/install-action` v2.90.5; the `checks` job adds `opentofu/setup-opentofu` v2.0.2, which installs OpenTofu 1.13.11 only when its archive has one of the release's SHA-256s that the step lists, and `actions/cache` v6.1.0's `restore` and `save`; the `image` job adds `docker/setup-buildx-action` v4.4.1 and `docker/build-push-action` v7.4.0; the deploy adds `aws-actions/configure-aws-credentials` v6.3.2 and `aws-actions/amazon-ecr-login` v2.2.1, and uses the AWS CLI of the runner's image. The toolchain comes from `rust-toolchain.toml`.
- `taiki-e/install-action` installs just 1.59.0, cargo-deny 0.20.2, cargo-nextest 0.9.152 and cargo-llvm-cov 0.9.1, each checked against the checksum in its manifest. `fallback: none` makes a tool or a version missing from that manifest fail the step, instead of being downloaded with no checksum. cargo-hakari 0.9.39 and sqlx-cli 0.9.1, which the manifest lacks, are built from their crates.io source with `cargo install --locked`, sqlx-cli with the features `just setup` gives it.
- Docker Hub limits the pulls of an anonymous address, and a runner shares its address. So the `checks`, `test` and `image` jobs, the deploy's when it builds, and those of the load smoke and the load test of Home, first set `mirror.gcr.io`, Google's cache of Docker Hub, as the runner's registry mirror; Docker falls back to Docker Hub when the mirror fails or lacks the image.
- sccache caches the compiled crates in GitHub's cache. A pull request only reads it; pushes to `develop` and `main` write to it. The cache token stays in the environment of every later step, so a hostile build script could still write to the pull request's own cache: the run on `develop` after the merge is the authoritative result ([ADR-0027](docs/adr/0027-test-tiers-and-coverage.md)).
- The `checks` job keeps the providers of `just infra-check` in GitHub's cache, `target/tofu/plugin-cache` keyed by the lock files: every run reads it, and only a push to `develop` or `main` writes it, after every check, when it held nothing for those lock files. tofu checks each provider it takes from there against the lock files' hashes, so a provider that differs fails the check.
- The `image` job keeps its layers in GitHub's cache through Buildx: every run reads it, and only a push to `develop` writes it. The deploy builds from them, and writes none.
- CI compiles as `just verify` does: the toolchain action's own cache and its default of denying cargo warnings are off. Each job stops after 20 minutes, the deploy after 45, and the workflow's token may only read the repository's contents; the deploy's may also ask GitHub for an OIDC token (`id-token: write`), the one way it reaches AWS.

## Where things are

| Path | What it holds |
| --- | --- |
| [`CLAUDE.md`](CLAUDE.md) | The rules every contributor follows, human or agent |
| [`CONTRIBUTING.md`](CONTRIBUTING.md) | Tickets, specs, branches, commits and pull requests, day to day |
| [`docs/README.md`](docs/README.md) | The plan: start here for specs, plans, ADRs, standards, schema, analysis and the work plan |
| [`docs/adr/README.md`](docs/adr/README.md) | The index of architecture decision records |
| [`docs/glossary.md`](docs/glossary.md) | The domain terms that the code, the specs and the pull requests use, each with its meaning and its source |
| `apps/api/` | Binary `barras-api`: composition root only; the load smoke in `examples/load_smoke.rs` and the load test of Home in `examples/load_dashboard.rs` |
| `apps/ingest/` | Binary `barras-ingest`: composition root only |
| `crates/kernel/` | The shared kernel |
| `crates/bootstrap/` | The start-up both binaries share: configuration, logs, panic hook, runtime, shutdown signal, failures told on standard error |
| `crates/adapters/` | Adapters: `postgres`, `http`, `realtime`, `redis`, `providers`, `jobs` |
| `crates/testkit/` | Test-only helpers, among them a Postgres and a Valkey container per test, plain or over TLS with a test certificate authority, a websocket client, and the recorded sources of the providers' contract tests |
| `crates/workspace-hack/` | Generated by cargo-hakari; only its `[lints.cargo]` table is written by hand |
| `crates/xtask/` | The repository checks behind `cargo xtask` |
| `infra/` | The infrastructure in OpenTofu, checked by `just infra-check`: `bootstrap/`, run once per AWS account by the owner, for the state bucket, GitHub's OIDC provider and the deploy role; `staging/`, the staging environment; `modules/`, what the two share; `certs/`, the root certificates of Amazon RDS from AWS's trust store, which both images carry. No domain or account is named in it: each is a variable. `infra/README.md` is the owner's guide: bringing staging up, the rollback and the bundle |
| `migrations/` | The SQL migrations, forward-only, which `barras-api migrate` applies |
| `.sqlx/` | The offline query metadata, written by `just db-prepare` and committed |
| `openapi.json` | The OpenAPI document of the public API, generated by `just openapi`: the contract with the app |
| `compose.yaml` | The local Postgres and Valkey, and the one place that names their images |
| `Dockerfile` | The images of `barras-api` and `barras-ingest`: `docker build --target api --tag barras-api .`, and `--target ingest` for the other |
| `.dockerignore` | What the image build may read, and nothing else: of `infra/`, `certs/` alone |
| `sqlx.toml` | sqlx-cli's name for the history table of the migrations |
| `.env.example` | Every variable the binaries read, with a value that works on a developer machine |
| `justfile` | Every command |
| `lefthook.yml` | The git hooks |
| `tools/quality/` | The pinned environment of crapper, dryer and mutator, which `just setup` installs and `just quality` runs: `pyproject.toml`, `uv.lock`, `.python-version`, and `parsers.json`, the manifest of the grammars |
| `Cargo.toml` | The workspace: members, versions pinned once, lints, release profile |
| `rust-toolchain.toml` | The pinned Rust toolchain |
| `clippy.toml` | clippy settings: test exemptions, disallowed methods |
| `deny.toml` | cargo-deny policy: advisories, licences, sources, layer bans |
| `.cargo/config.toml` | The `cargo xtask` alias, and `SQLX_OFFLINE=true` for every cargo command |
| `.claude/skills/` | The agent skills `ub-mode` and `pr`, each with its licence and credits |
| `.config/hakari.toml` | How cargo-hakari generates `crates/workspace-hack` |
| `.config/nextest.toml` | The time limit of a test |
| `.github/workflows/ci.yml` | The CI workflow |
| `.github/workflows/load-smoke.yml` | The nightly load smoke |
| `.github/workflows/load-dashboard.yml` | The nightly load test of Home |
| `.github/workflows/deploy-staging.yml` | The deploy of staging, which `ci.yml` calls, and its rollback, started by hand |
| `.github/pull_request_template.md` | The pull request template |
| [`LICENSE`](LICENSE) | All rights reserved; the agent skills keep their own MIT licences |

Module crates go in `crates/modules/<module>/`, as [CLAUDE.md](CLAUDE.md#module-anatomy) describes.

## Stack

| Part | Choice | Decided in |
| --- | --- | --- |
| Language | Rust 1.100.0, edition 2024; builds and runs on Unix only | `rust-toolchain.toml`, `Cargo.toml`, [ADR-0026](docs/adr/0026-process-start-up-crate.md) |
| Shape | One Cargo workspace; hexagonal layers as crates; two binaries | [ADR-0003](docs/adr/0003-hexagonal-layers-enforced-by-crates.md), [ADR-0004](docs/adr/0004-two-deployables-one-workspace.md) |
| HTTP and websockets | axum; its `ws` feature for the realtime gateway | [ADR-0004](docs/adr/0004-two-deployables-one-workspace.md), [ADR-0033](docs/adr/0033-realtime-gateway-protocol-and-limits.md) |
| Validation | garde, behind the HTTP adapter's extractors | [ADR-0029](docs/adr/0029-http-contract-details.md) |
| Database | Postgres 18; sqlx 0.9 with hand-written SQL; forward-only migrations applied by `barras-api migrate`; the local database in Docker Compose | [ADR-0007](docs/adr/0007-data-access.md), [ADR-0030](docs/adr/0030-database-foundation.md), [spec §6.1](docs/specs/2026-11-15-barras-foundation-design.md) |
| Live data | Valkey 9, with redis-rs as its client | [ADR-0004](docs/adr/0004-two-deployables-one-workspace.md), [ADR-0032](docs/adr/0032-valkey-in-place-of-redis.md) |
| Hosting | AWS us-east-1: ECS on Fargate (arm64) behind an Application Load Balancer, RDS for Postgres 18, ElastiCache for Valkey 9.1; OpenTofu under `infra/`, applied by the owner; staging deployed on a push to `develop` once CI passes, while `STAGING_DEPLOY` is `on`. Never applied: ADR-0052 (proposed) moves staging to one arm64 machine | [ADR-0037](docs/adr/0037-hosting-and-the-deploy.md), [ADR-0052](docs/adr/0052-staging-on-one-machine.md) |
| Contract with the app | `openapi.json` generated with utoipa by `barras-api openapi` | [ADR-0002](docs/adr/0002-two-repositories-openapi-contract.md), [ADR-0028](docs/adr/0028-openapi-pipeline.md) |
| Logging | `tracing`, JSON output | [ADR-0015](docs/adr/0015-observability.md) |
| Metrics | `prometheus`, in a registry each binary creates | [ADR-0029](docs/adr/0029-http-contract-details.md) |
| Tooling | just, lefthook, cargo-nextest, cargo-deny, cargo-hakari, cargo-llvm-cov, watchexec, sqlx-cli, Docker with testcontainers, `cargo xtask`, GitHub Actions; uv, with crapper, dryer and mutator for the quality report | [spec §6.14](docs/specs/2026-11-15-barras-foundation-design.md), [ADR-0024](docs/adr/0024-enforcement-of-the-layer-rule.md), [ADR-0027](docs/adr/0027-test-tiers-and-coverage.md), [ADR-0030](docs/adr/0030-database-foundation.md), [ADR-0034](docs/adr/0034-agent-skills-and-local-quality-tools.md) |

Each part arrives with the first ticket that needs it; the [work plan](docs/backlog/work-plan.md) gives their order.
