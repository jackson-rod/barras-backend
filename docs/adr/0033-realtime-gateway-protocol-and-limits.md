# ADR-0033: The realtime gateway's protocol, limits and wiring

Status: Accepted
Date: 2026-12-07

## Context

- ADR-0011 set the gateway's shape: one websocket endpoint in `barras-api` whose first frame authenticates, the channels `user:{id}`, `market:{symbol}` and `trends`, the envelope `{ id, type, ts, data }`, resuming with `lastEventId`, ticks coalesced to one a second, and a slow connection that never blocks the others. BAR-5 builds it once, before any producer exists, on the Valkey of ADR-0032 (BAR-5 spec §1).
- The owner decided on 2026-11-28 that the gateway refuses every token until BAR-15 wires real verification, and that the load smoke of 10,000 connections runs every night and by hand, never in a pull request (spec §3.3, §3.4, **Decided**). The owner approved the spec the same day; its **Calls** are accepted with it: the token port beside `Clock`, a door of its own for the upgrade route, the 5 seconds of the handshake, re-authentication in band, the application's close codes from 4000, 50 market channels a connection, a queue of 256 user events, a ping every 25 seconds and a close after 60 silent ones, three unreadable frames in a row, 30 upgrades a minute per address, and the `valkey` probe optional.
- The spikes contradicted the spec once here: when `Accept-Encoding` refuses every encoding, tower-http's compression layer turns the 101 into a 406, which still upgrades (plan, appendix A.3). The owner approved refinement 2, which answers it, on 2026-11-28, with refinement 1, whose replay after a resubscription is the gateway's part (ADR-0032).
- The spec named no close for a node without Valkey ("a close that says so", spec §4.5), nor for a silent connection (spec §6.7). Refinements 3 and 4 name them: **Calls of the implementation**.
- So is the rest below that the spec does not name, made in the reviews and security audits of the door, the gateway and its wiring (plan, Tasks 2, 4 and 5) and of the whole branch (plan, Task 8): one builder call that serves and documents the door, the peer's address on every request, `ready` once the connection has joined and read where it starts, a budget of messages and a cap of connections per user, a ceiling of websockets per node, bounds on writing, the history read by one hub per user, in pages, with backoff, the newer of two current quotes, a limit on the node while Valkey's cannot be asked, the bounded shutdown, the reserved event types, the composition root's choices, and the load smoke as an example of `barras-api`.

## Decision

### The door

- The realtime adapter builds the gateway's route, `GET /api/v1/realtime`, with its state. `barras-api` hands it to the HTTP adapter with `HttpAppBuilder::realtime(route, schemas, description)`, which serves it and documents it in one call, so that neither comes without the other: the spec's `upgrade_route` became this method in the reviews of the door (plan, Task 2).
- The route is served at the description's path, before the middleware wraps the router, so that every layer applies to it, and as the GET service of that path, so that GET and HEAD alone reach it; any other method gets the router's 405. It is no operation of the document, since none can describe a 101: the schemas of the gateway's frames join `components.schemas`, and the description the document's root, as `x-realtime`.
- `build` refuses a second gateway; a path outside `/api/v1`, with a parameter or a wildcard, or of a documented route; a schema whose name the document holds with another shape, which the map would replace silently; and a `$ref` in a given schema to a schema the document lacks. `metadata_problems` fails a name in `x-realtime` that `components.schemas` lacks, and a common code among its `errorCodes`.
- A request that carries an `Upgrade` header loses `Accept-Encoding` right outside the compression layer, the one layer that reads it (refinement 2). An upgrade's 101 has no body to encode, and tower-http 0.7.1 would turn it into a 406 after the handler ran, while hyper hands the connection over all the same. The test is hyper's own, any `Upgrade` header: a test on the websocket headers left requests that still upgraded behind a 406.
- The server hands every request its peer's address, `ConnectInfo<SocketAddr>`, by which the limit on upgrades counts; `TestClient` hands it `127.0.0.1:0`. `TestClient` lets the door through by GET and HEAD alone, and fails an error envelope of the door whose code neither `x-realtime`'s `errorCodes` nor `x-common-error-codes` lists, or that is a common code at another status than its own. In process no connection can upgrade, so axum answers 426, which the safety net makes `MALFORMED_REQUEST` at 426 and the guard fails: an upgrade is tested on a real socket.
- The 5 seconds of ADR-0031 run to the 101, and never cut the socket.

