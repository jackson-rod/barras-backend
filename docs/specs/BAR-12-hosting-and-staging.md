# BAR-12: Hosting, environments and staging

Date: 2026-12-12. Status: approved by the owner on 2026-12-12.

Ticket: BAR-12 (F-12), <https://trello.com/c/3uoqAX8D>. It takes over the deployment items that BAR-3, BAR-4, BAR-5 and BAR-6 left to it (section 2). Its last part needs BAR-13 (F-13): no cloud account and no domain exist yet. Design: [foundation design](2026-11-15-barras-foundation-design.md) §6.1 and §13; ADR-0004, ADR-0011, ADR-0014, ADR-0015, ADR-0016, ADR-0029, ADR-0030, ADR-0032, ADR-0033, ADR-0035.

**Call** marks a decision of this spec that the owner has not confirmed one by one. Approving the spec accepts them.

## 1. Intent

Both binaries run only on a developer machine today. This ticket chooses where Barras runs, makes the binaries ready to run there, and puts up staging: a copy of the system on the internet that the app can reach, deployed by a merge to `develop`. Production comes later, from the same code with its own values.

After this ticket:

- ADR-0036 records how the binaries reach their data stores over TLS and find the client's address. ADR-0037 names the provider and the region, and records the latency from Colombia that was measured.
- Both binaries reach Postgres and Valkey over TLS, verifying the server's certificate.
- The realtime gateway's limit counts the user's address, not the load balancer's.
- Each binary has a container image, built in CI.
- The infrastructure of staging is code in this repository.
- A merge to `develop` builds the images, applies the migrations and rolls out both services.
- Staging answers `GET /api/v1/health`, and `barras-ingest` records a successful run there.

## 2. Scope

In scope:

1. ADR-0036: TLS to Postgres and Valkey, and the client's address behind a proxy. ADR-0037: the provider, the region and the shape of the deploy.
2. `barras-adapter-postgres`: TLS with a verified certificate (section 3.6).
3. `barras-adapter-redis`: `rediss://` with a verified certificate (section 3.7).
4. The client's address behind the load balancer (section 3.5).
5. `barras-adapter-jobs`: an `info` event for a run that succeeds (section 3.14).
6. `barras-testkit`: Postgres and Valkey containers that serve TLS.
7. The container images (section 3.9).
8. `infra/`: the infrastructure of staging as code (section 3.10).
9. CI: the image build on every pull request, and the deploy on every push to `develop` (section 3.11).
10. Docs: CLAUDE.md, the ADR index, `.env.example`, and `infra/README.md` with the owner's one-time steps.

What earlier tickets left here, each answered below:

| From | Item | Section |
| --- | --- | --- |
| BAR-3 | No header-read timeout in `axum::serve`: the proxy in front must set one, and an idle timeout | 3.4 |
| BAR-3 | A grace above the 10 seconds a binary gives its requests after SIGTERM | 3.13 |
| BAR-3 | Only the public port reachable from the internet; readiness and liveness | 3.3, 3.12 |
| BAR-3 | JSON logs in staging and production | 3.14 |
| BAR-4 | Migrations at deploy, and what "db-check at start" means | 3.11 |
| BAR-4 | No TLS backend in sqlx, and a URL rule that refuses `sslmode` | 3.6 |
| BAR-4 | `cluster_name=barras-local` never set on a deployed server | 3.6 |
| BAR-4 | HTTP/2 at the proxy, or versions pinned in the server | 3.4 |
| BAR-4 | A database role per binary | 3.6 |
| BAR-4 | Backups of the deployed database | 3.6 |
| BAR-4 | sqlx answers a server that asks for a cleartext password | 3.6 |
| BAR-5 | `rediss://`, and TLS and a password to a managed Valkey | 3.7 |
| BAR-5 | The client's address behind a proxy, for the limit on upgrades | 3.5 |
| BAR-6 | An alert on `ingest_job_last_success_timestamp_seconds` | 3.15 |

Out of scope:

- Production: its own ticket, once staging has run.
- Collecting metrics, dashboards and alerts (section 3.15).
- The store accounts, email and the rest of BAR-13; this ticket only needs the cloud account and a domain.
- Autoscaling, a second region, a CDN, a web application firewall.
- Any real source. Binance is probed from the region (section 3.1), not used.

## 3. Decisions

### 3.1 AWS, in us-east-1 (decided by the owner; ADR-0037, Proposed until the probe)

