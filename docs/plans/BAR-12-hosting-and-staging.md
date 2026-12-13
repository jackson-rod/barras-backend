# BAR-12: Hosting, environments and staging, implementation plan

Date: 2026-12-12. Spec: [`docs/specs/BAR-12-hosting-and-staging.md`](../specs/BAR-12-hosting-and-staging.md), approved by the owner on 2026-12-12. Branch: `feat/BAR-12-hosting-and-staging`, from `develop` at `5b8b500`.

The spec says what and why. This plan says in which order, with which tests, and what each task leaves behind. Where the two disagree, the spec wins until a refinement below says otherwise.

This ticket delivers part A of the spec (section 7): everything that needs no cloud account. Part B, staging running, gets a card of its own.

## How the work runs

- The tasks run one after another. Each is built in this checkout by one subagent working alone. It commits each part through the hooks as soon as the part is done, and never pushes.
- Test first: each step writes the failing test, sees it fail for the right reason, then writes the code.
- The tasks that hold for any provider come first (Tasks 1 to 6), then a green `just verify`. The work tied to AWS comes last (Tasks 7 to 9), as the owner asked.
- Each task's first step is the check that could stop it. A task that a check refuses for a reason the spec did not foresee stops, and the owner hears it before anything is built on it. That covers `cargo deny`, the bans and `just hakari` refusing a crate or a feature.
- There is one whole-branch code review and one security audit, at the end (Task 10), not one per task.
- Commits read `type(BAR-12): lower-case description`, go through the hooks, and carry no attribution (ADR-0018).

## Refinements of the spec

A decision made during the work that changes what the spec says is numbered here, with where it is recorded.

1. **`a run succeeded` exists already** (spec §2 item 5, §3.14, §4 and §6).
   - BAR-6 added the event, with the job, the slot, the attempt and the duration (`crates/adapters/jobs/src/runner.rs`). No test asserts it, so this ticket adds the test alone (Task 4).
   - The test is a process test of `barras-ingest`, not a test of `barras-adapter-jobs`. The adapter's tests capture no logs, and staging's evidence (spec §7, part B item 3) is the binary's own JSON line.
2. **Valkey's TLS is tested in a process test, not an `int_` test** (spec §6).
   - Valkey trusts the system's roots, and a test cannot add its own authority to them in process: changing the environment needs `unsafe`, which is forbidden.
   - A spawned binary can. rustls-native-certs, which sqlx and redis-rs both use, reads `SSL_CERT_FILE` before the system's store, on every platform. So the test starts `barras-api` with `SSL_CERT_FILE` set to the test authority.
   - A `testing` constructor that takes a root would test a path production never takes: redis-rs then uses that root instead of the system's.
   - ADR-0036 records that `SSL_CERT_FILE` and `SSL_CERT_DIR` replace the system's roots for Postgres and Valkey too, as they already do for the providers' client (ADR-0035).
3. **The deploy stays off until part B** (spec §3.11). Part A merges with no account, role or environment, so a deploy job would fail on every push to `develop`. `deploy-staging` runs only when the repository variable `STAGING_DEPLOY` is `on`, which the owner sets in part B. `infra/README.md` says so.
4. **The realtime adapter does not change** (spec §4, which listed it).
   - The HTTP adapter puts the client's address where the gateway already reads its peer, `ConnectInfo<SocketAddr>`.
   - So the two adapters share no type, and the limit on upgrades counts the client without a change to the gateway.
5. **The deploy is a workflow of its own, called by a job of `ci.yml`** (spec §3.11, which put the job in `ci.yml`).
   - The rollback is a manual run of the same workflow. As its own file, `deploy-staging.yml`, it takes both a call from `ci.yml` and a manual run, without running CI's checks again.

## Task 1: Postgres over TLS

- **First, the checks that could stop the task:**
  - rcgen, for the test certificate authority, taken by `barras-testkit` alone with `ring` and without aws-lc-rs. Run `just deny` and `just hakari-check`.
  - A spike of a Postgres container that serves TLS. Postgres refuses a key file by its owner and mode, and testcontainers copies files as root. The spike settles how the key reaches the server, for example copied, then installed as `postgres` with mode 0600 before the image's entrypoint runs.
- **Workspace:** sqlx's `tls-rustls-ring-native-roots`, then `just hakari`.
- **`DatabaseUrl`** (spec §3.6):
  - The query holds `sslmode=verify-full` and `sslrootcert=<absolute path>`, both or neither, each once, in either order.
  - Refused, by the variable's name, each with a fixed sentence: another parameter, another mode, one of the two alone, a repeated one, a root that is not an absolute path.
  - `connect_options()` sets verify-full and the root, or `Disable` when the URL has neither. So no default of sqlx and no `PGSSL*` variable decides.
  - Every connection takes its options there: the pools, `migrate` and the jobs' locks.