### The upgrade

- The handler asks the limiter, by the peer's address, whether it may open another socket: scope `connect`, 30 in each window of a minute (spec §6.1). An IPv4 address that a dual-stack listener hands over as IPv6 (`::ffff:a.b.c.d`) counts as itself. Over the limit, a bare 429 with `Retry-After` in whole seconds, rounded up, which the HTTP adapter's safety net makes the envelope `RATE_LIMITED`, keeping the header. `RATE_LIMITED` is the upgrade's own code, listed in `x-realtime`, not a common one.
- While the limiter cannot be asked, as when Valkey is down, the count goes on, on the node alone, so that a peer cannot make it open sockets without end: 30 a minute per address, an IPv6 one by its /64, in a window that keeps at most 10,000 addresses, a new one past them refused until the next window. Over it, 429 as well; within it, the upgrade, and a close with 1013 at once.
- A node holds at most 12,000 websockets at once, each from before its upgrade to its session's end: more than the 10,000 one node must hold (spec §1), which the load smoke opens. The limit on upgrades counts each address alone, so without the ceiling a botnet, or the addresses of one IPv6 /48, could hold hundreds of thousands of sockets nobody authenticated, each for up to the 7 seconds of a handshake and its close, and starve the node. Past it, the node takes the upgrade and closes the socket with 1013 at once, as below; such a socket holds no place.
- A node whose subscription is not up, before the feed's first `Subscribed`, from a `Dropped` to the next `Subscribed`, and once the feed has ended, takes the upgrade and closes the socket with 1013 at once (refinement 3): it could neither replay nor fan out to it. That close waits for no answer, since a peer may open such sockets again and again. The sockets already open stay, and are replayed once the subscription is back; the feed's end closes them with 1013 too.
- Every check that can refuse the upgrade runs before `on_upgrade`, which comes last: an answer given after it would leave an upgrade pending, which hyper still completes. The session's place in the shutdown's tracker is taken before the limiter is asked, which can take a second, so that the shutdown waits for the session from its start.

### The handshake and re-authentication

- The client's first frame, within 5 seconds, is `{"type":"auth","token":…,"lastEventId":…}`, the last member optional. The token is verified against the clock through the kernel's `AccessTokenVerifier`, synchronous since checking a signed token reads no network, and is never logged, echoed or kept: its type shows none of it, and nothing of a frame outlives its reading.
- Accepted, the connection joins its user's events before anything is read for it, then is answered `ready`, with the token's `expiresAt`: at once when it resumes with a `lastEventId`, since its replay holds every event after that id; otherwise once its baseline, the history's last id, is read, so that an app that refetches on `ready` gets each event from its refetch or from the socket. Its frames wait meanwhile. A baseline still unread at the handshake's deadline closes the socket with 1013.
- A first frame that is not a readable `auth` frame, a refused token, or no frame within the 5 seconds gets `error` `UNAUTHENTICATED`, then close 4401. The rule of three unreadable frames applies after the handshake alone.
- A later `auth` frame of the same user moves the expiry, and is answered `ready` with the new `expiresAt`: the socket stays up across a refresh, as ADR-0010's "plan changed, refresh your token" event needs (spec §6.3). Any other is answered `UNAUTHENTICATED`, and the connection stays as it was. At the expiry without a fresh token: `error` `TOKEN_EXPIRED`, then 4401.
- The binary wires `RefuseEveryToken`, the kernel's verifier that refuses every token, the empty one included, until BAR-15 wires real verification (spec §3.3, **Decided**): until then the gateway refuses everyone, in every environment. The tests hand in `FixedTokens`, behind the kernel's `testing` feature, which only dev-dependencies turn on, so no verifier for development reaches the binary.

### Frames

