# ADR-0037: Hosting and the deploy

Status: Superseded by ADR-0052
Date: 2026-12-12

## Context

- BAR-3 to BAR-6 built two binaries, `barras-api` and `barras-ingest`, that run on any Unix host beside a Postgres 18 and a Valkey 9, and left their hosting to BAR-12:
  - ADR-0029 and ADR-0031 left a header-read timeout against slow clients to the deployment's proxy;
  - ADR-0030 named `barras-api migrate` the deploy step;
  - BAR-6 left the alert on the jobs' last success to it.
- ADR-0036 settled TLS to the data stores and the client's address behind a proxy. This record holds the rest: the provider, the network, the servers' settings and the deploy.
- What Barras needs from a provider (BAR-12 spec §3.1):
  - a managed Postgres 18;
  - a managed Valkey 9, as `compose.yaml` and the tests run;
  - containers with a SIGTERM grace of 30 seconds or more, above the 10-second drain;
  - websockets through a load balancer, with an idle timeout over 60 seconds;
  - a deploy from GitHub with short-lived credentials.
- The spec measured the round trip from Bogotá to each region's API endpoint on 2026-12-12. It took the TCP connect time from a home connection, the median of five:

  | Region | Round trip |
  | --- | --- |
  | OCI Bogotá | 15 ms |
  | OCI Santiago | 79 ms |
  | AWS us-east-1 | 96 ms |
  | AWS us-east-2 | 106 ms |
  | OCI São Paulo | 126 ms |
  | AWS sa-east-1 | 142 ms |

  GCP's regions were not measured.
- The performance targets of ADR-0014 are server time. So they depend on the API, Postgres and Valkey sharing a region, not on the distance to the phone.
- Binance is a source of ADR-0020. Forum reports, which are not official, say it answers HTTP 451 to addresses in the United States and to cloud addresses. No feed exists yet.
- The owner chose the provider and the region, and approved the spec on 2026-12-12 with its **Calls**. This record stays Proposed until the probe of Binance from the region passes (spec §8).

## Decision

### Provider and region

- AWS, in us-east-1: it is the one region where every need above is confirmed (spec §3.1).
- Its round trip from Bogotá, about 96 ms, adds that much to each request the app makes. The tick budget of ADR-0014, source to phone within 1 second at p95, keeps most of its margin.
- Staging costs about 80 to 100 USD a month, running all month, as the spec read AWS's price list. Scaled to zero tasks, it loses the Fargate line. sa-east-1 costs about 1.9 times as much, and is slower from Bogotá.
- Not chosen (spec §3.1, §3.2):
  - OCI in Bogotá: its services there are unconfirmed without an account, and its cache is Valkey 8.1.
  - The AWS Bogotá Local Zone: no RDS, ElastiCache or Fargate.
  - GCP Cloud Run: its fixed 10-second grace equals the drain.
  - Azure: no managed Valkey.
  - Fly.io: it is leaving South America.
  - App Runner: closed to new customers.
  - EKS: a Kubernetes cluster to run for two services.

### Compute

- ECS on Fargate, on arm64, in the cluster `barras-staging`. Each binary has one service, `barras-staging-api` and `barras-staging-ingest`.
  - Each service has a task definition family of its own name, with one container, `app`.
  - A task has 256 CPU units and 512 MiB.
  - Both services run the root's `desired_tasks`, 0 to 2, 0 by default.
- `APP_ENV` is `staging` and `LOG_LEVEL` is `info`.
- `barras-api` has `API_DATABASE_POOL_SIZE` 10, and one URL for both pools. `barras-ingest` has `INGEST_DATABASE_POOL_SIZE` 4.
- A rollout starts the new tasks before it stops the old ones: 100% minimum and 200% maximum. ECS's deployment circuit breaker takes back a deployment whose tasks never become healthy.
- Two task definitions run as one-off tasks, with no service:
  - `barras-staging-migrate`: the api image, running `barras-api migrate` as `barras_owner`.
  - `barras-staging-roles`: psql from the Postgres image of `compose.yaml`, pinned by its digest, running `infra/staging/sql/roles.sql`.

### Network and load balancer

- One VPC across two availability zones, with a public and a private subnet in each.
- There is no NAT gateway:
  - The tasks run in the public subnets. Each has a public address, for its outgoing traffic alone.
  - The private subnets hold Postgres and Valkey, and route nowhere outside the VPC.