- **Testkit:**
  - `TestAuthority`: an authority made per test, and a server certificate for `127.0.0.1` (an IP SAN) and `localhost`, or for another name. It writes the authority's PEM to a temporary file that it keeps.
  - `PostgresContainer::start_tls`: the image of `compose.yaml`, TLS on, and `hostssl` alone, so that the server also refuses plaintext.
- **Unit tests:** the shapes accepted and refused; the TLS mode and the root that the options carry.
- **`int_` tests** (`crates/adapters/postgres/tests/int_tls.rs`):
  - The pool connects with verify-full, and `pg_stat_ssl` says the session uses TLS.
  - `migrate` applies the migrations over TLS.
  - A job's lock is taken over TLS.
  - Refused: a server signed by another authority, and a certificate for another name. The probe's error is a sentence of its fixed set and quotes no text of rustls.
- Commits: `test(BAR-12): serve postgres over tls in the testkit`, `feat(BAR-12): verify postgres over tls`.

## Task 2: Valkey over TLS

- **First:**
  - redis-rs's `tokio-rustls-comp`, then `just deny`, `just hakari` and `just hakari-check`.
  - `cargo tree -e features -i rustls` shows `ring` and no `aws-lc-rs` (spec §10). redis-rs builds its TLS configuration with rustls's default provider, which rustls picks from its features, so `ring` must be the only one.
- **`ValkeyUrl`** (spec §3.7):
  - It accepts `rediss://`.
  - It refuses any fragment, the empty one included, with a fixed sentence.
  - It accepts a user name and a password, which its `Debug` never shows.
  - The sentence for another scheme names both schemes.
- **Testkit:** `ValkeyContainer::start_tls`: the image and command of `compose.yaml`, plus `--port 0`, the TLS port, the certificate, the key, and `--tls-auth-clients no`.
- **Unit tests:** the URLs accepted and refused, and a user name and password redacted.
- **Process tests** (refinement 2), in a new `apps/api/tests/e2e_tls.rs`. `barras-api` runs with `API_VALKEY_URL=rediss://127.0.0.1:<port>` and `SSL_CERT_FILE` set to the test authority:
  - Readiness answers `ok`, which proves the commands' connection.
  - An upgrade is answered `error` `UNAUTHENTICATED` and closed with 4401, not 1013. That proves `Fanout`'s subscription and the limiter.
  - Against a server signed by another authority, and against a certificate for another name, readiness answers `degraded`. The internal `/health` gives the `valkey` probe one sentence of its fixed set.
- Commit: `feat(BAR-12): verify valkey over tls`.

## Task 3: The client's address

- **HTTP adapter:**
  - `HttpAppBuilder` takes the number of proxy hops.
  - A layer around every route, the realtime door included, replaces `ConnectInfo<SocketAddr>` with the client's address (spec §3.5): the `n`-th entry from the right of every `X-Forwarded-For` header, read in order, with port 0. It keeps the peer when the list is shorter than `n` or the entry is not an IP address, and when `n` is 0.
  - So the realtime adapter keeps reading `ConnectInfo` unchanged, and the two adapters share no type.
  - `TestClient`'s in-process peer goes through the same layer.
- **`barras-api`:**
  - `API_PROXY_HOPS` is required, an integer from 0 to 8. It is read into the configuration and handed to the builder.
  - `.env.example` holds `0`.
  - Every process test passes it.
- **Unit tests:**
  - 0 hops ignore the header.
  - 1 hop takes the rightmost entry. 2 hops take the second from the right.
  - Several headers are read in order.
  - Entries that a client wrote on the left are ignored.
  - A short list and an entry that is not an address fall back to the peer.
  - IPv6 entries.
- **`e2e_` test,** on a real socket, behind 1 hop: 30 upgrades that `X-Forwarded-For` gives to one address use up that address's budget, and an upgrade from another address still passes. With 0 hops, the header changes nothing.
- Commit: `feat(BAR-12): count the client's address behind a proxy`.

## Task 4: The test of `a run succeeded`

- Refinement 1. In `apps/ingest/tests/e2e_process.rs`:
  - `barras-ingest` starts against a Postgres container with every migration applied.
  - Its start-up catch-up runs `prune_ingest_runs` once (ADR-0035).
  - It writes one JSON line whose `fields.message` is `a run succeeded`, with `job` `prune_ingest_runs`, `slot`, `attempt` 1 and `seconds`.
- Commit: `test(BAR-12): assert the event of a successful run`.