- Every frame the gateway sends is the envelope of ADR-0011. `ts` is RFC 3339 in UTC, with exactly three digits of the second, cut rather than rounded, so that every time has one length.
- The gateway's own events, `ready`, `error`, `resync`, `tick` and `trend`, carry a UUID v7 as their id. A user's event carries the id its history gave it, `<milliseconds>-<sequence>`, the one kind of id a client can resume from.
- `error`'s data is `{ code }` alone, and never quotes a frame: `UNAUTHENTICATED`, `TOKEN_EXPIRED`, `MALFORMED_FRAME`, `UNKNOWN_CHANNEL` or `TOO_MANY_CHANNELS`. `tick`'s data is `{ symbol, quote }`, the quote as its producer wrote it; `trend`'s is the producer's value as given; `resync`'s is empty. A user's event passes its producer's type, time and data through.
- A user's event never takes a type the gateway sends itself, since the app tells the events on a socket apart by their type alone. The Valkey adapter refuses to append one (`RESERVED_TYPES`, ADR-0032), and the gateway drops, with a warning, one it meets all the same (`RESERVED_EVENT_TYPES`); a test of `barras-api` keeps the two lists equal.
- A client's frame is a JSON object keyed on `type`: `auth`, `subscribe` or `unsubscribe`. A member it does not know is ignored, so that an app newer than the server still talks to it.

### Channels

- A connection is on `user:{id}` by its token alone, never by asking. It joins `market:{symbol}` and `trends` with `subscribe` and leaves them with `unsubscribe`, all of a frame's channels or none. A symbol is 1 to 32 characters of `A-Z 0-9 . - _`.
- A name no client can ask for, or a symbol without a latest quote, is refused with `UNKNOWN_CHANNEL`; more than 50 market channels on the connection, with `TOO_MANY_CHANNELS`. The frame then changes nothing, and the socket stays. The quotes are asked in one call per frame, for its new symbols only, once the limit is checked, so that the node keeps a slot only for a symbol that has a quote: quotes that cannot be read refuse the frame as `UNKNOWN_CHANNEL` too, since the error names no symbol, and a later frame may try again.

### Ticks and trends

- The node keeps one latest-value slot per instrument and one for the trends, which its one subscription writes. Each tick's frame is written once on the node, so every connection sends the same frame, its id included. A connection sends at most one tick a second per instrument, always the newest, and the trends as they come, without spacing, the newest when it was busy: the spec coalesces ticks alone (spec §6.5). A slow connection only skips values, counted in `realtime_ticks_dropped_total`, and never holds the node.
- A new channel sends its current value first: the newer, by the quote's time, of the node's slot and the latest quote just read, since the slot misses what came while the subscription was down; and the newest trend, when the node has one.
- Ticks and trends are never replayed.

### User events and replay

- Each user with a connection on a node has a hub there, which alone reads the user's history, one call at a time, and hands each of the user's connections what it has not had, through a queue of 256 that its session drains. A notification costs one read for all of the user's connections on the node.
- A connection joins its hub before anything is read for it, so that nothing appended meanwhile is missed (spec §15, risk 4). With a `lastEventId` it replays what came after it in pages of 100, the next page read once its session has sent the last, so that a replay never fills the queue. Without one it starts at its baseline.
- Then it is live. The live connections share where they stand: one that comes live past that point is handed again events its replay sent, and its session never sends an id at or below the last it sent. A live event that finds a connection's queue full closes it with 4008, and the client resumes with its `lastEventId`: the connection never slows the node.
- A `lastEventId` that is no event id, or after which the history no longer holds every event (ADR-0032), is answered `resync`, and the connection stands at the history's last id from then on.
- A read that fails is made again after a backoff, from 1 second doubling up to 30, each wait drawn from the upper half of its step, so that hubs that failed together try again apart (ADR-0012); the connection stays open meanwhile.
- Each time the node's subscription comes back, every live connection replays from where it stood, in pages, since what was published while it was down never reached the node, and a read in flight then is made again (refinement 1). Each hub's first read waits a random moment of up to a second, since Valkey has just come back, however long its backoff had grown, and the backoff starts over: a hub held for its backoff would leave its live connections without events, and refuse its user's new ones with 1013, long after Valkey is back (the whole-branch review).
- A warning that every connection or hub meets at once while Valkey is down is logged once every 10 seconds at most, with the count of those held back.

### Keeping sockets honest