What Barras needs from a provider, and what the candidates offer, as researched on 2026-12-12:

| Need | AWS us-east-1 | Others |
| --- | --- | --- |
| Managed Postgres 18 | RDS, since 2025-11 | GCP Cloud SQL, Azure, DigitalOcean, Render; OCI since 2026-10, in Bogotá unconfirmed |
| Managed Valkey 9, as `compose.yaml` and the tests run | ElastiCache 9.0, since 2026-05 | GCP Memorystore 9.0; OCI Cache 8.1; Render 8.1; none on Azure |
| Containers with a SIGTERM grace of 30 seconds or more | ECS on Fargate, `stopTimeout` up to 120 s | GCP Cloud Run gives a fixed 10 s, and ends each websocket at the request timeout |
| Websockets through a load balancer, idle timeout over 60 s | ALB, native websockets, idle timeout 1 to 4,000 s | OCI's load balancer up to 7,200 s |
| Deploy from GitHub with short-lived credentials (OIDC) | Yes | GCP, OCI; not DigitalOcean |

Round-trip time from Bogotá, measured on 2026-12-12 from a home connection: the TCP connect time to each region's API endpoint, median of five.

| Region | RTT |
| --- | --- |
| OCI sa-bogota-1, Bogotá | 15 ms |
| OCI sa-santiago-1, Santiago | 79 ms |
| AWS us-east-1, N. Virginia | 96 ms |
| AWS us-east-2, Ohio | 106 ms |
| OCI sa-saopaulo-1, São Paulo | 126 ms |
| AWS sa-east-1, São Paulo | 142 ms |

GCP's regions were not measured from here.

Why us-east-1:

- It is the one region where every need of the table is confirmed: Postgres 18, Valkey 9, the grace, websockets and OIDC.
- The performance targets of ADR-0014 are server time, so they depend on the API, Postgres and Valkey sharing a region, not on the distance to the phone. A round trip of about 96 ms adds that much to each request the app makes. The tick budget, source to phone in 1 s at p95, keeps most of its margin.
- Its price is the reference: sa-east-1 costs about 1.9 times as much, and is slower from Bogotá.

Not chosen:

- **OCI, in Bogotá.** It is six times closer, and inside Colombia. Its Postgres 18, its cache and its containers in that region are unconfirmed without an account, and its cache is Valkey 8.1, not the 9 the tests run. Worth confirming before production (section 9, question 2).
- **The AWS Bogotá Local Zone** (since 2026-11-20). It runs EC2, ECS on EC2 and ALB, but no RDS, ElastiCache or Fargate. The API there would wait about 96 ms for each query, which breaks the p95.
- **GCP Cloud Run**: its fixed 10 s grace equals the drain itself, so the drain has no margin. Its websockets end at the request timeout. **Azure**: no managed Valkey, and Azure Cache for Redis takes no new caches since 2026-04. **Fly.io**: it has left Bogotá and leaves South America by 2027-03.

**A risk for the region.** Forum reports, which are not official, say Binance answers HTTP 451 to addresses in the United States and to cloud addresses. Binance is a source of ADR-0020. So the first step once the account exists is a probe: a one-off task in us-east-1 that requests Binance's public market data and records the status. If it is refused, the fallbacks are:

- Binance's market-data-only hosts, whose reachability is unconfirmed.
- Or `barras-ingest` alone on ECS on EC2 in the Bogotá Local Zone, in the same network. It only writes to Valkey and Postgres, so the extra 96 ms per write fits the tick budget.

ADR-0037 records the probe's result. No feed exists yet, so staging does not wait for it.

**Cost of staging**, on demand, from AWS's price list read on 2026-12-12, running all month:

| Item | USD per month |
| --- | --- |
| Fargate, two tasks of 0.25–0.5 vCPU and 0.5–1 GB, arm64 | 18–36 |
| RDS Postgres 18, db.t4g.micro, single zone | 12 |
| ElastiCache Valkey, cache.t4g.micro | 9 |
| ALB | 16 |
| Public IPv4 addresses (the ALB in two zones, the two tasks) | 15 |
| Storage, logs, secrets, the state key, images | about 10 |
| **Total** | **about 80–100** |

A domain adds about 15 a year. Staging can be scaled to zero tasks while unused, which removes the Fargate line.

### 3.2 Compute: ECS on Fargate, on arm64 (**Call**)

