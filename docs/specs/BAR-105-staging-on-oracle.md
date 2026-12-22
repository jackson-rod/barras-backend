# BAR-105: Staging on one machine at Oracle

Date: 2026-12-21. Status: approved by the owner on 2026-12-22 (UTC), with every Call, the host `api.staging.<domain>` and Mailtrap for the email. The approval covers creating nothing at Oracle: question 2 of §9 stays open. The [plan](../plans/BAR-105-staging-on-one-machine.md) refines it.

Ticket: BAR-105 (F-20), <https://trello.com/c/9J1LfAVQ>, part B of BAR-12. Design: [foundation design](2026-11-15-barras-foundation-design.md) §6.1; [BAR-12 spec](BAR-12-hosting-and-staging.md); [ADR-0052](../adr/0052-staging-on-one-machine.md), accepted with this spec.

**Call** marks a decision of this spec that the owner has not confirmed one by one. Approving the spec accepts them.

## 1. Intent

BAR-12 planned staging on AWS, at about 80 to 100 USD a month. No AWS account was opened, and on 2026-12-21 the owner decided against it, because of cost. Staging runs instead on one arm64 machine of Oracle Cloud's Always Free tier in Bogotá, with Docker Compose.

After this ticket:

- the app reaches Barras at a public HTTPS address, for 0 USD a month;
- a merge to `develop` deploys it with no other step, and a rollback is one manual run;
- the same files run on another provider's arm64 machine;
- nothing in the repository describes AWS as the place Barras runs.

## 2. Scope

In scope:

- this spec and ADR-0052, which supersedes ADR-0037, in a pull request of docs alone;
- the implementation: the Compose file, the Caddy configuration, the scripts of the machine, the deploy workflow, and the removal of the AWS code;
- bringing staging up, with the owner.

Out of scope:

- **Production.** Its hosting is decided before launch, in an ADR of its own. Nothing here is a promise about it.
- Metrics and alerts: their card stays as BAR-12 §3.15 left it.
- The passkeys' association files at the product's root domain (BAR-13). Staging serves its own on its own host.

Until the implementation removes it, the AWS code stays in the repository, inert: the variable `STAGING_DEPLOY` is not `on`, so no job runs it.

## 3. Decisions

### 3.1 One machine, at Oracle, in Bogotá (decided by the owner)

- Shape `VM.Standard.A1.Flex`, arm64, with 2 OCPU and 12 GB, the whole Always Free allowance, in the account's home region, `sa-bogota-1`. Always Free covers the home region alone.
- Never larger, not even with the trial's credit. When the trial ends, Oracle disables A1 machines above the allowance, and deletes them 30 days later.
- Bogotá answered in 15 ms from a home connection there, against 96 ms for us-east-1 (BAR-12 §3.1).
- The boot volume has 100 GB, of the 200 GB that are free (**Call**).
- The operating system is Ubuntu LTS for arm64, with Docker Engine and its Compose plugin from Docker's repository, and unattended security updates (**Call**).
- The machine has a **reserved** public IPv4 address, so that the DNS record outlives the machine. An ephemeral address is deleted with its instance.

### 3.2 What can go wrong with a free machine

- **Idle reclaim.** Oracle may reclaim an Always Free machine it calls idle over 7 days: its page, as read on 2026-12-21, gives a 95th-percentile CPU under 20%. Its criteria for network and memory could not be confirmed. Staging will often be that idle, so reclaim is expected rather than unlikely. Users report an email a week before, and that a stopped machine can be started again.
- So a stop and a start need no hands beyond pressing start: every service restarts by itself, the address is reserved, and the data and the certificates are on volumes. Section 7 tests it with a reboot.
- No artificial load keeps the machine busy (**Call**): it would dodge the provider's rule.
- **Capacity.** A free A1 machine may be refused for lack of capacity; that is known only on creating it.