- A ping every 25 seconds. Sixty seconds without a frame from the client, a pong included, close the socket with 4408 (refinement 4): 4000 plus 408, Request Timeout, after the pattern of 4401.
- The read buffer is 4 KiB, which tungstenite allocates whole and keeps. A frame or a message over 16 KiB closes the socket with 1009: tungstenite refuses it and sends nothing, so the gateway sends the close itself, telling that refusal from other failures by tungstenite's error type, reached through `tokio-tungstenite`'s re-export (plan, appendix A.5).
- A frame the gateway cannot read is answered `MALFORMED_FRAME`; the third in a row closes the socket with 1008.
- A client may send 64 messages at once, then one a second, pings and pongs included, a close aside: every message costs the node a read, and some a call to Valkey. Past that, 1008. The burst lets an app subscribe to 50 symbols one frame at a time. tungstenite folds the frames of a message into one before the gateway reads it, so the budget counts messages, not frames, and the limit of 16 KiB on a message bounds what one costs (the whole-branch review).
- A node takes at most 8 connections of one user at once; the ninth is closed with 1008. Each counts until its session ends, even once its hub has dropped it for falling behind: its session may wait a minute on a send to a client that reads nothing (the whole-branch security audit).
- Each frame goes to the socket at once, and a socket keeps at most 64 KiB for writing while its client reads nothing: with no limit, a client that never reads but sends pings would have a pong queued for each, without end. The gateway sends no frame over 32 KiB, half of that, so that one always fits: a larger tick or trend is dropped with a warning.
- Once the session is ready, a send gives up after 60 seconds, as long as a client may stay silent, and the session ends, counted as `lost`. Before `ready`, a send has until the handshake's deadline and the close's grace, so that a socket nobody authenticated never outlives them, even when its client reads nothing.

### Close codes

| Code | When |
| --- | --- |
| 1001 | The node is shutting down |
| 1008 | Three unreadable frames in a row; messages faster than the budget; a ninth connection of one user on the node |
| 1009 | A frame or a message over 16 KiB |
| 1013 | The node cannot take the connection now: the limit cannot be checked, the subscription is not up, the node holds 12,000 websockets already, the baseline was still unread at the handshake's deadline, or the feed ended (refinement 3) |
| 4008 | A live user event found the connection's queue full |
| 4401 | No accepted token within 5 seconds of the upgrade, or the token expired without a fresh one |
| 4408 | No frame from the client for 60 seconds (refinement 4) |

- The gateway's own codes are 4000 plus the HTTP status they echo (spec §6.2). 1013 is "Try Again Later" in the IANA registry, which the app's backoff already handles. A close frame's reason is its code's meaning, which `x-realtime` repeats; the meanings of the three reasons for 1008 follow one another there.

### Shutdown

- hyper hands a connection over at the upgrade, so axum's drain never waits for a websocket: without a close of its own, the socket would be cut, and the client would see 1006 (spec §6.9; plan, appendix A.4).
- Each session is a task the gateway spawns and tracks. On shutdown each sends `Close(1001)` and waits up to 2 seconds for its client's answer; the gateway aborts the sessions still open 3 seconds after its shutdown began, and closes at once with 1001 a session that starts afterwards. A frame stuck behind a client that reads nothing never holds the shutdown.
- `barras-api` closes the websockets beside the HTTP drain, once the drain starts, within the same 10 seconds (ADR-0029), then waits for the feed's task. Clients come back with backoff and jitter, which the app's realtime client applies (F-08), so that a deploy does not storm one node.

### In the OpenAPI document

- `RealtimeEvent`, a `oneOf` of the gateway's own events with a discriminator on `type`; `UserEvent`, the envelope every event of the user's own shares; and `ClientFrame`, a `oneOf` of the client's frames, join `components.schemas` with every schema they refer to, so that the app's generated types cover them (ADR-0002, ADR-0028).
- `UserEvent` is generic: its `id`, `<milliseconds>-<sequence>`, is the one kind a client resumes from, as its description and `lastEventId`'s say; its `type` is any but the five of the gateway's own events, a pattern that a test keeps equal to `RESERVED_EVENT_TYPES`; its `data` is an object. Without it the document had no schema for the one id that resumes (the whole-branch review).
- `x-realtime` holds the path; the channels, each with the schemas of the events it carries; the client's frames; the close codes, each with its meaning; and the upgrade's error codes, `RATE_LIMITED`. `user:{id}` lists the events the gateway sends there, and `UserEvent`: each module documents the events it sends a user, their types and their data, when it starts sending them.

