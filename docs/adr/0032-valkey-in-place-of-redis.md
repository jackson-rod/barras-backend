# ADR-0032: Valkey 9 in place of Redis 8

Status: Accepted
Date: 2026-12-07

## Context

- The design (§6.1, §6.10), ADR-0004 and ADR-0011 put Redis 8 between the two binaries: the live ticks, the latest-quote cache, the replay buffer and the rate limits. Redis 8 comes under RSALv2, SSPLv1 or AGPLv3, and none of AWS ElastiCache, Google Memorystore, Aiven and DigitalOcean offers it as a managed service (BAR-5 spec §3.1).
- Valkey is the BSD-licensed fork of Redis 7.2. Those four offer it, and it has every command the realtime gateway needs: pub/sub, `XADD … MAXLEN ~`, `XRANGE` with an exclusive start, and RESP3.
- The owner decided on 2026-11-28, before the BAR-5 spec was written, that Valkey 9 replaces Redis 8, that the client is redis-rs, and that the Boost Software License 1.0 of its dependency `xxhash-rust` is allowed (spec §3.1, §3.2, **Decided**). fred, the other client weighed, passed the licences but had had no commit since February 2025. The owner approved the spec the same day; its **Calls** are accepted with it: every key under `barras:`, the local service on `127.0.0.1:6380` without persistence, and a container per test.
- The spikes found that redis-rs's connection manager gives up after six retries, 6 to 13 seconds, so that a subscription lost in a longer outage stays lost, and that a command waits for the reconnection, up to 9.5 seconds (BAR-5 plan, appendix A.1). The owner approved refinement 1, which answers both, on 2026-11-28.
- The rest are **Calls of the implementation**, made in the reviews and security audits of the adapter: retries without end on the connection for commands too, keepalive, the ping of the subscription, the bound on what waits for the fanout, errors that keep the server's error code alone, rate-limit keys typed and counted on Valkey's clock, the limits on an event's data, the resyncs on a lost tail and on an entry the adapter did not write, and the licence allowed for one crate rather than for all.

## Decision

### Valkey and its client

- Valkey 9 takes the place of Redis 8 wherever the design, ADR-0004 and ADR-0011 name it. Its image is `valkey/valkey:9.2.1-trixie`, pinned by digest: the project's own repository on Docker Hub, not a Docker Official Image.
- The client is redis-rs: `redis` 1.8.3 without default features, with `tokio-comp`, `connection-manager`, `streams` and `script`. It speaks RESP3, set in code rather than in the URL, so that the pushes of pub/sub, on which its resubscription rests, arrive on the connection.
- The adapter keeps the name `barras-adapter-redis`, the protocol's, so its folder and the bans stay. It is the one way to Valkey: `deny.toml` bans `redis` with the adapter as its only wrapper, and `fred`, a second client, outright. The testkit, which ADR-0024 listed beside it, takes no client: a test reads and changes a container's data with `valkey-cli` inside the container.
- `xxhash-rust`, which redis-rs requires, is under the Boost Software License 1.0, permissive and OSI-approved. `deny.toml` allows that licence for that crate alone, under `[[licenses.exceptions]]`, rather than on the allowlist the spec named: any other crate under it is still refused, and reviewed for itself.
- Every key and every channel is named under `barras:`, so that an instance can be shared (spec §7).

### The local service and the tests

- `compose.yaml` gains the service `valkey` beside `postgres`, on `127.0.0.1:6380`, one above the default port so that it never clashes with a native server. It runs `valkey-server --save "" --appendonly no`: without arguments the image saves a snapshot to disk, and nothing Valkey holds here needs to outlive it, since producers write the quotes again and a client whose events were lost is told to refetch. The image is named once, on that service's `image:` line, and the command on one `command:` line, a list of strings in double quotes.
- `just db-up` starts both services and waits until both accept connections; `just db-down` stops both.
- `barras-testkit` starts a Valkey container per test, as it starts ADR-0030's Postgres container, from the image and the command of that service, read from `compose.yaml`: its port on `127.0.0.1` alone, ready once Valkey prints `Ready to accept connections tcp`, with the label `barras-test=1` (`ValkeyContainer::start()`). `start_restartable()` publishes it at a port the testkit picks, since Docker gives a container a new one each time it starts again, so that `stop` and `start_again` keep it; `start_with_arguments` adds arguments to the command; `pause` and `unpause` freeze it with its connections open; `cli` runs `valkey-cli` inside it.
- CI's `test` job pulls the image through the registry mirror in a step of its own, bounded to 5 minutes, as it pulls Postgres's.