- Security groups:
  - The load balancer takes 443 and 80 from anywhere, and reaches only the api tasks, on the public port 8080.
  - The api tasks take traffic from the load balancer alone.
  - The ingest tasks and the one-off tasks take nothing in.
  - Postgres takes 5432 from the api, ingest and one-off tasks.
  - Valkey takes 6379 from the api and ingest tasks alone.
  - So nothing reaches the internal ports, 9080 and 9081.
- An Application Load Balancer:
  - HTTPS on 443, with the policy `ELBSecurityPolicy-TLS13-1-2-2021-06` and an ACM certificate for the API's host, validated by DNS.
  - Port 80 redirects to 443 with a 301.
  - HTTP/2 to clients and HTTP/1.1 to the tasks. So websockets pass as HTTP/1.1 upgrades, and the release build keeps serving HTTP/1 alone (ADR-0030).
  - An idle timeout of 120 seconds, above the gateway's ping every 25 seconds (ADR-0033).
  - Invalid header fields are dropped.
  - `X-Forwarded-For` in `append` mode. With `API_PROXY_HOPS` at `1`, that gives the client's address (ADR-0036).
- The API's host is the variable `api_host`, a name under the product's domain. It is a CNAME, or an alias, to the load balancer's own name. The code names no domain and no account.
- The header-read timeout is expected, not confirmed:
  - The spec's research found that the load balancer reads each request's head before it opens a connection to a task. So a client slow to send its head waits at the load balancer, not at the binary.
  - No setting of the load balancer bounds how long a head may take.
  - Part B of the plan tests this on staging. If heads reach the binary slowly, a header-read timeout moves into the server, through a new ADR.

### Postgres

- RDS for PostgreSQL, engine version `18`:
  - `db.t4g.micro`, with 20 GB of gp3, encrypted, in one zone;
  - in the private subnets, not publicly accessible;
  - deletion protection, backups kept 7 days, and a final snapshot.
- Its parameter group sets `rds.force_ssl` to 1, so the server refuses plaintext (ADR-0036). It also sets `password_encryption` to `scram-sha-256`.
- The master user, `barras_master`, has its password managed by RDS in Secrets Manager.
- The roles task makes three roles:
  - `barras_owner` owns the database and everything the migrations create.
  - `barras_api` and `barras_ingest` use the schemas and read and write the tables and sequences, through default privileges. They own nothing.
  - It also takes every right on the schema `public` from `PUBLIC`.
- The roles task connects with `sslmode=require` and channel binding required:
  - Its image carries no RDS root, and the bundle is larger than a task definition may be.
  - So SCRAM, bound to the TLS channel, proves the server before any statement is sent.
  - The owner alone runs it, once after the first apply and again whenever `roles.sql` changes.
- Its `ALTER ROLE … PASSWORD` statements carry each password as written. The parameter group leaves `log_statement` at RDS's default, `none`, so no statement is logged when it succeeds; a statement that fails is logged whole. So a failed roles task may leave passwords in the database's log, and the owner then replaces them (`infra/README.md`).
- The binaries and the migrate task connect with `sslmode=verify-full` and `sslrootcert=/etc/barras/rds-global-bundle.pem` (ADR-0036):
  - `barras-api` as `barras_api`;
  - `barras-ingest` as `barras_ingest`;
  - the migrate task as `barras_owner`.

### Valkey

- ElastiCache for Valkey 9.1, which ElastiCache's list of engine versions holds as read on 2026-12-12. It runs:
  - on `cache.t4g.micro`, with one node;
  - with cluster mode off, since the rate limiter's script needs every key on one node (ADR-0032);
  - in the private subnets, encrypted at rest;
  - with TLS in transit required, so the server refuses plaintext.
- Its group holds one user, `barras`, and no other, so no connection can act as the default user. That user:
  - reaches the keys and channels under `barras:` alone;
  - may run every command but the dangerous ones.
- `API_VALKEY_URL` is a `rediss://` URL with that user and its password (ADR-0036).

### Secrets and configuration

- Five secrets in Secrets Manager, under `barras-staging/`: `api-database-url`, `ingest-database-url`, `owner-database-url`, `valkey-url` and `role-passwords`.
- ECS hands each task its secrets as variables, through an execution role:
  - The services' execution role reads the first four.
  - The roles task's execution role reads the master's secret and `role-passwords`.
  - The other variables are plain values in the task definitions.
