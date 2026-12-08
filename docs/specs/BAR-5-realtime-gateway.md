# BAR-5: Valkey and the realtime gateway

Date: 2026-11-28. Status: approved by the owner on 2026-11-28.

Ticket: BAR-5 (F-05), <https://trello.com/c/saGazlJg>. Depends on BAR-3; builds on BAR-4, whose testkit containers, `compose.yaml`, `Secret` and shared readiness it reuses, so its code starts once BAR-4 is merged into `develop`. Design: [foundation design](2026-11-15-barras-foundation-design.md) §6.1, §6.10, §6.12; [ADR-0011](../adr/0011-realtime-gateway.md), ADR-0009, ADR-0010, ADR-0014, ADR-0028, ADR-0029.

**Decided** marks what the owner said. **Call** marks a decision of this spec that the owner has not confirmed one by one; approving the spec accepts them.

## 1. Intent

The app learns that something changed, on the user's data or in the markets, without polling. One websocket endpoint carries it, Valkey fans it out across nodes and keeps what a reconnecting client missed. This ticket builds that pipe once, before the first producer exists: the market feeds, the ingest jobs and the modules publish into it later.

After this ticket:

- A producer appends an event through the Valkey adapter; every client connected to that channel, on any node, receives it; a client that reconnects with its `lastEventId` gets what it missed, or is told to refetch.
- Ticks reach a connection coalesced to one per second per instrument, and a slow connection loses old ticks without slowing the others.
- The first frame authenticates through a kernel port; until BAR-15 the binary refuses every token.
- The event names and payloads are in `openapi.json`.
- One node holds 10,000 connections in a load smoke.

## 2. Scope

In scope:

1. `barras-adapter-redis` (it talks to Valkey; the crate keeps its name, section 3.1): connections, pub/sub, capped streams for replay, a latest-value cache, a rate limiter, a readiness check.
2. `barras-adapter-realtime`: the websocket gateway: the handshake, channels, the envelope, coalescing, backpressure, replay, pings, limits, the close on shutdown, and the schemas of its events.
3. `barras-kernel`: the `AccessTokenVerifier` port and `Principal`, with a fake behind `testing`.
4. `barras-adapter-http`: a door for the upgrade route, the event schemas and `x-realtime` in the document, and the 429 answer (`RATE_LIMITED`, `Retry-After`).
5. `barras-api`: the Valkey setting, the wiring, a verifier that refuses every token, the `valkey` probe, the gateway's close on shutdown.
6. `barras-testkit`: a Valkey container per test and a websocket client for the tests.
7. `compose.yaml`: a `valkey` service; the load smoke (`just load-smoke` and a nightly workflow).
8. Checks: BSL-1.0 in the licence allowlist; bans for the websocket crates; the workspace-hack.
9. The notes carried to this card from BAR-2 and BAR-3 (section 12).
10. Docs: the ADRs of section 13, `CLAUDE.md`, `README.md`, the design's pointers.

Not in this ticket:

- Verifying tokens: identity (BAR-15) and authorisation (BAR-17) wire the real verifier into this port.
- Producers: ticks from the ingest feeds (BAR-6 and the markets ticket), user events from each module, trend scores (markets). This ticket's tests publish through the adapter.
- Rate limits on HTTP routes: the limiter is built here and used on the upgrade; the sign-in routes (BAR-15) use it next.
- TLS and authentication to a managed Valkey, and the client address behind a proxy (BAR-12).
- AsyncAPI.

## 3. Decisions taken with the owner

The owner answered these four questions on 2026-11-28, before this spec was written.

### 3.1 Valkey 9 replaces Redis 8 (**Decided**)