### The client

- `ValkeyUrl` is a `redis://` URL that names its host and its port and has no query string, through which the driver would take settings the client sets itself, the protocol among them. `rediss://`, with TLS, waits for BAR-12. Each problem is a fixed sentence that never quotes the URL, and the type has no `Debug`, since a URL may hold a password.
- `Valkey::new` builds the client from a `ValkeyUrl` without connecting, so that `barras-api` serves while Valkey is down: its connection for commands opens on the first command. The node's subscription has a connection of its own (`Valkey::fanout`), which opens when it is first read.

### Recovery (plan, refinement 1)

- Each connection, the commands' and the subscription's, retries without end, at most a second apart, whatever made it fail: a delay of at most 500 milliseconds, to which redis-rs adds up to as much again of jitter. With redis-rs's six retries, a failure that is not one of input and output, such as a refused password, stayed on the connection for commands for good, even once the server accepted the password.
- Every command gives up after one second, waiting for a connection included (`ValkeyError::NoAnswerInTime`): redis-rs would make it wait for the reconnection. The connection timeout and the response timeout are one second too, written out so that an upgrade cannot change them unseen.
- Every connection keeps its socket alive: the operating system probes it after 10 seconds of silence, then every 5 seconds, and gives it up after 3 unanswered probes; on Linux, `TCP_USER_TIMEOUT` ends it when data the server has not acknowledged has waited 25 seconds. A connection that died without a FIN or a RST then ends within about 25 seconds, and reconnects, rather than waiting for an answer that never comes.
- The subscription pings its connection every 5 seconds while it is up, within the command's limit: a subscriber only listens, so an unanswered `PING` is what shows a connection that died without a word, which the fanout then makes again. When redis-rs has not subscribed again within 5 seconds of a drop, the fanout sends the subscription itself, since redis-rs ignores a failure of its own resubscription (plan, appendix A.1).

### What the adapter holds

- `EventLog`: each user's events in a capped stream, `barras:rt:user:{id}`, which keeps about the last 1,000 (`XADD … MAXLEN ~ 1000`) and expires a day after its last event (spec §6.6). One Lua script appends an event, refreshes the expiry and publishes `<user id> <event id>` on `barras:rt:user`, since `MULTI` cannot hand the id `XADD` makes to `PUBLISH`. An event's data is at most 8 KiB as JSON and nests at most 32 levels deep, since serde_json reads no deeper than 128 levels and an entry it cannot read is never replayed. Its type is none of the gateway's own (`RESERVED_TYPES`: `ready`, `error`, `resync`, `tick`, `trend`), refused as `AppendError::ReservedType`. An append that answers `NoAnswerInTime` may have landed, and a retry then appends the event twice, which only makes the app refetch twice.
- A replay reads `XINFO STREAM` and the entries in one Lua script, so that nothing changes between them. It starts after an id, at an id, or at the first entry, and answers the events, oldest first and at most as many as asked for, with the stream's last id, which is the connection's baseline from then on (`EventLog::last_id` gives it at a join, without a replay). Or it answers `Resync`, with that id and a reason: the start is older than what the stream keeps, or newer than its last id; it belongs to a stream that expired, or that Valkey lost, before this one began; the user has no stream; the start lies within the stream's range but is not one of its entries, lost with the entries after it, as a failover that loses a tail loses them (`NotInTheStream`); or an entry after it was not written by this adapter (`UnreadableEvent`). No field names the last entry trimmed, so a client whose last id is exactly that one refetches, needlessly (plan, appendix A.2).
- `Fanout`: the node's one subscription, to `barras:rt:ticks`, `barras:rt:trends` and `barras:rt:user`, with redis-rs's automatic resubscription. It yields each message once; `Subscribed` when the subscription is up, the first time and after each drop; and `Dropped` when a subscription that was up drops. At most 4,096 messages wait for it in memory: past that it loses the oldest and says `Subscribed`, so that every connection is replayed. A message it cannot read is skipped with a warning that names its channel, never its payload. Producers publish ticks and trends through `Valkey::publish_tick` and `Valkey::publish_trend`.
- `LatestValues`: each instrument's latest quote, kept as the tick that brought it, its time included, at `barras:rt:quote:{symbol}`, for a time to live (`set_quote`); `quotes` reads many in one `MGET`, as a subscription to 50 instruments needs. The markets ticket writes them.
- `RateLimiter`: a limit over fixed windows, each counted by one Lua script in one key, `barras:rl:{scope}:{key}:{window}`, which expires one window after its first request. The window comes from Valkey's `TIME`, so that every node counts the same windows on one clock. That is right for one Valkey, which is all the adapter talks to: a cluster refuses a script that touches a key it was not given. A scope is 1 to 32 lower-case letters and underscores, so that no scope meets another's keys through a `:`. A key is typed: `RateKey::peer` counts an IPv4 address whole, an IPv6 one by its /64, the block one subscriber is given, and an IPv4 address written as IPv6 as itself.
- `Valkey::check`, the readiness check, is one `PING` within the command's limit.