### The composition root

- The realtime adapter declares the ports it needs, since adapters do not depend on one another (ADR-0003): `EventFeed`, the node's subscription; `EventHistory`, each user's history; `Quotes`, the latest quotes; and `ConnectLimiter`; besides the kernel's `AccessTokenVerifier` and `Clock`. `apps/api/src/realtime.rs` bridges each to the Valkey adapter, call for call. A Valkey that did not answer in time, could not be reached, or refused with a code that passes as an outage does, `LOADING` while it loads its data, `BUSY` while a script runs long, or `READONLY` from a replica during a failover, is `PortError::Unavailable`, which passes; anything else is `Failed`; the adapter's error is the source of either. The bridge's tests make such a refusal with `ValkeyError::refused_with`, behind the Valkey adapter's `testing` feature. The gateway logs a failure with each source in turn, so that the line keeps the code Valkey answered with (`Cause::code()`), which the adapter's sentence alone would lose, and never Valkey's text, which no source holds (the whole-branch review).
- `build_app` takes `Dependencies`: the metrics, the probes, the `verifier`, `valkey: Option<Valkey>` and `connect_limiter: Option<Arc<dyn ConnectLimiter>>`. `run` builds Valkey lazily, with `RefuseEveryToken`. `Dependencies::offline()`, for the OpenAPI document, has no Valkey, and so needs no runtime: its gateway's ports answer that Valkey is unavailable, and it has no feed. `connect_limiter` takes the place of the limit the wiring builds: `None` in the binary and in `offline()`; the load smoke alone hands one in, and a test checks that it then decides each upgrade. `build_app` answers the `App`: the HTTP app, the gateway and its feed.
- `serve` runs the feed in a task of its own, beside the HTTP servers, and closes the websockets beside the drain, as above.
- The gateway's metrics go to the registry of the HTTP adapter's (`Metrics::registry()`), so that the internal port's `GET /metrics` serves both, and nothing is global (ADR-0029): `realtime_connections_open`; `realtime_closes_total` by `code`, the code the gateway closed with, `client` when the client closed first, `lost` when the connection ended without a close, or `aborted` when the shutdown aborted the session past the close's grace, which a session counts itself as its task drops it; `realtime_events_sent_total` by `type`, one of `ready`, `error`, `resync`, `tick` and `trend`, or `user` for every user event, since producers choose their types; and `realtime_ticks_dropped_total`.
- The probe `valkey` is optional (spec §4.5): without Valkey the HTTP API still answers, so readiness is `degraded`, while the gateway closes each new socket with 1013.

### Crates

- The realtime adapter takes axum with its `ws` feature and `default-features = false`, never `json`, `query` or `form` (ADR-0024), and `tokio-tungstenite` 0.29, the version axum 0.8.9 takes, without default features, for tungstenite's error type. The testkit takes it for the websocket client of the tests and the load smoke, `WebSocketClient`, whose read buffer is 4 KiB too.
- `deny.toml` bans `tokio-tungstenite` with `axum`, the realtime adapter and the testkit as its wrappers, and `tungstenite` with `tokio-tungstenite` alone, so that no crate serves or opens a websocket past the ban on `axum`. It bans `tokio-websockets`, `fastwebsockets` and `soketto` outright, beside the second web frameworks: each would be a second way to serve or open websockets, past those bans (the whole-branch review).
- The HTTP and the realtime adapters take axum with different features, so hakari would put it in the generated crate, which would then reach it past its ban: `axum` joins `hyper` under `third-party` in `[traversal-excludes]` of `.config/hakari.toml` (plan, appendix A.9).

### The load smoke