## Task 5: The images and the `image` job

- **First:** a local `docker build` of both targets on this machine, which is arm64, to measure the cold build.
- **`Dockerfile`** (spec §3.9):
  - cargo-chef, at a pinned version, prepares the dependencies' layer.
  - The builder is the Rust image of `rust-toolchain.toml`'s version on Debian 13, by digest. It runs `cargo build --release --locked`, which builds the default members as `just build` does, offline from `.sqlx/`.
  - Two final targets, `api` and `ingest`, on distroless `cc-debian13:nonroot` by digest. Each copies its binary, with `ENTRYPOINT` in exec form.
- **`.dockerignore`:** it lets in only what the build reads, the manifests, `.cargo/`, `apps/`, `crates/`, `migrations/`, `.sqlx/` and `rust-toolchain.toml`. So `target/`, `.env`, `.git` and `seeds/` stay out.
- **CI job `image`,** on GitHub's `ubuntu-24.04-arm` runner, beside the others:
  - Buildx builds both targets. It reads the GitHub Actions cache on every run, and writes it only on a push to `develop`.
  - The `api` image runs `openapi --check` on the committed `openapi.json`, mounted read-only, and must exit 0.
  - The `ingest` image runs with no environment, and must exit non-zero with a line naming `INGEST_DATABASE_URL`, which proves the binary started.
  - Both run as `nonroot`.
- Its cold and warm times go in the pull request. If the cold time passes CI's 10 minutes, the job runs only when the `Dockerfile`, `Cargo.lock`, `rust-toolchain.toml` or `.dockerignore` change (spec §11).
- Commits: `build(BAR-12): build the container images`, `ci(BAR-12): build the images in ci`.

## Task 6: ADR-0036 and the docs of Tasks 1 to 5

- ADR-0036, "TLS to the data stores and the client's address", Accepted, since approving the spec accepts it (spec §8). It records:
  - the URL rules;
  - the TLS features and the roots they trust, `SSL_CERT_FILE` included;
  - that the server refuses plaintext;
  - `API_PROXY_HOPS` and `ConnectInfo`.
- Pointer lines in the Consequences of ADR-0030, ADR-0032 and ADR-0033, and the index row.
- CLAUDE.md:
  - the URL rules;
  - `API_PROXY_HOPS`;
  - the client's address in `ConnectInfo`;
  - the testkit's TLS containers and `TestAuthority`;
  - the `Dockerfile` and the `image` job;
  - the sentence "`rediss://`, with TLS, waits for BAR-12".
- **Gate:** `just verify` is green before Task 7 starts.
- Commit: `docs(BAR-12): record tls to the data stores and the client's address`.

## Task 7: `infra/`, in OpenTofu

- **First:** pin the latest stable OpenTofu and AWS provider on the day.
  - `just setup` installs OpenTofu from its release archive, checked against a SHA-256 written in the `justfile`.
  - CI installs the same version with OpenTofu's setup action, pinned by commit.
- **Layout:**
  - `infra/bootstrap/`: the state bucket and its KMS key, GitHub's OIDC provider, and the deploy role.
  - `infra/staging/`: the root, which calls modules in `infra/modules/`: `network`, `alb`, `ecs_service`, `postgres`, `valkey`, `secrets`, `ecr`.
  - Production will be another root that calls the same modules.
- **The values the spec fixes:**
  - `stopTimeout` 30 s; deregistration delay 10 s; idle timeout 120 s.
  - Logs kept 14 days, and ECR keeps 30 images per repository.
- **The values it left to the plan** (spec §10):
  - Each task 0.25 vCPU and 0.5 GB, Fargate's smallest size. Staging has no users.
  - `API_DATABASE_POOL_SIZE` 10, and one pool, since the two URLs are the same. `INGEST_DATABASE_POOL_SIZE` 4.
  - Together they stay well under the connections a db.t4g.micro allows, with room for a second task of each during a deploy.
- **The deploy role** (spec §3.10, §3.11):
  - The repository it trusts is a variable with no default.
  - Its trust allows `sub = repo:<repository>:environment:staging:job_workflow_ref:<repository>/.github/workflows/deploy-staging.yml@refs/heads/develop` and `aud = sts.amazonaws.com` alone (narrowed at the security review of Task 10).
  - Its policy names `staging/`'s resources by their fixed names, so `bootstrap/` reads no output of `staging/`. That covers the two ECR repositories, the cluster, the two services, the task definitions' families, and the migrate task.
  - `iam:PassRole` is limited to the execution role and the two task roles, and to `ecs-tasks.amazonaws.com`.