- One ECS service per binary. Staging runs one task of each; production will run two or more of `barras-api`, across zones.
- `barras-ingest` may run as two tasks, since its locks allow it (ADR-0035). Staging runs one.
- arm64 (Graviton), about 20% cheaper than x86. The images are built on GitHub's arm64 runners, which are free for public repositories.
- Not chosen: App Runner, closed to new customers in 2026. EKS, a Kubernetes cluster to run for two services.

### 3.3 Network (**Call**)

- One VPC across two availability zones.
- Public subnets hold the ALB and the tasks. Each task has a public address for its outgoing traffic, so no NAT gateway is needed (about 33 USD a month saved).
- Private subnets hold RDS and ElastiCache, which have no public address.
- Security groups:
  - The ALB takes 443 from anywhere, and 80 only to redirect to 443.
  - `barras-api`'s tasks take only the ALB, and only on the port of `API_BIND_ADDR`.
  - `barras-ingest`'s tasks take nothing.
  - RDS and ElastiCache take only the tasks of the two services, and the one-off tasks of the deploy.
  - The internal ports, `API_INTERNAL_BIND_ADDR` and `INGEST_INTERNAL_BIND_ADDR`, are reachable from nothing until metrics are collected (section 3.15).
- Production may move the tasks to private subnets behind NAT: a cost the owner decides then.

### 3.4 The load balancer (**Call**)

- An ALB with an HTTPS listener on 443. It takes the domain's certificate from ACM (section 3.16) and the TLS 1.2 and 1.3 policy (`ELBSecurityPolicy-TLS13-1-2-2021-06`).
- It speaks HTTP/2 to the app and HTTP/1.1 to the tasks, so the release build keeps serving HTTP/1 alone, as ADR-0030 leaves it. Websockets pass through as HTTP/1.1 upgrades.
- Idle timeout: 120 s. The gateway pings every 25 s (ADR-0033), so a live websocket is never idle that long, and the gateway's own 60 s silence rule closes a dead one first.
- Header-read timeout: the ALB parses each request before it opens a connection to a task, so a slow head waits at the ALB, not at the binary. The research found no ALB setting for how long a head may take. The plan confirms this behaviour on staging, and ADR-0037 records it.
- `routing.http.drop_invalid_header_fields` on, and `X-Forwarded-For` in `append` mode (section 3.5).

### 3.5 The client's address (**Call**)

- Behind the ALB every peer is the ALB. So the limit on upgrades, 30 a minute per address (ADR-0033), would count every user as one.
- A new variable, `API_PROXY_HOPS`, says how many proxies in front of the public port append the address they saw to `X-Forwarded-For`. It is `0` locally and `1` behind the ALB. Like every variable, it is required, with no default (ADR-0016).
- With `n` hops, the client's address is the `n`-th entry from the right of the `X-Forwarded-For` list, all its headers read in order. A client can write entries on the left, but never the ones a trusted proxy appends.
- A request whose list is shorter than `n`, or whose entry is not an IP address, counts as its peer address. Only the ALB's own health checks arrive that way.
- With `0`, `X-Forwarded-For` is ignored, as today.
- The tasks take only the ALB (section 3.3), so no request reaches them without the ALB's entry.

### 3.6 Postgres (**Call**)

- RDS for PostgreSQL 18: db.t4g.micro, single zone, encrypted storage, deletion protection, backups kept 7 days.
- The server requires TLS (`rds.force_ssl=1`) and SCRAM (`password_encryption=scram-sha-256`), both set explicitly in its parameter group. So no password crosses the network in clear, which ADR-0030 left here.
- **TLS in the client.** sqlx gets the `tls-rustls-ring-native-roots` feature. On 2026-12-12, in a throwaway worktree, this feature and the redis one of section 3.7 brought no new crate: rustls, its native roots and tokio-rustls were already in the tree through reqwest. `just deny`, `just hakari-check` and a check of both adapters passed.
- **The URL rule.** A database URL may carry exactly two query parameters, both or neither: `sslmode=verify-full` and `sslrootcert=<absolute path>`. Any other parameter, any other mode, or one of the two alone is refused, by the variable's name.
- The adapter then sets the mode itself: verify-full with that root, or no TLS when the URL has neither. So `PGSSLMODE` and `PGSSLROOTCERT` never decide, and the local database stays plaintext.
- sqlx adds that root to the system's roots rather than replacing them. So a server passes when its certificate chains to either and names the URL's host, which verify-full checks.
- **The root.** RDS certificates chain to Amazon's RDS authorities, which no system store holds. The image carries AWS's published bundle for every commercial region, committed as `infra/certs/rds-global-bundle.pem` and copied to a fixed path. The deployed URLs name that path.
- **Roles.**
  - `barras_owner` owns the database `barras`, and so its schemas. Only the deploy's migrate task uses it.
  - `barras_api` and `barras_ingest` may read and write the tables of `barras` through default privileges, and own nothing.
  - RDS keeps the master password itself, in Secrets Manager. A one-off task in the network creates the three roles once. Migrations stay free of roles, so local and test databases are unchanged.
