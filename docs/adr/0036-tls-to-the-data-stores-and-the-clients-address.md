# ADR-0036: TLS to the data stores and the client's address

Status: Accepted
Date: 2026-12-12

## Context

- ADR-0030 left TLS to the database to BAR-12: no TLS backend of sqlx was compiled, and the URL rule refused any query string, `sslmode` included. ADR-0032 left `rediss://` and a managed Valkey's password to it. ADR-0033 left the client's address behind a proxy, by which the limit on upgrades counts.
- BAR-12 deploys staging: a managed Postgres and a managed Valkey, reached over a network, and the tasks of `barras-api` behind a load balancer, whose address every request would otherwise carry as its peer's (BAR-12 spec §3.4 to §3.7).
- The owner approved the spec on 2026-12-12. Its **Calls** are accepted with it, and this record with them (spec §8). Two of the plan's refinements shape it: the test of TLS to Valkey runs the binary as a process, and the realtime adapter does not change (plan, refinements 2 and 4).
- Hosting itself, the provider, the network, the servers' settings and the deploy, was ADR-0037's, and is ADR-0052's for staging.

## Decision

### TLS to Postgres

- sqlx takes the feature `tls-rustls-ring-native-roots`: rustls on `ring`, with the operating system's roots. No other TLS backend of sqlx is compiled.
- A database URL, `API_DATABASE_URL`, `API_DATABASE_READ_URL` and `INGEST_DATABASE_URL` alike, keeps ADR-0030's rule: a `postgres://` or `postgresql://` URL that names its host, port, user, password and database, one host, no IPv6 address in brackets. It may now carry a query string of exactly two parameters, both or neither: `sslmode=verify-full` and `sslrootcert=<absolute path>`. `DatabaseUrl::parse` refuses, each in a fixed sentence, and the binary names the variable:
  - any other parameter, sqlx's other spellings of these two included, such as `ssl-mode`;
  - a parameter named twice;
  - one of the two alone, or an empty query string;
  - a mode other than `verify-full`;
  - an `sslrootcert` that is not an absolute path.
- The query is read as sqlx reads it, `+` as a space. The driver parses the URL without its query, and the adapter sets the mode itself: `verify-full` with that root, or `disable` when the URL has no query string. So `PGSSLMODE` and `PGSSLROOTCERT` never decide. sqlx offers no way to clear `PGSSLCERT`, `PGSSLKEY`, `PGOPTIONS` or `PGAPPNAME`, which still reach its options; no environment of ours sets them.
- `DatabaseUrl::connect_options` is the one way to a connection's options, so every connection the adapter opens takes them: both pools, `migrate`, the local-database guard of `seed` and `reset`, and the connections of the jobs' locks.

### TLS to Valkey

- redis-rs takes `tokio-rustls-comp`, which brings rustls with the operating system's roots. `tls-rustls-insecure` and `tls-rustls-webpki-roots` stay off.
- `ValkeyUrl` accepts `rediss://` as well as `redis://`. A `rediss://` URL connects over TLS and verifies the server's certificate and name. It keeps ADR-0032's rule, a host, a port and no query string, an empty one included, and it adds one: no fragment, an empty one included, since redis-rs reads `#insecure` as a request to skip the check. It may carry a user and a password.
- `ValkeyUrl` has a `Debug` that prints `ValkeyUrl([redacted])`, never the URL or the driver's settings, in place of the absence of `Debug` that ADR-0032 recorded. The binary's `ValkeyUrlValue` still has none.

### The roots