**The fallback** is a Hetzner CAX machine, arm64, on the same files, about 6 to 11 € a month, to be confirmed. It is proposed to the owner, who decides since it costs money, when any of these happens (**Call**):

1. no A1 capacity after 7 days of trying;
2. Oracle stops the machine twice in 30 days;
3. Oracle deletes the machine or closes the account.

### 3.3 The services (**Call**)

One Compose file, `infra/staging/compose.yaml`, with five services:

| Service | Image | Published | Network |
| --- | --- | --- | --- |
| `caddy` | Caddy 2, pinned by digest | 80 and 443, IPv4 | `edge` |
| `api` | `barras-api` at the commit | nothing | `edge`, `data` |
| `ingest` | `barras-ingest` at the commit | nothing | `data` |
| `postgres` | that of the root `compose.yaml` | nothing | `data` |
| `valkey` | that of the root `compose.yaml` | nothing | `data` |

- `migrate` is a sixth, under a Compose profile, run once by each deploy.
- Every service has `restart: unless-stopped`, but `migrate`.
- `APP_ENV` is `staging` and `LOG_LEVEL` is `info`. The pools keep ADR-0037's sizes: 10 for the API, 4 for the ingest. One URL serves both of the API's pools.
- The file never extends nor copies the `postgres` service of the root `compose.yaml`, whose `cluster_name` marks the local database (`compose.yaml:21`; ADR-0030). It stands under `infra/`, so the search of `just infra-check` for that setting covers it.
- It names the Postgres and Valkey images again. The root file stays the one the testkit reads, and `just infra-check` fails when the two files name different images. So staging runs exactly what the tests run, which ADR-0037 could not have.

### 3.4 The network: two layers

- Oracle's security list lets in 80 and 443 from anywhere, and 22 (section 3.10). Nothing else.
- Only `caddy` has `ports:`. Docker writes its own firewall rules for a published port, so a host firewall is not counted as a layer: a port not published is.
- So Postgres, Valkey, the API's public port and both internal ports are reachable only from the Compose networks. Section 7 tests it from outside.

### 3.5 Caddy in front (**Call**)

Caddy takes the load balancer's place: it gets and renews the certificate itself, and passes websockets. A spike ran Caddy v2.11.9 on a developer machine on 2026-12-21, in front of a test server:

| Case | Result |
| --- | --- |
| No `X-Forwarded-For`, a forged one, two forged ones | The server saw one entry, the peer Caddy saw; the forged ones were dropped |
| A websocket upgrade with a forged one | The same |
| A websocket pinged every 25 s | Open at 130 s |
| A websocket with no frame either way | Open at 200 s, when the test ended |
| `/.well-known/apple-app-site-association` | 200, no redirect |
| Port 80 | 308 to HTTPS |
| A request without `Accept-Encoding` | Caddy added `gzip` |

- `API_PROXY_HOPS` is `1`. `trusted_proxies` stays unset, which makes Caddy replace what a client sends.
- The transport sets `compression off`, so that the API never compresses for a client that did not ask.
- Silent websockets are cut by the gateway's own 60 seconds, not by Caddy. That meets BAR-12's 120-second idle rule.
- `stream_close_delay` is 5 minutes, so that reloading Caddy's configuration does not drop every websocket.
- A client slow to send its head is cut by Caddy's `read_header`, set to 10 seconds. This settles what ADR-0029 and ADR-0031 left to the proxy; ADR-0037 found no such setting on AWS's load balancer.
- `lb_try_duration` is 15 seconds, so that a request that finds the API restarting waits for it.
- Its data is on a volume, so a restart asks for no new certificate.
- TLS 1.2 and 1.3, Caddy's default.

**Not proved by the spike,** and tested in section 7: the address Caddy sees on a Linux host, since Docker on the developer's machine showed its own gateway; and a real certificate, since the spike used Caddy's internal authority. If Caddy sees the bridge's gateway on the machine, every user would share one limit on upgrades; Caddy then moves to the host's network. The ports are published on IPv4 alone because Docker may proxy an IPv6 connection to an IPv4 container, hiding its address.