- `just load-smoke [connections]` runs `apps/api/examples/load_smoke.rs` in a release build, with 10,000 websockets unless told otherwise. It needs Docker, and never runs in `just verify` nor in a pull request's CI (spec §3.4, **Decided**): `.github/workflows/load-smoke.yml` runs it every night, and by hand. As an example it is linted by clippy, and neither measured for coverage (ADR-0027) nor read by `check-structure`.
- It starts a Valkey container from the testkit, then starts itself again as `load_smoke node <valkey url> <users>`, so that the resident memory it records is the node's alone. The node is `build_app` and `serve`, as the binary serves it, with `FixedTokens` holding a token for each user, and a `connect_limiter` that lets every connection in, since every socket comes from `127.0.0.1`, whose 31st upgrade in a minute the binary's limit would refuse.
- So the node is the binary's app and serving, not the binary as deployed: an example builds against the dev-dependencies of `barras-api`, so it carries their features too, `barras-kernel`'s `testing` and hyper-util's `http2` and `server-auto` among them, which the release build of `just build` leaves out (ADR-0030). What it measures is what the gateway costs a node (the whole-branch review).
- It waits for the node's subscription; opens the websockets, each of a user of its own, since a node takes 8 of one user, with at most 256 handshakes in flight, since macOS's `somaxconn` is 128 (plan, appendix A.8); holds them, each read without pause; appends an event for 100 of their users through the Valkey adapter and checks that each reaches its socket; reads the node's resident memory at rest and with the sockets held; and sends the node SIGTERM, after which every socket must get `Close(1001)` and the node exit 0. Both processes raise their open-files limit with `rlimit`, a safe API. It prints a summary, and fails when any step did.
- The sockets are held for the sample and 3 seconds more, short of the first ping at 25 seconds; a longer hold is one constant.
- The nightly workflow has `contents: read` alone, no secret and no `${{ }}` expression, and pins its actions as `ci.yml` does. It pulls the Valkey image through the mirror, prints the runner's limits from `/proc`, and keeps no cache, so it builds from nothing, within 60 minutes for the job and 50 for the smoke. GitHub runs a scheduled workflow, and offers to start one by hand, only once its file is on the default branch.
- On the owner's Apple M4, three runs passed (plan, Task 8): 10,000 sockets upgraded, authenticated and answered `ready` in 0.25 to 0.26 seconds; a handshake took 6 ms at the median, 14 to 16 ms at p99, 17 to 18 ms at most; no failure; 100 of 100 sample events delivered, the slowest 20 to 22 ms after its append; the node held 13.5 to 13.7 MiB at rest and 170.0 to 170.7 MiB with the sockets; after SIGTERM, 10,000 closes with 1001, the last 261 to 388 ms after the signal, and exit 0; open files 61,440. A run takes about 4 seconds after a release build of 55; a second run straight after passes too.

## Consequences

- The app can use none of it before BAR-15: every token is refused, by design (spec §15, risk 5).
- A node holds about 16 KiB a socket, 170 MiB with 10,000 of them. The spec's "tens of megabytes" (§6.7) counted the read buffers alone, which the spike measured at 6.5 KiB a socket (plan, appendix A.5). One node holds the 10,000 the design asks for.
- Cost: the public API has a second door besides `ApiRouter::route`. It serves one route, at a path without parameters, by GET and HEAD alone, documented by the same call, behind the same middleware and, in the tests, the same guards of `TestClient`.
- Cost: an event published while a node's subscription is down reaches that node's connections by replay once it is back, not live; and a socket refused with 1013 meanwhile tries again later.
- A deploy closes every socket at once; without the app's backoff and jitter, the clients would come back together (spec §15, risk 3).
- A burst of user events larger than a connection's queue closes it with 4008, and its client resumes. A user's ninth connection on one node is refused with 1008.
- A node that holds 12,000 websockets closes the next with 1013 until one ends, whoever opens it: under a flood from many addresses the ceiling keeps the node alive, not its room for others.
- Until the markets ticket writes the latest quotes, every `market:{symbol}` is `UNKNOWN_CHANNEL`.
- What a GitHub runner allows for 10,000 sockets is read from the nightly workflow's first run (spec §15, risk 1), which comes once the file is on the default branch.
- ADR-0011 keeps its Decision, which this record builds. ADR-0024, ADR-0028, ADR-0029 and ADR-0030 keep theirs; each points here.
- Left to BAR-12: the client's address behind a proxy, by which the limit counts. Left to the modules: their user events, and their schemas in the document.
- Pointer: ADR-0036 settles the client's address, as BAR-12 built it. `API_PROXY_HOPS` says how many proxies append to `X-Forwarded-For`; the HTTP adapter's first layer replaces each request's `ConnectInfo<SocketAddr>` with the client's address, by which the limit on upgrades counts; `Dependencies` carries `proxy_hops`, none in `offline()` (ADR-0036).