- sqlx and redis-rs read the operating system's roots through rustls-native-certs. When `SSL_CERT_FILE` or `SSL_CERT_DIR` is set, the roots they name alone are read, in place of the system's store, on every platform. So the same two variables decide the roots of Postgres, of Valkey and of the providers' client (ADR-0035).
- For Postgres, sqlx adds the URL's `sslrootcert` to those roots rather than replacing them: a server passes when its certificate chains to either and names the URL's host, which `verify-full` checks.
- For Valkey, the system's roots are the whole set, so a managed Valkey's certificate must chain to a public authority.
- The runtime image's base, distroless `cc` for Debian 13, sets `SSL_CERT_FILE=/etc/ssl/certs/ca-certificates.crt` in its own configuration; the `Dockerfile` sets no variable in the runtime. So in the image, that bundle is the roots of all three clients. The image also carries the RDS certificate bundle, `infra/certs/rds-global-bundle.pem`, at `/etc/barras/rds-global-bundle.pem`, the root a deployed database URL names as its `sslrootcert` (ADR-0037).

### Plaintext

- The server, not the binary, refuses plaintext. A database URL without the two parameters, or a `redis://` URL, connects in plaintext in every `APP_ENV`, as the local services of `compose.yaml` need. A server that requires TLS refuses it: a Postgres whose `pg_hba.conf` takes a network connection over `hostssl` alone answers SQLSTATE 28000 before any password is asked, as `int_tls` shows; a Valkey that listens for TLS alone, as the testkit's does with its plaintext port off (`--port 0`), has no plaintext port to reach.
- Not chosen: refusing plaintext in the binary when `APP_ENV` is not `local`. A deployed server refuses it already, and the process tests that run with `APP_ENV=staging` against plain containers would need TLS for nothing (spec §3.6).

### The client's address

- `barras-api` reads `API_PROXY_HOPS`: how many proxies in front of the public port append the address they saw to `X-Forwarded-For`, a whole number from 0 to 8, in ASCII digits alone. Like every variable it is required, with no default (ADR-0016): `0` locally, `1` behind the load balancer.
- With `n` hops, the client's address is the `n`-th entry from the right of the one list that the request's `X-Forwarded-For` headers make, read in order, each split on commas. An entry counts when, trimmed of spaces, it is an IP address alone: no port, brackets or zone. A list shorter than `n`, or an `n`-th entry that is not an address, leaves the peer's address; so does `0`, which ignores the header. The entries are split as bytes, so one that is not UTF-8 spoils no other.
- Trusting the header is safe only behind the count given. A client can write entries on the left of the list, never those a trusted proxy appends after them. So the count must equal the proxies that append, and the public port must take no connection but theirs: a count too high, or a port reached past the proxies, lets a client choose its own address, and so its budget of upgrades; a count too low counts every client as the proxy. No code checks either; the deploy does (ADR-0037).
- The HTTP adapter puts the result where the peer's address was. The first layer of the public port's middleware replaces each request's `ConnectInfo<SocketAddr>` with the client's, at port 0 when it comes from the header, so no later layer or handler, the realtime door included, reads a proxy's address as the client's. The limit on upgrades counts it, as ADR-0033 says. The internal port has no such layer.
- The realtime adapter does not change: it reads `ConnectInfo<SocketAddr>` as before, and the two adapters share no type (plan, refinement 4).
- `HttpAppBuilder::proxy_hops` takes a `ProxyHops`, none unless called. `Dependencies` of `barras-api` carries `proxy_hops`, `ProxyHops::NONE` in `offline()`. `TestClient`'s `127.0.0.1:0` passes through the same layer as a socket's peer.

### Tests