- **Task definitions against OpenTofu:**
  - The services ignore changes to `task_definition`, so a deploy's revision is never reverted by an apply.
  - OpenTofu creates the first revision from an `image_tag` variable.
  - `desired_tasks` starts at 0.
- **The roles' one-off task** (spec §3.6):
  - It runs on the official Postgres image. The task definition carries the text of `infra/staging/sql/roles.sql`, and psql reads it on its standard input.
  - The passwords reach it as secrets in its environment, and the script reads them with psql's `\getenv`. So no password is written in the task's command.
  - The migrate task runs the `api` image with the command `migrate` and the `barras_owner` URL.
- **`just infra-check`:**
  - `tofu fmt -check`, then `tofu init -backend=false` and `tofu validate` on both roots.
  - A check that `infra/` never names `cluster_name` (spec §3.6).
  - It joins `just verify` after `deny`, and CI's `checks` job, with the providers cached, after the pull request text: `tofu validate` starts the providers the lock files pin, code the change chooses, so it follows the checks that read the workspace before any such code runs.
  - Its time goes in the pull request.
- Commits: `feat(BAR-12): describe the bootstrap of the aws account`, `feat(BAR-12): describe staging in opentofu`, `ci(BAR-12): check the infrastructure code`.

## Task 8: The deploy and the rollback

- **`.github/workflows/deploy-staging.yml`** (refinement 5):
  - A job of `ci.yml` calls it on a push to `develop`, after `checks`, `test`, `build` and `image`, and only when `STAGING_DEPLOY` is `on` (refinement 3).
  - It runs in the environment `staging`, whose variables hold the role's ARN and the staging host. The owner sets them in part B.
  - Its deploy job alone has `id-token: write`.
  - `concurrency: deploy-staging`, `cancel-in-progress: false`. A manual rollback shares it.
- **Its steps,** with the AWS CLI of the runner and the official AWS actions pinned by commit:
  1. Log in with OIDC.
  2. Build and push both images, tagged with the SHA.
  3. Run the migrate task, wait for it to stop, and fail unless it exited 0.
  4. Read the latest revision of each service's family, change its image, and register it. The latest, not the one the service runs: with `ignore_changes = [task_definition]`, an apply's new revision reaches the service only through the next deploy.
  5. Update both services, and wait until they are stable.
  6. `GET /api/v1/health` answers 200 with `ok`.
- **Rollback:** the same workflow, dispatched by hand from `develop` with a SHA.
  - It checks that both images exist with that tag.
  - Then it runs steps 4 to 6, without building and without migrating (spec §3.11).
- **The RDS bundle:**
  - `infra/certs/rds-global-bundle.pem`, downloaded from AWS's trust store, with its SHA-256 in `infra/README.md`.
  - The `Dockerfile` copies it to `/etc/barras/rds-global-bundle.pem`, the path that the deployed URLs name.
- Commits: `ci(BAR-12): deploy staging on a push to develop`, `build(BAR-12): carry the rds certificate bundle`.

## Task 9: ADR-0037, `infra/README.md` and the docs of Tasks 7 and 8

- **ADR-0037,** "Hosting and the deploy", Proposed until the Binance probe passes (spec §8).
  - It records the header-read timeout as unconfirmed until part B.
  - ADR-0029 and ADR-0031 point to it.
- **`infra/README.md`,** the owner's steps, in order:
  1. The account, with MFA, a budget alarm and an admin login.
  2. Apply `bootstrap/` with its state kept locally, then move the state into its bucket.
  3. Push the first images from the owner's machine.
  4. Apply `staging/` with `image_tag` and `desired_tasks = 0`.
  5. Run the roles task, then the migrate task.
  6. Apply with `desired_tasks = 1`.
  7. Create the environment `staging`, limited to `develop`, and set `STAGING_DEPLOY` to `on`.
  8. Run the Binance probe.
- **CLAUDE.md:** `infra/` in the layout, `just infra-check` and its place in `just verify`, the jobs `image` and `deploy-staging`, the rollback, and OpenTofu in `just setup`.
- Commit: `docs(BAR-12): record the hosting and the deploy`.

## Task 10: Verification, review and the pull request

- `just verify` is green, and so is `just test-int`.
- One code review of the whole branch.
- One security audit of the whole branch. It covers:
  - the deploy role's policy and its trust;
  - who can reach staging's secrets through a merge (spec §11);
  - the TLS settings;
  - the parsing of `X-Forwarded-For`;
  - the `Dockerfile`;
  - the actions pinned by commit.
- The findings are fixed, or listed for the owner with a reason.
- Push. Open the pull request page prefilled for the owner. Move the card to EN PRUEBA.
- The pull request says what part B needs: the account, the domain, the card, and the questions 3 to 6 of the spec.