- `cluster_name` is never set on a deployed server: the local-database guard of `seed` and `reset` reads it (ADR-0030). The plan adds a check that `infra/` never names it.
- Not chosen: refusing plaintext in the binary when `APP_ENV` is not `local`. The server already refuses plaintext. Seven process tests run with `APP_ENV=staging` against plain containers, and would need TLS for nothing.

### 3.7 Valkey (**Call**)

- ElastiCache for Valkey 9: cache.t4g.micro, cluster mode off (the rate limiter's script needs one node, ADR-0032), encryption in transit required, encryption at rest.
- Authentication is a Valkey user with a password. Its access string limits it to the keys and channels under `barras:`, and the default user is disabled.
- **TLS in the client.** redis-rs gets `tokio-rustls-comp`, which brings `tls-rustls` with the system's roots. ElastiCache's certificates come from ACM and are publicly trusted, so the system roots in the image verify them.
- **The URL rule.** `ValkeyUrl` accepts `rediss://` as well as `redis://`. It refuses any fragment: redis-rs reads `#insecure` as a request to skip verification. Without redis-rs's `tls-rustls-insecure` feature, which stays off, the driver fails on it; the rule refuses it first, by the variable's name.
- Every other rule stays: host, port, no query string.

### 3.8 Secrets and configuration (**Call**)

- Secrets live in AWS Secrets Manager. ECS hands each one to its task as an environment variable, so the binaries still read only their environment (ADR-0016).
- They are `API_DATABASE_URL` and `API_DATABASE_READ_URL` (the same URL while staging has no replica), `INGEST_DATABASE_URL`, the migrate task's `API_DATABASE_URL`, and `API_VALKEY_URL`.
- The other variables are plain values in the task definitions: `APP_ENV=staging`, `LOG_LEVEL=info`, the bind addresses, the pool sizes and `API_PROXY_HOPS=1`.
- The roles' and the Valkey user's passwords are generated by the infrastructure code. They therefore sit in its state, which is encrypted (section 3.10). They hold letters and digits alone, so a URL carries them without escaping.
- No secret is committed, printed in CI, or written in a pull request.

### 3.9 Images (**Call**)

- One `Dockerfile` with a target per binary, built with cargo-chef: a layer of the dependencies, cached, then the workspace.
- The build compiles the release packages of `just build`, `--locked`, offline from `.sqlx/` (ADR-0030). So the build context carries `.sqlx/` and `migrations/`, which the build embeds. A `.dockerignore` keeps `target/`, `.env`, `.git` and `seeds/` out: seeds never reach a deployed environment (ADR-0030).
- The runtime image is distroless `cc` for Debian 13, user `nonroot`. It holds glibc and the system's CA roots, which the providers' client and Valkey read, and no shell.
- Every base image and cargo-chef are pinned by digest or version.
- `ENTRYPOINT` uses exec form, so SIGTERM reaches the binary as PID 1. The binary already stops on it (ADR-0026).
- The image carries the RDS bundle of section 3.6, and nothing else from `infra/`.
- Tagged with the commit's SHA in ECR. Tags are immutable, and ECR keeps the last 30 images per repository.

### 3.10 Infrastructure as code: OpenTofu (**Call**)

- `infra/` holds two OpenTofu roots:
  - `bootstrap/`: the state bucket and its KMS key, GitHub's OIDC provider, and the deploy role.
  - `staging/`: the network, the ALB, ECS, RDS, ElastiCache, the secrets, the logs and ECR.
- Production will be a third root that reuses `staging/`'s modules.
- The state is kept in a private, versioned S3 bucket with S3's own lock file, and encrypted with OpenTofu's state encryption under the KMS key, since it holds generated passwords.
- **The owner applies, never CI.**
  - The owner runs the first apply of both roots from their machine with an admin login, following `infra/README.md`, and every later change of `infra/` after its pull request merges.
  - The deploy role can only push to the two ECR repositories, register task definitions, run the migrate task, update the two services and read their state.
  - So a merged change cannot create or delete infrastructure by itself.
- A new recipe, `just infra-check`, runs `tofu fmt -check` and `tofu validate` on both roots, with no account and no backend. It joins `just verify` and CI's `checks` job, and `just setup` installs OpenTofu at a pinned version.
- Not chosen:
  - Terraform: its licence, BSL 1.1, is not open source.
  - CloudFormation and CDK: they describe AWS alone, while OCI stays the alternative of section 3.1. CDK also brings a second language's toolchain.

### 3.11 The deploy, on every push to `develop` (**Call**)

A new job in `ci.yml`, `deploy-staging`:

- It runs only on a push to `develop`, after `checks`, `test`, `build` and `image` pass. A red commit never deploys.
- It runs in the GitHub environment `staging`, which only `develop` may use.
- It alone has `id-token: write`. Its AWS role trusts only the subject `repo:<owner>/barras-backend:environment:staging:job_workflow_ref:<owner>/barras-backend/.github/workflows/deploy-staging.yml@refs/heads/develop`, so a pull request, a fork, another branch or another workflow can never assume it. GitHub writes that subject once the repository's OIDC subject template includes `repo`, `context` and `job_workflow_ref`. (Narrowed at the security review: the environment's branch rule alone is a setting outside the code.)
- A deploy that has started is never cancelled. While one runs, the newest push waits and replaces any older one waiting, so staging ends at the newest commit.