### 3.6 Plaintext between the containers (**Call**)

- The binaries reach Postgres and Valkey without TLS: no `sslmode` in the database URLs, and a `redis://` URL.
- Those bytes never leave the machine's kernel. Who could read them there is root on the host, who can read the volumes and the secrets too. TLS would add certificates to renew by hand and protect against no one.
- `SSL_CERT_FILE` replaces the roots of all three clients (ADR-0036), so a private authority for Valkey would have to be merged with the public roots in the image.
- ADR-0036 says that a deployed server refuses plaintext. ADR-0052 narrows that: it holds for every server reached over a network, and not for one on the same host's private Compose network. The code and the tests of TLS stay, for production.
- So the unpublished ports are the whole protection. Hence the two layers of section 3.4.

### 3.7 Postgres and Valkey

- Postgres takes SCRAM passwords. Its three roles and their rights are those of `infra/staging/sql/roles.sql`, unchanged in effect. Each deploy runs it twice, as the superuser, through the socket inside the container (**Call**): before the migrations, which log in as the `barras_owner` it makes, and after them, since only then do the tables exist whose rights it takes away (`infra/staging/sql/roles.sql:64-80`). ADR-0037 left the second run to the owner's memory; a forgotten one leaves `barras_ingest` rights it must not have.
- Postgres logs a statement that fails whole, and the script's `ALTER ROLE` statements carry passwords. So its session sets `log_min_error_statement` to `panic`, and no password reaches the logs.
- Valkey keeps nothing on disk, as in the tests. Its default user is off; the user `barras` reaches the keys and channels under `barras:` alone, without the dangerous commands. Its ACL file holds the password's SHA-256.
- **Backups** (**Call**): `pg_dump` every night, kept 7 days, on the same machine. That covers a mistake, not the loss of the machine. Staging holds test data alone, and losing it is acceptable; no real person's data belongs there.

### 3.8 Secrets and configuration (**Call**)

- The secrets are files on the machine, `/etc/barras/api.env`, `ingest.env`, `migrate.env` and `roles.env`, owned by root with mode 0600. Compose hands each service its own file alone. Only `migrate` gets the owner role's URL.
- A script on the machine draws the passwords, the access token key, the HMAC key and the retention key. The owner types in what comes from other services. No secret passes through GitHub, a chat or the repository.
- The owner keeps a copy of `API_RETENTION_KEY` in a password manager.
- Values that are not secret stand in the Compose file. The host is one variable, `API_HOST`: the repository names no domain, no account and no address.

### 3.9 Images

- The `Dockerfile`'s, for arm64, tagged with the commit's full SHA, in GitHub's container registry. The workflow pushes them with its own short-lived token and refuses to overwrite a tag.
- The packages are public, so the machine pulls with no credential. They hold what the public repository already holds. GitHub does not let a public package become private again. The first push is expected to make them private: GitHub's docs say so for its Enterprise Server, and it was not confirmed for github.com. Then the first deploy fails at the pull, the owner makes both public, once, and runs it again.
- The images stop carrying `infra/certs/rds-global-bundle.pem`. ADR-0036 put it there for a managed database on AWS; if production needs a root, its ADR brings it.

### 3.10 The deploy (**Call**)

The same workflow, `deploy-staging.yml`, on the same conditions as ADR-0037: a push to `develop`, after `checks`, `test`, `build` and `image` pass, while `STAGING_DEPLOY` is `on`. One run at a time, never cancelled.

1. The workflow builds and pushes the two images, unless they exist.
2. It connects by SSH, as the user `deploy`, and sends `deploy <sha>`.
3. On the machine, a script owned by root:
   1. accepts `deploy` or `rollback` and 40 hexadecimal characters, nothing else;
   2. fetches `develop` from the public repository, and refuses a commit that is not on it;
   3. takes `infra/staging` from that commit;
   4. pulls the images; runs the roles script, `migrate`, then the roles script again; stops at the first failure, with the old services still running;
   5. replaces `ingest`, then `api`;
   6. prints the commit each service runs.