- OpenTofu generates the passwords, of letters and digits alone, so that the URLs carry them unescaped. They live in the state.
- OpenTofu encrypts the state, and every plan file, under the KMS key of the bootstrap root. It refuses to read or write either unencrypted.
- A deleted secret waits 7 days before it goes.

### Images

- The images of the `Dockerfile`, built for arm64. Each carries RDS's root certificates from `infra/certs/` at `/etc/barras/rds-global-bundle.pem` (ADR-0036). `infra/README.md` names the bundle's source and how to refresh it.
- One ECR repository per image, named after its service:
  - A tag is the commit's full SHA and never moves: the repositories are `IMMUTABLE`.
  - Each push is scanned.
  - Each repository keeps its newest 30 images.

### OpenTofu

- The infrastructure is OpenTofu 1.13 under `infra/`, with the AWS provider 6.75.0. Not Terraform, under the BSL, nor CloudFormation or the CDK (spec §3.10).
- Two roots:
  - `bootstrap/`, once per account: the state bucket and its KMS key, GitHub's OIDC provider and the deploy role.
  - `staging/`, which uses the modules of `infra/modules/`.
- Both states live in one S3 bucket:
  - versioned, encrypted under that key, and reached over TLS alone;
  - locked by OpenTofu's lock file in the bucket;
  - old versions expire after 90 days.
- The owner applies both roots from their own machine, never CI, as `infra/README.md` says. `just infra-check` formats and validates them with no account, in `just verify` and in CI.
- The deploy role, `barras-staging-deploy`, trusts the OIDC tokens of one workflow, `deploy-staging.yml` as `develop` holds it, run in the repository's GitHub environment `staging`, and no other. The token's subject names the three, once the repository's OIDC subject template includes `repo`, `context` and `job_workflow_ref`, which the owner sets once (`infra/README.md`). The environment's branch rule is a setting outside the code, so the role does not rest on it alone. It may:
  - register the api, ingest and migrate families;
  - run the migrate family in the cluster, and describe tasks;
  - describe and update the two services;
  - push and read the two repositories;
  - pass the services' execution role and the two services' task roles.

  It cannot pass the roles task's execution role. It cannot read a log or a secret.
- An apply never destroys a task definition (`skip_destroy`), so a rollback can still run an old revision.
- An apply never moves a service to another revision: the service ignores changes to its task definition.

### The deploy and the rollback

- One workflow does both, `.github/workflows/deploy-staging.yml`:
  - It runs in the GitHub environment `staging`, which only `develop` may use, on an arm64 runner, for at most 45 minutes.
  - It takes the deploy role through OIDC.
- The deploy: CI's job `deploy-staging` calls it on a push to `develop`. It runs only after `checks`, `test`, `build` and `image` pass, and while the repository variable `STAGING_DEPLOY` is `on`. So a red commit never deploys. In order, it:
  1. Checks the environment's variables `DEPLOY_ROLE_ARN`, `API_HOST` and `ONEOFF_NETWORK_CONFIGURATION`.
  2. Builds and pushes the commit's two images, for arm64, unless they are in ECR already.
  3. Registers the migrate family's latest revision again, with the new api image. It runs that revision, and fails unless it exits 0.
  4. Registers each service's family's latest revision again, with the new image. The latest, not the revision the service runs: so a variable or a secret that an apply added since the last deploy reaches the service with this deploy, as it reaches the migrate task.
  5. Updates `barras-staging-ingest`, then `barras-staging-api`, and waits until both are stable. It fails unless each stands on its new revision, with its deployment completed.
  6. Fails unless `GET /api/v1/health`, through the load balancer, answers 200 with `ok` within six tries, 10 seconds apart. `degraded` fails it.
- Migrations run before the rollout, so the old tasks serve on the new schema for a while. ADR-0030's rule, expand then contract, makes that safe.
- One run at a time. A run that has started is never cancelled; the newest waits, and replaces any older one waiting.
- The rollback is the same workflow, started by hand from `develop` with a commit's full SHA:
  - It fails unless both of that commit's images are in ECR.
  - Then it registers and rolls out as the deploy does, without building and without migrating, so the old code runs on the newer schema (ADR-0030).
  - It does not read `STAGING_DEPLOY`.