### Errors

- `ValkeyError` is a sentence of a fixed set that quotes no value, with what lay behind it as its source, `Cause`, in the adapter's own words. It keeps the server's error code when the server gave one, such as `WRONGPASS` or `NOPERM` (`Cause::code()`: one word of 1 to 32 upper-case letters), and never the driver's or the server's text, which can quote a command's arguments, a password among them.
- The readiness check's error, `ValkeyUnavailable`, is one sentence of a fixed set (ADR-0031): `no answer within 1 second`; `the connection was refused`; `the connection failed`; `the server refused it with <code>`, or `the server refused it` when the server gave no code; `the server answered outside the protocol`; and `the client failed`. A Valkey that cannot be reached, or that refuses the password, gives the first: the client goes on retrying until the command's second has passed.

## Consequences

- Cost: a second local service, and Valkey containers in the `int_` and `e2e_` tests as well as Postgres ones; a container is ready about 0.1 second after it starts (plan, appendix A.7).
- A Valkey restart, or an outage of any length, costs the subscription a reconnect, not its channels. What was published meanwhile never reached the node, which `Subscribed` tells the gateway, and the gateway replays (ADR-0033). After a restart Valkey is empty: the streams and the quotes start again, and a client that resumes is told to refetch.
- A command fails after a second while Valkey is away, so its caller retries or reports it; an append that failed so may have landed.
- The rate limiter's script reads Valkey's clock and builds its key itself, which a Valkey cluster refuses: a cluster takes another design, through a new ADR.
- No credential, and no text of the server's, reaches a log or a probe through the adapter.
- The design's §6.1, §6.10 and §6.14 say Valkey, pointing here. ADR-0004, ADR-0011, ADR-0024 and ADR-0030 keep their Decisions; each points here.
- Left to BAR-12: TLS and authentication to a managed Valkey. Left to BAR-6: `INGEST_VALKEY_URL`, when the ingest feeds publish (spec §5).
- Pointer: ADR-0036 settles TLS to Valkey, as BAR-12 built it. redis-rs takes `tokio-rustls-comp`; `ValkeyUrl` accepts `rediss://`, which verifies the server against the system's roots, and may carry a user and a password; it refuses a fragment, through which redis-rs would skip the check; and its `Debug` prints `ValkeyUrl([redacted])` (ADR-0036).
- Pointer: since BAR-121 CI's tests run in the jobs `test-parts`, which pull the images through the mirror as the `test` job did; `test` joins their reports ([spec](../specs/BAR-121-split-ci-tests.md)).