4. The workflow fails unless the script exits 0, the commits printed are the one asked for, and `GET /api/v1/health` answers 200 with `ok` within six tries, 10 seconds apart.

- **The key.** AWS gave the workflow short-lived credentials through OIDC; plain SSH has none. So a long-lived key lives in the GitHub environment `staging`, which only `develop` may use. On the machine it is bound to that one script, with no shell, no forwarding and no terminal. Whoever steals it can deploy or roll back to commits already on `develop`, and nothing else. The host's key is pinned in the workflow.
- Port 22 is open to every address, since GitHub's runners have no fixed ones. Passwords and root logins are off.
- **The script does not update itself.** The owner installs a new version by hand, so a commit cannot change what the key may do.
- **The rollback** is the workflow run by hand with a SHA. It swaps the images alone: no build, no migration, and the Compose file stays that of the last deploy.
- **Each deploy has a gap.** Compose stops a container before it starts the next, so the API is away for some seconds and every websocket closes with 1001; the app reconnects and resumes. For staging this is accepted.
- Not chosen: a self-hosted runner, since the repository is public and a pull request could run code on it; building on the machine, which would spend its two processors; a machine that polls for new images, since CI would not know whether a deploy worked.

### 3.11 Health, shutdown and logs

- No container has a health check: the images have no shell. A process that exits is restarted by Docker. One that hangs without exiting is not, until the metrics card (**Call**).
- `stop_grace_period` is 30 seconds. Docker's default, 10, equals the binaries' drain and would kill them at its edge.
- Containers log to journald, which keeps 14 days and at most 2 GB. Docker's default driver never rotates its files.

### 3.12 No OpenTofu (**Call**)

- What OpenTofu would describe here is one network, one address and one machine. It would need the account's API key on a laptop and a place for its state, and it would tie the files to one provider.
- The owner creates those in Oracle's console, following `infra/README.md`. A setup script does the rest, and does the same on Hetzner.
- `infra/bootstrap`, `infra/modules` and the OpenTofu files of `infra/staging` are deleted; git keeps them. Production's ADR decides again.

### 3.13 The host

- `api.staging.<domain>`, an A record at Cloudflare set to DNS only: Cloudflare's proxy would add a hop, and `API_PROXY_HOPS` would be wrong.
- That host is staging's passkey relying party (glossary; BAR-95 plan Q3). Changing it later makes every passkey of staging useless.

### 3.14 What becomes of BAR-12's decisions

| BAR-12 | Here |
| --- | --- |
| §3.1 AWS | Replaced: 3.1, 3.2 |
| §3.2 Fargate | Replaced: 3.3 |
| §3.3 Network | Translated: 3.4 |
| §3.4 Load balancer | Translated: 3.5 |
| §3.5 Client's address | Kept: 3.5 |
| §3.6 Postgres | Roles kept, TLS dropped: 3.6, 3.7 |
| §3.7 Valkey | User kept, TLS dropped: 3.6, 3.7 |
| §3.8 Secrets | Translated: 3.8 |
| §3.9 Images | Kept, in another registry: 3.9 |
| §3.10 OpenTofu | Dropped: 3.12 |
| §3.11 Deploy | Translated: 3.10 |
| §3.12 Health checks | Reduced: 3.11 |
| §3.13 Shutdown | Kept: 3.11 |
| §3.14 Logs | Kept, 14 days: 3.11 |
| §3.15 Metrics | Kept: they wait |
| §3.16 Domain | Kept: 3.13 |

## 4. Changes

With this spec, docs alone:

- ADR-0052 is added as Proposed; ADR-0037 becomes superseded by it; both in the index.
- ADR-0036 gains a pointer to the narrowing of section 3.6.
- `CLAUDE.md` and `README.md` gain a sentence each. What they say of AWS stays while that code does.