- Running an old commit's deploy again fails at its migrate when the database holds a migration its binary lacks (ADR-0030). A revert deploys forward.

### Health checks and shutdown

- The load balancer checks `GET /api/v1/health/live`:
  - every 15 seconds, with 5 seconds to answer;
  - healthy after 2 passes, unhealthy after 3 failures;
  - ECS gives a new task 30 seconds before the checks count.
- Readiness is not the check: a database outage would make every task unhealthy and replace it.
- `barras-ingest` has no load balancer and no health check: ECS starts a new task when one exits.
- No task has a container health check: the images have no shell.
- A task gets `stopTimeout` 30 seconds, above each binary's 10-second drain.
- The target group's deregistration delay is 10 seconds, above the 5 seconds a request has (ADR-0031).
- The order of the shutdown is expected, not confirmed:
  - The spec expects ECS to drain a task at the load balancer before it sends SIGTERM. So the load balancer, not the gateway's 1001, would close a websocket still open when the delay ends.
  - The app reconnects to another task and resumes with `lastEventId` (ADR-0011).
  - The sources disagree on the order, so part B observes it on staging.

### Logs and metrics

- Each task logs through `awslogs` to its family's group, `/ecs/<family>`, kept 14 days. `APP_ENV=staging` writes one JSON object per line (ADR-0026).
- Metrics and alerts wait for their own card, "Metrics and alerts for deployed environments" (spec §3.15):
  - The internal ports stay closed.
  - The alert on `ingest_job_last_success_timestamp_seconds` moves there.
  - Until then the logs show each job's run, through the event `a run succeeded`.

### The probe of Binance

- Once the account exists, a one-off task in us-east-1 requests Binance's public market data and records each status:
  - `GET /api/v3/ticker/price?symbol=BTCUSDT` on `api.binance.com`;
  - the same request on the market-data-only host, `data-api.binance.vision`.

  `infra/README.md` gives the steps.
- The result is pending. This record stays Proposed until the result is written here; the owner then accepts the record or changes it.
- A 200 from `api.binance.com` passes. Otherwise, the fallbacks of spec §3.1:
  - the market-data-only hosts, if they answer;
  - or `barras-ingest` alone, on ECS on EC2 in the Bogotá Local Zone, in the same network. That adds about 96 ms to each write.
- Staging does not wait for the probe: no feed exists yet.

## Consequences

- Two of the expectations above stand until part B tests them on staging: the header-read timeout, and the order of deregistration and SIGTERM. If either proves wrong, a new ADR changes it.
- Until the probe passes, the first feed may still move `barras-ingest` out of the region.
- The deploy role cannot read the migrate task's logs. A failed migrate names its task, and the owner reads `/ecs/barras-staging-migrate`.
- A rollback reaches back only as far as both repositories still hold the commit's images, among the newest 30 of each.
- A rollback runs the old images with the latest revisions' variables and secrets. So what an apply registered for newer code reaches the old code too.
- An apply alone rolls nothing out. A revision it registers reaches a service at the next deploy, or at once through a rollback run to the commit that staging runs.
- Every apply passes `desired_tasks`. Its default, 0, scales both services to zero, which is also how staging stops costing Fargate while unused.
- An apply's `image_tag` is the commit staging runs. The task definitions it registers name those images, which must be in ECR.
- ADR-0036 leaves the proxy count and the network behind it to the deploy. Here the infrastructure sets them, and nothing checks them: `staging/main.tf` gives `barras-api` `API_PROXY_HOPS` at `1`, the load balancer is the one proxy, appending to `X-Forwarded-For`, and the API's security group takes connections from the load balancer's alone, on the public port. No step of the deploy reads either, so a change to one is caught by review alone.
- Only the services reach Valkey: a one-off task cannot.
- Staging runs Valkey 9.1, while `compose.yaml` and the tests run 9.2.1.
- Each task holds a public IPv4 address, which AWS charges for, in place of a NAT gateway.
- The internal ports, with `/metrics` and the detailed `/health`, are unreachable until the metrics card.
- One database zone and one cache node: losing the zone stops staging. Production is not this record's.
- ADR-0029 and ADR-0031 keep their Decisions; each points here.