- `barras-testkit` gains `TestAuthority`: a certificate authority made for one test with rcgen on `ring`, whose root it writes to a file, `root_path()`, in the folder it is given, the test target's `env!("CARGO_TARGET_TMPDIR")`, and removes when dropped. `server_certificate()` names `127.0.0.1` and `localhost`; `server_certificate_for(name)` names another host, which a client must refuse.
- `PostgresContainer::start_tls(&certificate)` starts the image of `compose.yaml` with TLS on and a `pg_hba.conf` that takes a network connection over `hostssl` alone, so that it refuses plaintext as a deployed server does. `verified_url(&authority)` is its URL with `sslmode=verify-full` and the authority's root.
- `ValkeyContainer::start_tls(&certificate)` starts the image and the command of `compose.yaml` listening for TLS alone, without client certificates. Its URL is `rediss://`, and `cli` speaks TLS.
- The Postgres adapter's `int_tls` connects the pools, `migrate` and a job's lock over verified TLS, and sees another authority, another host name and a plaintext URL refused.
- `barras-api`'s `e2e_tls` runs the binary with `SSL_CERT_FILE` set to the test authority's root, since a test cannot change its own environment without `unsafe` (plan, refinement 2), against a `rediss://` Valkey: readiness answers `ok`, and the gateway's subscription and limit work. Another authority or another name leaves readiness `degraded`, and nothing the binary prints names rustls or a certificate.
- `WebSocketClient::try_connect_with_headers` adds headers to the upgrade's request, as a proxy adds `X-Forwarded-For`.

### Images

- One `Dockerfile` with a target per binary, `api` and `ingest`, built with cargo-chef: the dependencies in a cached layer, then the workspace. The builder is the Rust image of `rust-toolchain.toml`'s version on Debian 13. It runs `cargo build --release --locked`, which builds the default members, the packages of `just build`, offline from `.sqlx/`.
- The runtime is distroless `cc` for Debian 13, as user `nonroot`, 65532, with the binary as its exec-form entry point and no shell. The base images and cargo-chef are pinned in the `Dockerfile`, the images by digest.
- `.dockerignore` lets in only what the build reads: the manifests, `rust-toolchain.toml`, `.cargo/`, `apps/`, `crates/`, `migrations/`, `.sqlx/` and `infra/certs/`. So `target/`, `.env`, `.git`, `seeds/` and the rest of `infra/` stay out, and no seed reaches an image (ADR-0030).
- CI's `image` job, on GitHub's arm64 runner, builds both targets with Buildx and pushes nothing. It reads GitHub's cache on every run and writes it only on a push to `develop`. The `api` image must pass `openapi --check` on the committed `openapi.json`; the `ingest` image, run with no environment, must exit non-zero naming `INGEST_DATABASE_URL`; both must run as `65532:65532`. It pulls through the same mirror step as the other jobs.

## Consequences

- The local database and Valkey stay plaintext, as `.env.example` says, and the tests that need no TLS keep plain containers.
- A binary whose URL lacks TLS still starts against a server that requires it: the refusal shows in readiness, not at start.
- `.env` cannot hold a database URL with TLS: its rule allows no `?` or `&` in a value, so `just dev` and the `db-*` recipes that connect reach a database in plaintext alone. A deployed binary takes its environment from its host, never from `.env`.
- A certificate refused reads as an outage, in a sentence of the existing sets: the `postgres` probe says `the connection failed: invalid data`, the pools' check that `int_tls` asserts, and the `valkey` probe `no answer within 1 second`, as `e2e_tls` asserts. Neither says which check failed, so the cause is read on the server's side.
- `SSL_CERT_FILE` or `SSL_CERT_DIR`, set on a host, replaces the system's roots for all three clients. The image relies on the one its base sets.
- `API_PROXY_HOPS` is one more required variable: a `.env` from before it stops `barras-api` at start, naming it.
- The limit on upgrades is as sound as the count and the network that `API_PROXY_HOPS` describes.
- The `image` job adds an arm64 build to every pull request. Nothing deploys its images yet.
- Of what ADR-0030 left to BAR-12, the TLS backend and the URL rule are settled here. sqlx still answers a server that asks for a cleartext password: over verified TLS it crosses encrypted, and the deployed server's SCRAM is ADR-0037's. Which HTTP versions `barras-api` answers does not change.
- ADR-0030, ADR-0032 and ADR-0033 keep their Decisions; each points here.
- Pointer: ADR-0052 takes the RDS certificate bundle out of the images, and `infra/certs/` with it. It keeps the rule that a deployed server refuses plaintext for every server reached over a network, and leaves out one on the private Compose network of the same host.