With the implementation:

| Where | What |
| --- | --- |
| `infra/staging/` | A new `compose.yaml`, `Caddyfile`, the setup, secrets, deploy and backup scripts; `sql/roles.sql` stays, its comments updated |
| `infra/bootstrap`, `infra/modules`, `infra/certs`, `*.tf` | Deleted |
| `infra/README.md` | Rewritten as the owner's guide |
| `Dockerfile:53`, `.dockerignore:15` | No RDS bundle |
| Root `compose.yaml:15,45` | The comment that calls it the one place that names each image: the staging file names it too, held equal |
| `.github/workflows/deploy-staging.yml:118-300` | GitHub's registry and SSH in place of ECR, OIDC and ECS. The health loop, from line 301, stays |
| `.github/workflows/ci.yml:463-474` | The permissions it hands the workflow; the conditions stay |
| `justfile:27-67,238-269` | `setup` installs no OpenTofu. `infra-check` keeps the `cluster_name` search, validates the Compose file and the Caddyfile, and compares the images; it then needs Docker, as `verify` already does |
| `CLAUDE.md`, `README.md` | The hosting paragraphs, the commands and the layout |
| ADR-0029, ADR-0031, ADR-0036 | Their pointers to ADR-0037; their Decisions stay |

No crate changes, and neither does `openapi.json`. BAR-34 gives `barras-ingest` a Valkey URL: whichever merges second adds it to the staging files.

## 5. Configuration

From `.env.example` as of this spec. Every one is required, or the binary does not start.

| Variables | Source |
| --- | --- |
| `APP_ENV`, `LOG_LEVEL`, the bind addresses, the pool sizes, `API_PROXY_HOPS`, `API_APPLE_KEYS_URL`, `API_GOOGLE_KEYS_URL`, `INGEST_TRM_URL`, `INGEST_FX_PAIRS_URL`, `INGEST_EXPO_PUSH_URL` | The Compose file |
| `API_PASSKEY_RP_ID`, `API_PASSKEY_ORIGINS` | Derived from `API_HOST` |
| `API_DATABASE_URL`, `API_DATABASE_READ_URL`, `INGEST_DATABASE_URL`, `API_VALKEY_URL`, `API_ACCESS_TOKEN_KEYS`, `API_HMAC_KEY`, `API_RETENTION_KEY` | Drawn on the machine |
| `API_SMTP_URL`, `API_EMAIL_FROM`, `INGEST_SMTP_URL`, `INGEST_EMAIL_FROM` | The owner, from the email service |
| `API_APPLE_AUDIENCES`, `API_GOOGLE_AUDIENCES`, `API_APPLE_APP_IDS`, `API_ANDROID_APPS` | The owner, from the app's accounts |
| `INGEST_EXPO_ACCESS_TOKEN` | The owner, from Expo; read by `notify` alone, so the service starts without it |

A value of the app's accounts that does not exist yet takes a well-formed placeholder. The sign-in it belongs to then refuses everyone; the email code still works.

## 6. Tests

- `just infra-check`, in `just verify` and CI, as section 4 says. A test shows it fails on a `cluster_name` and on images that differ.
- The deploy script is tested without a machine: it refuses anything but its two commands, a malformed SHA and a commit not on `develop`.
- The Compose file is brought up once on a developer machine, with Caddy's internal authority, before the machine exists.
- `int_roles` goes on running `roles.sql`.

## 7. Done when

BAR-12 §7, part B:

| Item | Here |
| --- | --- |
| 1. Infrastructure applied, roles created | Translated: 1 |
| 2. Health answers `ok` | Kept: 2 |
| 3. `a run succeeded` in the logs | Kept: 3 |
| 4. A websocket upgrade closes with 4401 | Kept: 4 |
| 5. A merge deploys alone | Kept: 5 |
| 6. The probe of the market source | Translated, from Binance to Bitstamp: 6 |
| 7. The OIDC role | Dropped with AWS; the SSH key: 7 |
| 8. 31 upgrades with forged addresses | Kept, with a check it lacked: 8 |

