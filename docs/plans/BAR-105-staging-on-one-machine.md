# BAR-105: staging on one machine, implementation plan

Date: 2026-12-22. Spec: [BAR-105 spec](../specs/BAR-105-staging-on-oracle.md), approved by the owner on 2026-12-22 (UTC) with every Call of it, the host `api.staging.<domain>` and Mailtrap for staging's email. [ADR-0052](../adr/0052-staging-on-one-machine.md) is accepted with it.

The work has two parts:

- **The repository** (tasks 1 to 9, this pull request): the Compose file, the Caddyfile, the machine's scripts, the deploy workflow, the owner's guide, and the removal of the AWS code.
- **The machine** (section "On the machine"): spec §7, items 1 to 11. Nothing is created at Oracle before the owner says yes to that step; the approval of the spec does not cover it (spec §9, question 2).

The ADRs that bind it: ADR-0052; ADR-0030 (the local-database guard, forward-only migrations); ADR-0036 (the client's address, TLS to the stores, narrowed by the spec's §3.6); ADR-0015 (what a log never holds); ADR-0016 (configuration).

It adds no migration, no route and no dependency, and changes no production code of a crate.

## How the work runs

- **One pull request**, `feat/BAR-105-staging-on-one-machine`, from `develop` at `b334d81`.
- **BAR-34 is open at the same time** (pull request 42). It edits `roles.sql`, `infra/README.md`, `CLAUDE.md`, `README.md` and `.env.example`, which this ticket edits too. So the new files come first and the shared ones last. Its state is read again before task 7; once it is on `develop`, `develop` is merged into this branch, never rebased, and task 8 applies. If it is still open when this branch is done, task 8 is BAR-34's (spec §4).
- **`STAGING_DEPLOY` stays off**, so merging this deploys nothing.
- **The card** is in `EN PROCESO`, and goes to `EN PRUEBA` when the branch is pushed. It reaches `APROBADA` only when the machine's part is done too.

## Refinements of the spec

**R1. Postgres's own superuser password is in `roles.env`.** The spec names four secret files and hands each service its own alone (§3.8), but not where the superuser's password goes, which the image asks for on its first start. `roles.env` holds `POSTGRES_PASSWORD` and the three roles' passwords, and is the file of the `postgres` service. So `psql`, run inside that container, finds the three that `roles.sql` reads with `\getenv` in its environment, and no password is an argument of any command. The superuser logs in through the socket alone.

