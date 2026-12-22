# ADR-0052: Staging on one machine

Status: Accepted
Date: 2026-12-21

## Context

- ADR-0037 put staging on AWS: ECS on Fargate, RDS and ElastiCache, at about 80 to 100 USD a month. Its code was written and never applied: no account was opened.
- On 2026-12-21 the owner decided against AWS, because of cost: one person builds Barras, and it has no users yet.
- Oracle Cloud's Always Free tier gives one arm64 machine of 2 OCPU and 12 GB in the account's home region, Bogotá, 15 ms away against 96 ms for us-east-1 (BAR-12 spec §3.1).
- ADR-0036 has a deployed server refuse plaintext. It was written for servers reached over a network.
- ADR-0029 and ADR-0031 left a header-read timeout to the proxy, and ADR-0037 found no setting for it on AWS's load balancer.
- Binance, whose probe kept ADR-0037 Proposed, is no longer a source (ADR-0051).
- The BAR-105 spec holds the reasons and the spike of the proxy.

## Decision

This record supersedes ADR-0037 whole. It is about staging: production's hosting gets a record of its own before launch.

### Provider

- One `VM.Standard.A1.Flex` machine at Oracle, in `sa-bogota-1`, of 2 OCPU and 12 GB, never more, with a reserved public IPv4 address.
- The fallback is an arm64 machine at Hetzner, on the same files. It is proposed to the owner when there is no capacity for 7 days, when Oracle stops the machine twice in 30 days, or when it deletes it.
- No artificial load keeps the machine from being called idle.

### Compute

- Docker Compose, in `infra/staging/compose.yaml`: `caddy`, `api`, `ingest`, `postgres` and `valkey`, which restart by themselves, and `migrate`, run once by each deploy.
- `APP_ENV` is `staging` and `LOG_LEVEL` `info`. The pools are 10 for `barras-api`, with one URL for both, and 4 for `barras-ingest`.

### Network and proxy

- Only Caddy publishes ports, 80 and 443, on IPv4. The provider's firewall lets in those and 22. The other services, and both internal ports, are reachable from the Compose networks alone.
- Caddy terminates TLS with a certificate it gets itself, replaces any `X-Forwarded-For` a client sends, and so `API_PROXY_HOPS` is `1`. It gives a request's head 10 seconds, and does not cut a silent websocket: the gateway does.
- The host is a name under the product's domain, with a DNS record that no proxy fronts. The repository names no domain, account or address.

### Postgres and Valkey

- Both run the images of the root `compose.yaml`, which `just infra-check` holds equal. `infra/` never names the setting that marks the local database (ADR-0030).
- Postgres has the roles `barras_owner`, `barras_api` and `barras_ingest`, with SCRAM passwords and the rights of `infra/staging/sql/roles.sql`, which each deploy runs before the migrations and again after them.
- Valkey keeps nothing on disk. Its default user is off, and each binary that speaks to it has a user of its own: `barras-api`'s reaches the keys and channels under `barras:` alone, without the dangerous commands; `barras-ingest`'s, from the ticket that gives it a Valkey URL, only what it writes there.
- The binaries reach both in plaintext. ADR-0036's rule, that the server refuses plaintext, holds for every server reached over a network, and not for one on the private Compose network of the same host.
- A dump every night, kept 7 days on the machine.

### Secrets

- Files on the machine, owned by root, one per service, drawn there or typed by the owner. None passes through GitHub or the repository.

### Images

- For arm64, tagged with the commit's full SHA, in GitHub's container registry, public. A tag is never overwritten.
- They no longer carry the RDS certificate bundle, which ADR-0036 describes.

### No infrastructure as code

- The owner creates the network, the address and the machine by hand, following `infra/README.md`; scripts do the rest. OpenTofu and the AWS code are removed.

### The deploy and the rollback

- `deploy-staging.yml`, in the GitHub environment `staging`, on a push to `develop`, after `checks`, `test`, `build` and `image` pass and while `STAGING_DEPLOY` is `on`. One run at a time, never cancelled.
- It pushes the images, then connects by SSH with a key that can run one script, with two commands: deploy, or roll back to, a commit on `develop`. The owner alone updates that script.
- The order is roles, migrate, roles, `ingest`, `api`: the migrations log in as a role the script makes, and it takes away rights on tables they make. Migrations run while the old code serves, which expand then contract makes safe (ADR-0030).
- It fails unless both services run the commit asked for and `GET /api/v1/health` answers 200 with `ok` within six tries, 10 seconds apart.
- The rollback, started by hand with a commit's SHA, swaps the images alone, and neither builds nor migrates.

### Health, shutdown and logs

- No container has a health check, since the images have no shell. Docker restarts a process that exits.
- A container gets 30 seconds to stop, above the binaries' 10-second drain.
- The logs go to journald, kept 14 days, at most 2 GB. Metrics and alerts wait for their own card.

## Consequences

- Staging costs nothing, and runs the same Postgres and Valkey as the tests.
- Oracle may stop the machine for being idle. A start brings everything back, by design.
- Each deploy takes the API away for some seconds and closes every websocket.
- A process that hangs without exiting stays so until someone sees it.
- A long-lived SSH key replaces OIDC's short-lived credentials. What it can do is bounded by the script.
- Losing the machine loses staging's data. No real person's data belongs there.
- Staging does not rehearse TLS to the data stores, nor a managed database. Production's record has to.
- Expected, not confirmed until staging runs: the client's address that Caddy sees behind Docker's published ports, the certificate from a public authority, the wait of requests during a deploy, and Bitstamp's answer to the machine's address. If the first fails, Caddy moves to the host's network.
- ADR-0029, ADR-0031 and ADR-0036 keep their Decisions but for the narrowing above; their pointers name this record.