The deploy job's steps, each of which stops the deploy if it fails:

1. Build both images for arm64 and push them, tagged with the SHA.
2. **Migrate.** Run `barras-api migrate` from the new image as a one-off task, with the `barras_owner` URL, and wait for it to exit 0. It refuses a history that holds a changed, missing or failed migration (ADR-0030).
3. Register the new task definitions, then update `barras-ingest` and `barras-api`. ECS's deployment circuit breaker rolls back a service whose new tasks do not become healthy.
4. Wait until both services are stable. Then `GET https://<staging host>/api/v1/health` must answer 200 with `ok`.

**What "db-check at start" means.** No new code starts against a schema that `migrate` refused: step 2 comes before step 3, and a refusal ends the deploy. The binaries themselves do not check the schema when they start, since `barras-api` serves while the database is down (ADR-0030).

- **Rollback:** a manual run of the deploy workflow takes an earlier commit's SHA and rolls both services back to its images, without the migrate step. It runs in the same environment, from `develop` alone.
  - Re-running that commit's deploy would not work: its `migrate` refuses a history that holds a migration its binary lacks (ADR-0030).
  - So the older code runs against the newer schema. That is safe because every release that changes the schema keeps expand-then-contract (ADR-0030).
  - A revert merged to `develop` deploys forward, as any merge does, and keeps the migration files: a merged migration is never deleted.
- **Image build on pull requests:** a new CI job, `image`, builds both images for arm64 without pushing, in parallel with the others. A pull request reads the layer cache and never writes it, like sccache's (`ci.yml`); a push to `develop` writes it.

### 3.12 Health checks and restarts (**Call**)

- The ALB checks each `barras-api` task on `GET /api/v1/health/live`, and ECS replaces a task that fails it.
- Readiness, `GET /api/v1/health`, is not that check. It answers 503 while Postgres is down, by design (ADR-0015), so a database outage would make ECS replace every task at once. The deploy reads readiness instead (section 3.11, step 4).
- `barras-ingest` has no load balancer and no health check. ECS restarts it when it exits. A task that hangs is found by the alert of section 3.15, once it exists.
- No container health check: the runtime image has no shell or HTTP client to run one.

### 3.13 Shutdown

- Each task gets `stopTimeout` 30 s, above the 10 s drain of `barras-api` and the 10 s of `barras-ingest` (ADR-0029, ADR-0035).
- The ALB's deregistration delay is 10 s, above the 5 s a request has (ADR-0031).
- ECS drains a task at the ALB before it sends SIGTERM. So a websocket still open when the 10 s run out is closed by the ALB, not with 1001. The app reconnects to another task and resumes with `lastEventId`, so it loses nothing (ADR-0011).
- The sources disagree on the exact order, so the plan observes it on staging.

### 3.14 Logs