Valkey is the BSD-licensed fork of Redis 7.2, with the commands this ticket needs (pub/sub, `XADD MAXLEN ~`, `XRANGE` with an exclusive start, RESP3). AWS ElastiCache, Google Memorystore, Aiven and DigitalOcean offer it as a managed service; none of them offers Redis 8, whose licences are RSALv2, SSPLv1 or AGPLv3. The design, ADR-0011 and `CLAUDE.md` say "Redis 8": an ADR records the change and they get pointers. The image is `valkey/valkey:9.2.1-trixie`, pinned by digest; it is the project's own Docker Hub repository, not a Docker Official Image. The adapter crate keeps the name `barras-adapter-redis` (the protocol's name), so the bans and folders stay.

### 3.2 The client is redis-rs, and BSL-1.0 joins the allowlist (**Decided**)

redis-rs (`redis` 1.8.x, BSD-3-Clause, active) has a connection manager that reconnects, RESP3 pub/sub with automatic resubscription, streams and Lua scripts. Its required dependency `xxhash-rust` is under the Boost Software License 1.0, which is permissive and OSI-approved; it joins `deny.toml`'s allowlist with its reason. fred passed the licences as they are but has had no commit since February 2025.

### 3.3 Every token is refused until BAR-15 (**Decided**)

The gateway asks a kernel port, `AccessTokenVerifier`, who the token belongs to. The binary wires `RefuseEveryToken` until identity lands; the tests inject a fake through `barras-api`'s `Dependencies`. No development verifier ever reaches the binary, so the gateway is shut in every environment until BAR-15.

### 3.4 The load smoke runs nightly and by hand (**Decided**)

`just load-smoke` runs it on a developer machine, and a scheduled workflow runs it every night on CI. It is not in `just verify` nor in the pull request's CI.

## 4. Crates and layers

The dependency table of ADR-0024 holds: `redis` is allowed only in `barras-adapter-redis` and `barras-testkit`, `axum` in the HTTP and realtime adapters. Adapters do not depend on each other, so the realtime adapter declares the ports it needs and `barras-api` bridges them to the Valkey adapter.

### 4.1 `barras-kernel`

- `AccessTokenVerifier`: `fn verify(&self, token: &str, now: OffsetDateTime) -> Result<Principal, AuthError>`, synchronous, since checking a signed token touches no network. It sits beside `Clock` (**Call**): the HTTP guard of BAR-17 needs the same port.
- `Principal`: the user's id, role, entitlements and the token's expiry. `AuthError`: `Invalid` or `Expired`, each with its stable code (`UNAUTHENTICATED`, `TOKEN_EXPIRED`).
- `RefuseEveryToken`, the verifier the binary wires until BAR-15; and, behind `testing`, `FixedTokens`, a fake that maps given tokens to principals.

### 4.2 `barras-adapter-redis`

- A client built from one URL: a connection manager for commands, and a second one for pub/sub, with RESP3 and automatic resubscription, so a Valkey restart costs a reconnect, not the subscriptions.
- `EventLog`: `append(channel, event)` adds the event to the channel's capped stream and publishes its id in one Lua script, since `MULTI` cannot pass the generated id; `replay(channel, after)` answers the events after an id, or `Resync` when that id is older than the stream (section 6.6).
- `Fanout`: one subscription per node to the event channels (section 7), yielding each message once to the gateway.
- `LatestValues`: the latest value of a key, such as an instrument's last quote, with a time to live.
- `RateLimiter`: a fixed window counted in one Lua script (`INCR` and `PEXPIRE`), answering `Allowed` or `Limited { retry_after }`.
- A readiness check, `PING`, whose error is a fixed sentence, as BAR-4's are.
- The crate doc names pub/sub, cache and rate limiter, as design §6.2 does (the BAR-2 note).

### 4.3 `barras-adapter-realtime`