In the repository, `just verify` is green and no AWS code is left. On the machine:

1. The owner's guide was followed from nothing to a running staging, and corrected where it failed.
2. `GET https://api.staging.<domain>/api/v1/health` answers 200 with `ok`, on a certificate a phone trusts.
3. The logs hold `a run succeeded` for `prune_ingest_runs`.
4. A websocket with no valid token gets `UNAUTHENTICATED` and close 4401. One that is pinged stays open past 2 minutes.
5. A merge to `develop` deploys with no other step, and a rollback to the commit before works.
6. From the machine, Bitstamp's REST and websocket answer. They answered from a home connection on 2026-12-22 (UTC), which says nothing about a cloud's address.
7. The deploy key gets no shell, and is refused a commit that is not on `develop`.
8. The address Caddy logs for a request is the tester's own public one. Then 31 upgrades in a minute, each with a forged `X-Forwarded-For`, get 429 on the 31st. The first check matters: with every client seen as one address, the second passes too.
9. From outside, only 22, 80 and 443 answer on the machine.
10. After a reboot, item 2 holds with no hands.
11. A backup restores into an empty database.

## 8. Decisions to record

ADR-0052, Staging on one machine. It supersedes ADR-0037 whole, and narrows one sentence of ADR-0036 (section 3.6). Approving this spec accepts it.

## 9. Questions for the owner

1. **The spec and its Calls:** approved? Those most worth a look are the gap in each deploy (3.10), backups on the same machine (3.7) and no OpenTofu (3.12).
2. **The machine:** may it be created, and by whom, once the implementation is merged? It costs nothing within section 3.1. This is asked again before anything is created.
3. **The host:** `api.staging.<domain>`? It is hard to change later (3.13).
4. **The email service for staging:** Mailtrap, as decided before? It needs its SMTP URL typed in on the machine.

The owner's own steps, which the guide will give one by one: the DNS record; the four values of the GitHub environment (the SSH key, the host's key, the machine's address and `API_HOST`); the secrets of other services; `STAGING_DEPLOY`; and, after the first push of the images, making the two packages public.

## 10. Left to the plan

- The exact versions and digests of Caddy, Ubuntu and Docker.
- The limits of memory of each service.
- How many old images the machine keeps.
- How the setup script treats the firewall rules that Oracle's Ubuntu images carry.

## 11. Risks

- **Oracle stops or takes the machine.** Section 3.2: a start is enough, or the fallback on the same files.
- **One machine is one point of failure.** Accepted for staging; not a model for production.
- **Docker is root.** The script runs as root on input from the network. Hence its two fixed commands and the check against `develop`.
- **A bad merge to `develop` reaches the machine.** Whoever merges can change the Compose file, and so the host. The owner alone merges.
- **Staging no longer rehearses TLS to the data stores.** The tests do; production's ADR has to try it on its own servers.

## Sources

Read on 2026-12-21:

- Oracle, [Always Free Resources](https://docs.oracle.com/en-us/iaas/Content/FreeTier/resourceref.htm) and [Free Tier](https://docs.oracle.com/en-us/iaas/Content/FreeTier/freetier.htm); [public IP addresses](https://docs.oracle.com/iaas/Content/Network/Tasks/managingpublicIPs.htm). Users' reports on reclaim: Oracle's community, discussions 664398, 671904 and 680560.
- Docker, [`stop_grace_period`](https://github.com/docker/docs/blob/main/content/reference/compose-file/container-spec.md) and [logging drivers](https://github.com/docker/docs/blob/main/content/manuals/engine/logging/configure.md).
- Caddy, [`reverse_proxy`](https://caddyserver.com/docs/caddyfile/directives/reverse_proxy).
- GitHub, [visibility of packages](https://docs.github.com/en/packages/learn-github-packages/configuring-a-packages-access-control-and-visibility).