- Both services write to CloudWatch Logs through the `awslogs` driver, one group per service, kept 14 days. `APP_ENV=staging` already writes one JSON object per line (ADR-0026).
- `barras-adapter-jobs` logs an `info` event, `a run succeeded`, with the job, the slot, the attempt and the duration. Today a successful run leaves no line, and this ticket's evidence of a healthy job reads it (section 7).

### 3.15 Metrics and alerts wait for their own ticket (**Call**)

- Collecting `/metrics` from a private port needs a collector: the CloudWatch agent beside each task, or a managed Prometheus. It is a choice with its own cost, and staging has no users.
- So the alert on `ingest_job_last_success_timestamp_seconds` that BAR-6 left here moves to a new card, "Metrics and alerts for deployed environments". The owner creates it, and its number is read from its URL.
- Until then, the internal ports stay closed (section 3.3), and the logs of section 3.14 show each run.

### 3.16 The API's domain (owner question)

- ACM issues certificates only for a domain its owner controls. The ALB's own name, under `elb.amazonaws.com`, cannot get one.
- Without a domain, staging would serve plain HTTP, which iOS refuses by default, and tokens would travel in clear.
- So staging needs a domain. The recommendation is that the owner buys the product's domain now, which BAR-13 lists. Staging then serves `api.staging.<domain>`, with a certificate validated by DNS.
- Not chosen: a CDN's default name with HTTPS in front of the ALB. It adds a second proxy, with its own timeouts for websockets, only to avoid buying the domain.

## 4. Changes by crate

| Crate | Change |
| --- | --- |
| `barras-adapter-postgres` | sqlx's TLS feature. `DatabaseUrl` accepts the two parameters of section 3.6. The options set the TLS mode and root explicitly. New `UrlProblem` cases, each a fixed sentence |
| `barras-adapter-redis` | redis-rs's TLS feature. `ValkeyUrl` accepts `rediss://` and refuses a fragment |
| `barras-adapter-http`, `barras-adapter-realtime` | The client's address resolved from the peer and `X-Forwarded-For` by `API_PROXY_HOPS`. The limit on upgrades counts it |
| `barras-adapter-jobs` | The `a run succeeded` event |
| `barras-api` | `API_PROXY_HOPS` in its configuration, handed to the HTTP adapter |
| `barras-testkit` | `PostgresContainer` and `ValkeyContainer` that serve TLS, with a certificate authority made per test, so no key is committed |
| Workspace | The features in `[workspace.dependencies]`; `just hakari`; a dev-only crate for the test certificate authority, chosen in the plan |

Files added: `Dockerfile`, `.dockerignore`, `infra/` (README, `bootstrap/`, `staging/`, `certs/`), ADR-0036 and ADR-0037. CI gains the jobs `image` and `deploy-staging`, and the manual rollback; `just infra-check` joins `checks`.

## 5. Configuration

- New: `API_PROXY_HOPS`, read by `barras-api`: `0` locally, in `.env.example` and in the tests; `1` in staging.
- Changed: the database URLs may carry `sslmode=verify-full` and `sslrootcert`. `API_VALKEY_URL` may be `rediss://`.
- No other variable changes. `.env.example` keeps plaintext URLs for the local containers.

## 6. Tests

- Unit tests:
  - `DatabaseUrl`: the parameters accepted alone in pairs; each refused shape; and the TLS mode it sets.
  - `ValkeyUrl`: `rediss://` accepted; `#insecure` and any other fragment refused.
  - The client's address: 0 hops ignore the header; 1 hop takes the rightmost entry; entries a client wrote on the left are ignored; a short list or a bad entry falls back to the peer.
- `int_` tests, against containers that serve TLS:
  - Each Postgres connection the binaries open connects with verify-full and the test authority: the pool, `barras-api migrate`, and a job's lock connection, which is built outside the pool.
  - Each refuses a server whose certificate another authority signed, or that names another host.
  - Valkey over `rediss://`: the commands' connection and `Fanout`'s subscription, each verified, and each refusing the same two servers.
- `e2e_` tests:
  - Behind a fake proxy hop, the limit on upgrades counts the forwarded address: two clients with different forwarded addresses get separate budgets.
  - `.env.example` lists `API_PROXY_HOPS`.
- `barras-adapter-jobs`: a successful run logs `a run succeeded` once.
- The images are built in CI's `image` job and started once, to prove each binary runs in its image. The plan chooses the command.

## 7. Done when

**Part A, in the repository.** The pull request proves it and `just verify` is green:

1. Sections 4 to 6 are implemented and tested.
2. CI builds both images for arm64.
3. `just infra-check` passes on `bootstrap/` and `staging/`.
4. ADR-0036 is written and accepted, and ADR-0037 is written as Proposed. Both are in the index, and the ADRs they build on point to them. CLAUDE.md and `.env.example` are updated.

**Part B, with the account and the domain:**

1. The owner has applied `bootstrap/` and `staging/` and created the roles, following `infra/README.md`.
2. `GET https://api.staging.<domain>/api/v1/health` answers 200 with `ok`.
3. Staging's logs hold `a run succeeded` for `prune_ingest_runs`, from its start-up catch-up (ADR-0035).
4. A websocket upgrade through the ALB reaches the gateway, which answers `error` `UNAUTHENTICATED` and closes with 4401: the binary refuses every token until BAR-15.
5. A merge to `develop` rolls out both services with no other step.
6. The Binance probe's result is in ADR-0037, which the owner then accepts or changes.
7. The first deploy takes the deploy role: the token of the job that `ci.yml` calls has the subject the role trusts, which names `deploy-staging.yml` on `develop` (added at the security review).
8. Through the ALB, 31 upgrades from one client in a minute, each sending an `X-Forwarded-For` of its own, in one header line or in two, get 429 on the 31st: the client's address is the entry the ALB appends, never one the client wrote (added at the security review).

## 8. Decisions to record

- **ADR-0036, TLS to the data stores and the client's address.** Approving this spec accepts it. It records:
  - the URL rules of `DatabaseUrl` and `ValkeyUrl`;
  - the TLS features and the roots they trust;
  - that the server, not the binary, refuses plaintext;
  - `API_PROXY_HOPS`.

  It settles what ADR-0030, ADR-0032 and ADR-0033 left to BAR-12. Each keeps its Decision and points here.
- **ADR-0037, Hosting and the deploy.** Status: Proposed until the Binance probe passes. It records:
  - AWS in us-east-1, and the latency measured;
  - ECS on Fargate, on arm64;
  - the network and the load balancer;
  - the database roles and the secrets;
  - OpenTofu, applied by the owner;
  - the deploy on a push to `develop`, and the rollback;
  - the health checks;
  - the deferral of metrics.

  ADR-0029 and ADR-0031, which left the header-read timeout to the proxy, point here.
- CLAUDE.md: the URL rules, `API_PROXY_HOPS`, the new recipes and jobs, and `infra/` in the layout.

## 9. Questions for the owner

Answered on 2026-12-12, approving this spec:

- Question 1: (a). BAR-12 delivers part A; part B gets a card of its own.
- Question 2: AWS, in us-east-1. Within part A, the work tied to AWS comes last: `infra/`, the deploy and its rollback, ADR-0037 and the RDS bundle. The account waits for part B.
- Questions 3 to 6 are asked again when part B starts. Question 7 is the Call of section 3.15, which approving the spec accepts.

The questions as asked:

1. **Split the ticket.** Part A needs no account; part B needs the account and the domain. Options:
   - (a) BAR-12's pull request delivers part A and merges when it is green. A new card does part B.
   - (b) One pull request waits for both parts.

   The recommendation is (a): the code is reviewed and merged while the account is set up.
2. **Provider and region:** AWS in us-east-1, as ADR-0037 proposes? Or first look at OCI in Bogotá, 15 ms away? That needs an OCI account to see its services there.
3. **Cost:** about 80–100 USD a month for staging running all month, as in section 3.1.
4. **The account:** creating it is the owner's step, as is the first apply. That means:
   - an AWS account with MFA on its root user;
   - a budget alarm;
   - an admin login through IAM Identity Center;
   - then the steps of `infra/README.md`.
5. **The domain:** buy the product's domain now, with staging at `api.staging.<domain>`? Which name?
6. **GitHub settings:** the deploy needs an environment `staging` that only `develop` may use. The required status checks on `develop` and `main`, still open, would now also guard what reaches staging. So would CODEOWNERS on `infra/` and `.github/`.
7. **Metrics and alerts:** move them, with BAR-6's alert, to a new card, as section 3.15 proposes?

## 10. Left to the plan