- The gateway: an axum router with one route, `GET /api/v1/realtime`, upgraded to a websocket (axum's `ws` feature, `default-features = false`, never `json`, `query` or `form`).
- The ports it declares, which `barras-api` bridges: `EventFeed` (the node's subscription), `EventHistory` (replay), `Quotes` (latest values), `ConnectLimiter`, and the kernel's `AccessTokenVerifier`.
- The protocol of section 6, the schemas of its frames for the document (section 8), its metrics (open connections, events sent by type, ticks dropped, closes by code), and the close on shutdown (section 6.9).

### 4.4 `barras-adapter-http`

- A door for one upgrade route (**Call**): `HttpAppBuilder::upgrade_route(path, router)` serves a router that the realtime adapter builds, at `/api/v1/realtime`, with the middleware of every route. It is not an OpenAPI operation, since the document cannot describe a 101; the `x-realtime` extension documents it (section 8). `TestClient`'s route guard knows it, and an ADR records the door, as the BAR-3 note asks.
- The event schemas join `components`, and `x-realtime` the root of the document, through a builder method; `metadata_problems` checks that `x-realtime` names only schemas the document holds.
- A bare 429 becomes the envelope `RATE_LIMITED`, keeping `Retry-After` (the BAR-3 note). It is the upgrade route's code, listed in `x-realtime`, not a common one.

### 4.5 `barras-api`

- The setting of section 5; the Valkey client built lazily, as the pools are; the gateway wired with its bridges and `RefuseEveryToken`.
- The probe `valkey`, `Optional` (**Call**): without Valkey the HTTP API still answers, so readiness says `degraded`, and the gateway refuses new connections with a close that says so.
- On SIGTERM the gateway closes its sockets alongside the HTTP drain, within its 10 seconds (section 6.9).

### 4.6 `barras-testkit`

- A Valkey container per test, from the `valkey` service of `compose.yaml`, as BAR-4's Postgres container is: loopback only, a label, `watchdog`, no persistence.
- A websocket client for the `e2e_` tests and the load smoke (tokio-tungstenite, which joins the bans with `axum`, the realtime adapter and the testkit as its only wrappers).

## 5. Configuration

| Variable | What it holds | In `.env.example` |
| --- | --- | --- |
| `API_VALKEY_URL` | Valkey: a `redis://` URL with host and port; a `Secret`, since a deployed one may carry a password | `redis://127.0.0.1:6380` |

- The URL names its host and port and carries no query parameter, as BAR-4's database URLs; `rediss://` (TLS) is refused until BAR-12 adds it.
- `barras-ingest` gets its own `INGEST_VALKEY_URL` in BAR-6, when its feeds publish.

## 6. The protocol

### 6.1 The endpoint

`GET /api/v1/realtime`, upgraded over HTTP/1.1. Before the upgrade it answers the API's envelopes: 429 `RATE_LIMITED` with `Retry-After` when the peer address opened too many connections in a minute (**Call**: 30), the router's 405, and `MALFORMED_REQUEST` for a request that is not an upgrade. The 5-second request limit of ADR-0031 runs to the 101 and never cuts a socket.

### 6.2 The handshake

- The client's first frame, within 5 seconds (**Call**), is `{"type":"auth","token":"…","lastEventId":"…"}`, the last field optional. The token is never logged, echoed or kept after it is verified.
- Verified, the gateway answers `{"type":"ready","data":{"expiresAt":…}}`, joins the connection to `user:{id}`, and replays from `lastEventId` (section 6.6).
- Refused, or no frame in time: an `error` event with `UNAUTHENTICATED`, then close 4401 (**Call**: application close codes are 4000 to 4999; section 8 lists them).

### 6.3 Staying authenticated

Access tokens live 15 minutes (ADR-0009). The client sends `{"type":"auth","token":…}` again before the expiry (**Call**: in-band, so the socket stays up, as ADR-0010's "plan changed, refresh your token" event needs). A token of another user is refused. At the expiry without a fresh token: `error` `TOKEN_EXPIRED`, close 4401.

### 6.4 Channels

- `user:{id}`: joined for the authenticated user; never by asking for another id.
- `market:{symbol}` and `trends`: `{"type":"subscribe","channels":[…]}` and `unsubscribe`. At most 50 market channels per connection (**Call**); a symbol the gateway does not know is refused in an `error` event, without a close.
- Every frame the server sends is the envelope `{ id, type, ts, data }` (ADR-0011): `ts` in RFC 3339 UTC, `id` a string.

### 6.5 Ticks and trends

- One subscription per node to the ticks (ADR-0011), fanned out in memory: one latest-value slot per instrument (`watch`), and per connection a send at most once a second per instrument, the newest value. A slow connection only skips ticks.
- On subscribing, the client first gets the current quote: from the node's slot, or from `Quotes` when the node has none yet.
- Ticks and trends are not replayed: their ids carry no history, and the next value supersedes the last.

### 6.6 User events and replay

- Each user's events go to a capped stream, `barras:rt:user:{id}`, about the last 1,000 kept (**Call**), expiring a day after its last event; the stream id is the envelope's `id`.
- Per connection, user events wait in a bounded queue (**Call**: 256). A connection that lets it fill is closed with 4008 and resumes with its `lastEventId`; it never slows the node.
- On a reconnect with `lastEventId`, the gateway subscribes first, then replays what came after that id, then drops duplicates by id. An id older than the stream, newer than its last, or for a stream that no longer exists answers `{"type":"resync"}`: the app refetches what it shows, which a lost event only delays (ADR-0011).
- When the node's own subscription drops and comes back, each connection is replayed from the last id it was sent.

### 6.7 Keeping sockets honest

The gateway pings every 25 seconds and closes a connection silent for 60 (**Call**). A frame over 16 KiB closes it with 1009; the read buffer is 4 KiB, so 10,000 connections cost tens of megabytes, not the 1.25 GiB of tungstenite's defaults.

### 6.8 Errors

A client frame the gateway cannot read is answered with an `error` event (`MALFORMED_FRAME`) and no close; three in a row close with 1008 (**Call**). An error event's text never quotes the frame.

### 6.9 Shutdown

hyper hands a connection over at the upgrade, so axum's drain does not wait for websockets: without its own close a socket would be cut, and the client would see 1006. On SIGTERM the gateway sends `Close(1001)` to every socket and gives them a moment to go, within the 10-second drain (ADR-0029). Clients reconnect with backoff and jitter, which the app's realtime client (F-08) applies, so a deploy does not storm one node.

## 7. Valkey

- Every key is prefixed `barras:` (**Call**), so an instance can be shared.
- Pub/sub channels: `barras:rt:ticks`, `barras:rt:trends`, and `barras:rt:user`, which carries a user id and an event id; each node subscribes to the three once.
- Streams: `barras:rt:user:{id}` (section 6.6). The latest quotes: `barras:rt:quote:{symbol}`, written by the markets ticket; this ticket reads them. The rate limiter: `barras:rl:{scope}:{key}:{window}`.

## 8. OpenAPI

- Each event's schema (`RealtimeEvent`, a `oneOf` keyed on `type`) and each client frame's (`ClientFrame`) join `components`, so the app's generated types cover them (ADR-0002, ADR-0028).
- The root extension `x-realtime` holds the path, the channels with the events each carries, the client frames, the close codes (1001, 1008, 1009, 4008, 4401) and the upgrade's error codes. `metadata_problems` fails a name in it that the document lacks.
- `openapi.json` changes with it; `just openapi-check` keeps it in step.

## 9. Tests

- **Unit:** the frames read and written; the handshake's deadline; re-authentication; coalescing under tokio's paused clock; the queue that fills and closes; replay's three resync cases; `x-realtime`'s check; the 429 envelope.
- **`int_`, the Valkey adapter:** pub/sub surviving a container restart with its subscriptions; append, replay and resync; the cache; the limiter's windows; the readiness check.
- **`e2e_`, `barras-api` on a real socket**, with a fake verifier injected:
  - the card's test: an event published through the adapter reaches the client; the client disconnects, more events are published, and it reconnects with its `lastEventId` and receives them;
  - a stale `lastEventId` gets `resync`;
  - ticks coalesced to one a second;
  - the binary as wired refuses every token with close 4401;
  - SIGTERM closes every socket with 1001 inside the drain;
  - the upgrade storm answered 429 with the envelope.
- **The load smoke:** a Rust client opens 10,000 connections against `barras-api` with Valkey, ramps them up, holds them, checks a published event reaches a sample, and records the node's resident memory. It raises its own open-files limit and the step's.

## 10. Commands and CI

- `compose.yaml` gains the `valkey` service, on `127.0.0.1:6380`, with no persistence (**Call**). `just db-up` and `just db-down` start and stop both services.
- `just load-smoke`.
- CI pulls the Valkey image through the registry mirror for the `int_` and `e2e_` tests. A new workflow runs the load smoke on a schedule every night and on demand, with `contents: read`.
- `.env.example` gains `API_VALKEY_URL`.

## 11. Done when

| Card item | Met by |
| --- | --- |
| An integration test publishes an event, a client receives it, and replays after a reconnect | The `e2e_` test of section 9, on a real socket against a Valkey container |
| A load smoke holds 10,000 connections on one node | `just load-smoke` on the owner's machine, recorded in the plan, and the nightly workflow's first run |

Plus the definition of done of `CLAUDE.md`.

## 12. Carried over from BAR-2 and BAR-3

| Note on the card | Where |
| --- | --- |
| axum without default features in the realtime adapter (BAR-3) | Section 4.3 |
| The rate limiter's 429 with its own code and `Retry-After` (BAR-3) | Sections 4.2, 4.4, 6.1 |
| How the upgrade route enters the app, past `ApiRouter` (BAR-3) | Section 4.4: a door of its own, with an ADR |
| Events in `openapi.json` through the composition root (BAR-3) | Section 8 |
| Websockets need their own close on shutdown (BAR-3) | Section 6.9 |
| The redis adapter's crate doc (BAR-2) | Section 4.2 |

## 13. Decisions to record

| ADR | Content |
| --- | --- |
| ADR-0032 (new) | Valkey 9 in place of Redis 8; redis-rs; BSL-1.0 allowed (sections 3.1, 3.2) |
| ADR-0033 (new) | The realtime gateway: the door for the upgrade route, the handshake and in-band re-authentication, channels and limits, coalescing and backpressure, replay and resync, close codes, the close on shutdown, the rate limit on the upgrade, events and `x-realtime` in `openapi.json`, the token verifier refusing everything until BAR-15 |

ADR-0011, ADR-0024, ADR-0028 and ADR-0029 keep their Decisions; each Consequence that no longer holds gets a pointer. The design's §6.1 and §6.10 and `CLAUDE.md` say Valkey.

## 14. Left to the plan

- The exact versions, features and digests, starting from what the research found on 2026-11-28: `redis` 1.8.3 (MSRV 1.88) with `tokio-comp`, `connection-manager`, `streams` and `script`; axum's `ws` (tokio-tungstenite 0.29); `tokio-util` for the task tracker; `valkey/valkey:9.2.1-trixie@sha256:169567d6288e5f08aa141847c0c3e0864a32e727682ca6f052a20567c7103ef8`; jsonwebtoken 12 for BAR-15, not here.
- What spikes prove first: RESP3 pub/sub that resubscribes after a Valkey restart; the Lua script that appends and publishes; the upgrade through the HTTP stack (the safety net, the compression layer's 406 on a refused encoding, the request limit); closing sockets on shutdown with a task tracker; the read-buffer and message limits; the event schemas through utoipa; 10,000 connections on this machine and on a GitHub runner.
- The licences, bans and workspace-hack the new crates need.

## 15. Risks

1. 10,000 connections on a CI runner depend on its open-files limit and memory, which GitHub does not document; the nightly job prints both, and the plan measures them first.
2. The Valkey image is the project's own Docker Hub repository, not an Official Image. It is pinned by digest, and the mirror serves the same digest.
3. A deploy closes every socket at once; without the app's backoff and jitter, the clients come back together.
4. Replay is correct only if the gateway subscribes before it replays, and replays again after its own subscription drops; the tests cover both.
5. Until BAR-15, the gateway refuses everyone in every environment: nothing in the app can use it yet, by design.