**R2. One Valkey user per binary.** ADR-0052 says one user, `barras`, which was right while only `barras-api` spoke to Valkey. BAR-34 makes `barras-ingest` a second client, which needs far less. So `barras` is the API's, as the spec has it, and BAR-34's variables come with a user `ingest` that may do three things: publish on `barras:rt:ticks`, set `barras:rt:quote:*`, and answer a ping. Task 8 adds it, and the sentence of ADR-0052 says so before the ADR is marked Accepted. (2026-12-23: and publish on `barras:rt:trends`, which BAR-38's trends need.)

**R3. The deploy fails on a service that does not stay up.** A process that exits is restarted for ever, so a missing variable of `barras-ingest` would leave it "running the commit", and the API's health says nothing about it. ECS's circuit breaker caught this before. So the script waits 15 seconds after each replacement, then fails unless the container runs and its restart count has not grown.

**R4. The new files take the place of the old ones after the migrations.** The script prepares the commit's `infra/staging` in a folder apart, runs the roles and the migrations with it, and only then copies it over the one in use. So a deploy that stops halfway leaves the files of the services still running, and a rollback uses the last whole deploy's (§3.10).

**R5. The tests are Rust tests of `xtask`.** The spec says no crate changes; none does in production code. The deploy script and the checks of `infra/` are run by `crates/xtask/tests/staging_check.rs`, `staging_deploy.rs` and `staging_secrets.rs`, in a temporary folder with a real git repository and a stand-in for `docker`, so `just test` runs them, without Docker and without root.

**R6. Caddy's access log holds the address, the method, the status and the duration.** Item 8 of §7 reads the address there. Its filter drops the URI, whose query string ADR-0015 keeps out of the logs, and every header.

## Settled points (§10 of the spec, and what the code leaves open)

**S1. Versions.**

- Caddy 2.11.9, the newest release on 2026-12-22, pinned by tag and digest: `caddy:2.11.9@sha256:ba5419d52b77fc3e52d78418342ed27f009d9d36dbae790d12a5dfbbde1b4ab7`.
- Ubuntu 24.04 LTS. Whether Oracle offers 26.04 for this shape could not be confirmed. The setup script accepts either and refuses anything else.
- Docker Engine and its Compose plugin from Docker's repository, at least Compose 2.32, held back from the unattended upgrades: an upgrade of Docker restarts every service, so the owner runs it. Ubuntu's security updates apply by themselves, and restart the machine at 04:00 in Bogotá when they need it.

**S2. The Compose file** is `infra/staging/compose.yaml`, project `barras-staging`.

- The secret files are read with `format: raw`, so a `$`, a `#` or a quote in a value stays as written; tried on Compose 5.1.
- `BARRAS_ETC` names their folder, `/etc/barras` unless set, so that the file runs on a developer machine too.
- `API_HOST`, `IMAGES` (the registry and its owner), `API_SHA` and `INGEST_SHA` are required variables: none has a default, and the repository names no account.
- `api`, `ingest` and `migrate` run with a read-only file system, no capability and no way to gain one.
- `data` is an internal network, so `postgres` and `valkey` cannot reach the internet; `ingest` calls its sources by a third one, `egress`, and `api` by `edge`.
- `caddy` has a read-only file system too, and only the capability to bind its ports.

**S3. Memory limits**, of 12 GB: `postgres` 3 GB, `api` 1 GB, `ingest` 512 MB, `valkey` 512 MB, with its own `maxmemory` at 384 MB and no eviction, so that it refuses a write rather than being killed, and `caddy` 256 MB. The rest is the system's and its cache. `postgres` gets 256 MB of shared memory, since Docker's 64 MB is too little for a parallel query.

**S4. Images kept**: the one each service runs and the one before. A rollback further back pulls again, since the registry keeps them all.

**S5. The firewall of Oracle's Ubuntu images.** They come with rules of their own, which let in port 22, refuse the rest, and guard the boot volume's network. The setup script leaves them as they are, and installs no other firewall: Docker puts the rules of a published port ahead of them. This cannot be tried without the machine: items 2, 9 and 10 of §7 prove it, item 10 because a restart loads both sets of rules again. If Caddy has to move to the host's network (spec §3.5), 80 and 443 need a rule there, and the guide says which.

At Oracle, the link-local range `169.254.0.0/16` holds the machine's metadata and can hold its boot volume, and those rules guard them from the host's users, not from a container. So `barras-firewall.service` drops the containers' traffic to it, name resolution aside, in the chain Docker leaves to the owner. The guide checks it from a container.

**S6. SSH.** The user `deploy` has no password. A `Match User deploy` block of a file in `/etc/ssh/sshd_config.d/` names its key file, owned by root, and forces its one command, with no terminal and no forwarding. That command is `sudo` on `/usr/local/sbin/barras-deploy`, the only thing its rule in `sudoers` allows, with what the client asked for as one quoted argument. Root logins and passwords are off for everyone.

**S7. The deploy script**, `infra/staging/deploy.sh`, installed as `/usr/local/sbin/barras-deploy`.

- Its one argument must match `^(deploy|rollback) [0-9a-f]{40}$` whole, or it exits 2 having touched nothing.
- One run at a time, by a lock.
- `/etc/barras/staging.conf` gives `API_HOST` and `IMAGES`, the registry and its owner, read line by line, never run. The public repository is the remote of a clone that the setup script makes.
- A deploy: fetch `develop`; refuse a commit that is not on it; prepare its files (R4); pull; `up` for `postgres` and `valkey`; wait until Postgres answers over TCP; roles; `migrate`; roles; copy the files over; replace `ingest`, then `api`, each checked (R3); `up` for `caddy`, then reload its configuration.
- A rollback: the same checks of the commit, then pull and replace the two services with the files in use.
- It ends by printing `ingest <sha>` and `api <sha>`, read from the running containers, not from what it was asked.
- The roles' session sets `log_min_error_statement` to `panic` through `PGOPTIONS` (spec §3.7).

**S8. The registry.** The images are `ghcr.io/<owner>/barras-api` and `barras-ingest`. The workflow asks the registry for the commit's manifest: 200 means it is there; 404, no such tag; 401 or 403 is what the registry answers for a package that does not exist yet, as tried on 2026-12-22 without credentials, so a deploy goes on to build, and the push itself fails if the refusal was real. A rollback needs 200 twice. Any other answer stops the run. Tags are never overwritten because a found image is never built.

**S9. The backup.** A systemd timer runs `infra/staging/backup.sh` at 03:45 in Bogotá: `pg_dump` in the custom format, to a temporary name, then renamed; files older than 7 days go only once the new one is whole. The guide gives the restore, which task 4 tries.

**S10. The secrets script**, `infra/staging/secrets.sh`, draws what §5 of the spec says is drawn, with `openssl`: passwords of 32 letters and digits, so that a URL carries them unescaped; the Ed25519 key, whose kid is `staging-1`; the two 32-byte keys. It asks for the owner's values without echoing the secret ones. It never overwrites a file that exists, so running it again draws nothing. It writes Valkey's ACL file, with the password's SHA-256.

**S11. The logs.** The setup script sets Docker's driver to journald in `daemon.json`, not the Compose file, which also runs on a developer machine that has no journald, and journald's limits to 14 days and 2 GB.

## Tasks

Each is one commit, through the hooks. A script's test comes before the script.

**1. The Compose file and its check.** `infra/staging/compose.yaml` (S2, S3), `infra/staging/caddy/Caddyfile` (spec §3.5, R6), and `infra/check.sh`, which `just infra-check` runs:

- first, with no Docker: `infra/` does not name the setting of the local Postgres (ADR-0030), and the images of `postgres` and `valkey` are, character for character, those of the root `compose.yaml`;
- then `docker compose config` on the file, without its secret files, and `caddy validate` and `caddy fmt --diff` in the pinned image.

Tests: it passes on the repository's files; it fails, naming the reason, on a copy that names the setting, and on copies whose `postgres` or `valkey` image differs by its tag, by its digest, or is missing.

**2. The deploy script** (S7, R3, R4). Tests, with a stand-in for `docker` that records its calls:

- refused, having called nothing: no argument, another command, a short, long or upper-case SHA, a second line, a trailing `; id`;
- a commit that is not on `develop`, and one that does not exist, are refused before any image is pulled;
- a deploy's calls come in the order of S7;
- a failed pull, first roles, migration or second roles leaves the files in use as they were, and replaces no service;
- a service that restarts after its replacement fails the run;
- a rollback runs neither the roles nor `migrate`, and leaves the files as they were;
- a second run while one holds the lock is refused.

**3. The machine's scripts**: `setup.sh` (S1, S5, S6, S11), `secrets.sh` (S10), `backup.sh` with its systemd units (S9). `setup.sh` can run again without harm. Tests: `secrets.sh` writes the four files with every variable of `.env.example` that the Compose file does not set, so that a new variable fails the test until staging has it; and a second run changes none. That the binaries accept the values is task 4's.

**4. The stack on a developer machine**, once, by hand (spec §6), with Caddy's internal authority and the images built from this branch. It must show:

- the deploy script brings it up from nothing, and a second deploy and a rollback pass;
- the health answers `ok`, not `degraded`, so the API's commands pass Valkey's ACL, and a websocket gets `UNAUTHENTICATED` and close 4401;
- a request sent while `api` is replaced is answered rather than refused;
- no password is in the logs of `postgres` when a statement of the roles script fails;
- only 80 and 443 are published;
- a dump restores into an empty database.

What it finds is fixed in the task it belongs to, and written here under "What the rehearsal showed".

**5. The workflow.** `deploy-staging.yml`: GitHub's registry with the workflow's own token (S8), then SSH with the host's key pinned, then the comparison of the commits printed, then the health loop as it is. It checks its variables by name first, as today: `API_HOST`, `DEPLOY_HOST` and `DEPLOY_HOST_KEY`, and the secret `DEPLOY_SSH_KEY`. The job may write packages, and no longer asks for an OIDC token. `ci.yml` hands it those permissions, pulls Caddy's image with Postgres's, and loses its three OpenTofu steps.

**6. AWS leaves.** `infra/bootstrap/`, `infra/modules/`, `infra/certs/`, the `*.tf` files and the lock file of `infra/staging/`; the bundle in `Dockerfile` and `.dockerignore`, so no file of `infra/` enters an image; OpenTofu in `just setup` and `.gitignore`. Both images are built again.

**7. The documents.** After reading the state of pull request 42.

- `infra/README.md`, the owner's guide, from the console to a running staging, with the rollback, the rotation of each secret, the restore, the test notification, the move to the fallback and the checks of §7.
- `CLAUDE.md` and `README.md`: hosting, commands, layout, images.
- The spec's status, ADR-0052 `Accepted` with its row and the sentence of R2, and the pointers of ADR-0029, ADR-0031 and ADR-0036.
- The comments that name the roles task, the load balancer or the RDS master: `roles.sql`, `int_roles.rs`, `crates/testkit/src/postgres.rs`, `.env.example` and the root `compose.yaml`.

**8. BAR-34's variables, if it has merged** (R2): `INGEST_SOURCES=bitstamp` and Bitstamp's two URLs in the Compose file, `INGEST_VALKEY_URL` drawn by `secrets.sh`, and the user `ingest` in Valkey's ACL. Task 4's bring-up is then run again, and a quote must reach Valkey.

**9. The end.** One code review and one security audit over the whole branch, their fixes, then the push, whose hook runs `just verify`, and the pull request.

## What the rehearsal showed

Task 4, on 2026-12-22, on a developer's machine with arm64 images, a registry of its own and Caddy's internal authority:

- The first deploy, from nothing, brought all five services up, and the health answered `ok`. A websocket with a wrong token got `UNAUTHENTICATED` and close 4401, through Caddy.
- During the second deploy, 139 requests in a row were answered 200. `postgres`, `valkey` and `caddy` were not replaced.
- A rollback swapped both images. With a variable missing, `ingest` was reported as not staying up, and the deploy failed.
- `barras_ingest` cannot read the refresh tokens, nor `barras_api` write the catalog. No password was in the logs of `postgres`.
- A dump restored into an empty database, with its rows, its history of migrations and its rights.
- On Ubuntu 24.04, in a container, the deploy key ran its one command as root, with whatever was asked as one argument; `sftp`, forwarding and any other `sudo` were refused.
- The review found what macOS hides: on Linux, Valkey's own user could not read its ACL file, and Caddy logged a failed request whole. Both are fixed, the first tried on a Linux file system.
- After the security audit's fixes, the stack was brought up again from nothing: the health `ok`, the websocket as before, both rates stored by `ingest` through its own way out, and none for `postgres`.
- Once BAR-34 was on `develop`, task 8 was done here and the stack brought up again: the 40 quotes of Bitstamp reached Valkey through the user `ingest`, which could neither read them, nor write another key, nor publish on another channel.
- Caddy offered HTTP/3, on a port no one publishes: the Caddyfile now keeps to HTTP/1.1 and HTTP/2.

Not tried there: a restart of Docker, which would have stopped the other containers of that machine, so item 10 of §7 is its only proof; and `setup.sh` whole, which needs a real machine.

## On the machine

After the merge, and only with the owner's yes to each thing created:

1. The owner's steps at Oracle, Cloudflare, Mailtrap and GitHub, as the guide gives them.
2. The setup and secrets scripts, and the first deploy, with `STAGING_DEPLOY` turned on.
3. Items 1 to 11 of the spec's §7. What cannot be known before: the address Caddy sees (item 8), the firewall (S5), a real certificate (item 2), and whether Bitstamp answers a cloud's address (item 6).

Where the guide proves wrong, a small pull request corrects it.

## Carried to later cards

- Metrics, alerts, and a process that hangs without exiting (spec §3.11): the metrics card.
- Production's hosting, with TLS to its stores and its certificates: an ADR of its own, before launch.
- How `barras-api retained-consents` runs in production, and what a restored backup needs put right from the deletions' trail: BAR-61.