- The task sizes, and every parameter value not fixed above.
- The layout of the OpenTofu modules, and the versions of OpenTofu and its AWS provider.
- How the deploy renders a task definition without fighting OpenTofu over the image.
- The mechanism of the one-off task that creates the roles.
- Where the resolved client address lives between the HTTP and realtime adapters, which may not depend on each other.
- The crate of the test certificate authority, and the digests of the base images.
- The start-up command of the image smoke, and the time the `image` job takes.
- `just infra-check` runs `tofu init -backend=false` before `tofu validate`, which downloads the AWS provider. `just verify` already needs the network for `just deny`. The plan pins the provider, caches it in CI and measures the time it adds.
- The first apply: the services start at zero tasks until the first image exists, and `bootstrap/` keeps its own state locally until its bucket exists, then moves it there.
- The rustls crypto provider that sqlx and redis-rs use at run time: `ring` is the only one in the tree, and the providers' client already names it (ADR-0035).

## 11. Risks

- **Binance may refuse addresses in the United States.** The probe comes first, and section 3.1 names the fallbacks.
- **The ALB's handling of a slow request head is unconfirmed.** The plan tests it on staging. If heads reach the binary slowly, a header-read timeout moves into the server.
- **The `image` job may approach CI's 10-minute budget** (ADR-0014) on a cold cache. If it does, it runs only when the `Dockerfile`, `Cargo.lock` or `rust-toolchain.toml` change.
- **The drain order of ECS** may close websockets without 1001 (section 3.13). The app resumes them, at the cost of a reconnection.
- **The state holds passwords.** It is encrypted under a KMS key and only the owner's login reads it.
- **Cost:** the public IPv4 addresses and the ALB cost more than the tasks. A budget alarm is part of the account's setup.
- **Whoever merges to `develop` runs code with staging's secrets**, as with any continuous deploy. The deploy role may pass only the two task roles and run only the migrate task. The security audit reviews its policy.

## Sources

Read on 2026-12-12.

- Latency from Bogotá: measured, section 3.1. Background: <https://wondernetwork.com/pings/Bogota>.
- RDS for PostgreSQL 18: <https://aws.amazon.com/about-aws/whats-new/2025/11/amazon-rds-postgresql-major-version-18>.
- ElastiCache for Valkey 9: <https://aws.amazon.com/about-aws/whats-new/2026/05/valkey-amazon-elasticache/>.
- ElastiCache TLS: <https://docs.aws.amazon.com/AmazonElastiCache/latest/dg/in-transit-encryption.html>.
- RDS certificates: <https://docs.aws.amazon.com/AmazonRDS/latest/UserGuide/PostgreSQL.Concepts.General.SSL.html>.
- ECS stop timeout: <https://docs.aws.amazon.com/AmazonECS/latest/developerguide/task_definition_parameters.html>.
- ECS secrets as environment variables: <https://docs.aws.amazon.com/AmazonECS/latest/developerguide/secrets-envvar-secrets-manager.html>.
- ECS draining: <https://docs.aws.amazon.com/AmazonECS/latest/developerguide/load-balancer-connection-draining.html>.
- ALB websockets and attributes:
  - <https://docs.aws.amazon.com/elasticloadbalancing/latest/application/load-balancer-listeners.html>
  - <https://docs.aws.amazon.com/elasticloadbalancing/latest/application/edit-load-balancer-attributes.html>
- The Bogotá Local Zone: <https://aws.amazon.com/about-aws/whats-new/2026/11/aws-local-zone-bogota-colombia/>.
- App Runner's availability: <https://docs.aws.amazon.com/apprunner/latest/dg/apprunner-availability-change.html>.
- Cloud Run:
  - <https://docs.cloud.google.com/run/docs/container-contract>
  - <https://docs.cloud.google.com/run/docs/triggering/websockets>
- Azure Cache for Redis retirement: <https://learn.microsoft.com/azure/azure-cache-for-redis/retirement-faq>.
- Fly.io:
  - <https://fly.io/docs/regions/>
  - <https://fly.io/changelog/2027-region-consolidation/>
- OCI:
  - <https://docs.oracle.com/iaas/releasenotes/services/postgresql/index.htm>
  - <https://docs.oracle.com/iaas/releasenotes/oci-cache/apr2026-valkey-8-1.htm>
- GitHub OIDC: <https://docs.github.com/en/actions/how-tos/secure-your-work/security-harden-deployments>.
- Binance, HTTP 451, a forum report: <https://dev.binance.vision/t/api-error-451-unavailable-for-legal-reasons/13828>.
- Binance's market-data-only hosts: <https://developers.binance.com/docs/binance-spot-api-docs/faqs/market_data_only>.
