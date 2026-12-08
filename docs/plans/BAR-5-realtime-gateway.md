# BAR-5: Valkey and the realtime gateway, implementation plan

Date: 2026-11-28. Spec: [`docs/specs/BAR-5-realtime-gateway.md`](../specs/BAR-5-realtime-gateway.md), approved by the owner on 2026-11-28. Branch: `feat/BAR-5-redis-realtime-gateway`.

The spec says what and why; this plan says in which order, with which tests, and what each task leaves behind. Where the plan and the spec disagree, the spec wins until a refinement below says otherwise.

## How the work runs

- BAR-4 was merged into `develop` on 2026-11-28 (`ee577f0`), and `develop` into this branch (`3081eb0`), so the code builds on BAR-4's testkit, `compose.yaml`, `Secret` and readiness. Task 0 ran before that, in a scratch copy of BAR-4's branch.
- Test first: each step writes the failing test, sees it fail for the right reason, then writes the code.
- Each task is built by a subagent and reviewed by `agent-skills:code-reviewer` before the next task builds on it. A task that touches CI, the hooks, the justfile's gates, `deny.toml`, the token verifier or the upgrade door is also reviewed by `agent-skills:security-auditor`. Findings are fixed, or answered with a reason. A whole-branch review closes the plan (Task 8).
- The tasks run one after another, so each is built in this checkout by one subagent, alone: it commits each part through the hooks as soon as the part is done, so that every commit is checked as it stands, and it never pushes. A review agent reads a `git archive` copy of the branch in the scratchpad, never this checkout.
- Docker Desktop runs for Task 0 and from Task 3 on.
- Commits read `type(BAR-5): lower-case description`, go through the hooks, and carry no attribution (ADR-0018). Nothing is pushed until the owner says so.

## Refinements of the spec

A decision made during the work that changes what the spec says is numbered here, with where it is recorded. Refinements 1 and 2 answer the two places where Task 0 contradicted the spec (appendix A); the owner approved both on 2026-11-28.

1. **The pub/sub connection never stops retrying, and every command has a time limit** (spec §4.2, §6.6; A.1). With redis-rs's defaults the connection manager gives up after six retries, 6 to 13 seconds, and a subscription lost in a longer outage stays lost until a command is sent on that manager. So the pub/sub manager retries without end, at most one second apart, and the gateway replays each connection when the `Subscribe` push that follows a `Disconnection` says the subscription is back (spec §6.6, last point). redis-rs makes a command wait for the reconnection, up to 9.5 seconds with its defaults, so every command the adapter sends gives up after one second (**Call**). Recorded in ADR-0032, and the gateway's replay in ADR-0033.
2. **Upgrade requests lose `Accept-Encoding` before compression** (spec §4.4, §6.1; A.3). When `Accept-Encoding` refuses every encoding, tower-http's compression layer turns the 101 into a 406, and hyper still upgrades the connection, so the gateway would start a session on a socket the client has given up. The HTTP adapter drops `Accept-Encoding` from every request that carries an `Upgrade` header, the test hyper itself applies, before the compression layer reads it; a 101 has no body to encode. A narrower test, matching the websocket headers, left gaps that the reviews of Task 2 showed. Every other layer still applies to the door. Recorded in ADR-0033, beside ADR-0031's order of the layers.
3. **A node without Valkey refuses a new socket with close 1013** (spec §4.5, §8). The spec asks for "a close that says so" and names no code. A node whose rate limit cannot reach Valkey, or whose subscription is down, can neither count, replay nor fan out. So it answers the upgrade and closes at once with 1013, "Try Again Later" in the IANA registry, which the app's backoff already handles; sockets already open stay. `x-realtime` lists 1013. Recorded in ADR-0033.
4. **A silent connection closes with 4408** (spec §6.7, §8). The spec closes a connection silent for 60 seconds and names no code. 4408 follows the pattern of 4401: 4000 plus the HTTP status, here 408 Request Timeout. `x-realtime` lists it. Recorded in ADR-0033.

## Task 0: Spikes (gate)

In a scratch copy of BAR-4's branch, outside the repository, with the versions of spec §14. Each spike writes what it found in appendix A: the answer, the version, and the command or code that showed it. A spike that contradicts the spec stops the plan, and the owner hears it before anything is built on it.

- **S1, pub/sub across a restart.** redis-rs's connection manager with RESP3 against `valkey/valkey:9.2.1-trixie`: a subscription, the push channel, the container restarted, and the subscription back without a call of ours; how long the gap lasts and what is lost in it.
- **S2, append and replay.** One Lua script that runs `XADD … MAXLEN ~ 1000` and `PUBLISH` of the new id; `XRANGE key (id + COUNT n`; `XINFO STREAM` on Valkey 9.2: which fields tell an id older than the stream, newer than its last, or a stream that was recreated, for the three resync cases of spec §6.6.
- **S3, the upgrade through the HTTP stack.** A route served through BAR-4's middleware by a door outside `ApiRouter`: the 101 carries the request id, is logged and counted; the request limit never cuts the socket; the safety net turns the extractor's 400 and 426 into envelopes; what the compression layer does to a 101 when `Accept-Encoding` refuses every encoding.
- **S4, the close on shutdown.** A task tracker and a cancellation signal: on SIGTERM every socket gets `Close(1001)` before the runtime drops, inside the 10-second drain, with 1,000 sockets open.
- **S5, limits and memory.** tungstenite with a 4 KiB read buffer and 16 KiB message and frame limits: an oversize frame closes with 1009; resident memory for 1,000 and for 10,000 idle sockets on this machine.
- **S6, events in the document.** utoipa 6: a tagged enum as a `oneOf` with a discriminator, schemas added to `components`, and a root extension through the HTTP adapter's builder, without breaking `metadata_problems`.
- **S7, the container.** A Valkey image definition of our own for testcontainers 0.28: the ready line Valkey 9.2.1 prints, the start time, no persistence.
- **S8, the load harness.** A Rust client opening 10,000 sockets to a local server: the open-files limit raised through a safe API (`unsafe` is forbidden), the ramp that `somaxconn` needs, the ephemeral ports, the time taken. What a GitHub ubuntu runner allows is read from the nightly workflow's first run.
- **S9, the dependency tree.** `redis` 1.8.3 with `tokio-comp`, `connection-manager`, `streams` and `script`, and axum's `ws`: `cargo deny` with BSL-1.0 allowed, the bans the websocket crates need, and what `just hakari` and `just hakari-check` say.

Done on 2026-11-28. Appendix A holds the answers; S1 and S3 contradict the spec, and refinements 1 and 2 answer them. What the other spikes found is folded into the tasks below.

## Task 1: The token verifier in `barras-kernel`

- Files: `crates/kernel/src/auth.rs` (new), `crates/kernel/src/lib.rs`.
- `AccessTokenVerifier` (synchronous), `Principal`, `AuthError` with `UNAUTHENTICATED` and `TOKEN_EXPIRED`; `RefuseEveryToken`; `FixedTokens` behind `testing`.
- Tests: the refusal of every token, the fake's mapping, expiry against a given time; the kernel stays at 100%.
- Commit: `feat(BAR-5): add the access token verifier port`.

## Task 2: The upgrade door, the events in the document and the 429 in `barras-adapter-http`

- The door of spec §4.4 at `/api/v1/realtime`: `HttpAppBuilder::upgrade_route(path, MethodRouter)`, merged before `middleware::wrap`, so every layer applies to it (A.3); `TestClient`'s route guard knows it. The final method is `HttpAppBuilder::realtime(route, schemas, description)`, the one builder method below (ADR-0033).
- Upgrade requests lose `Accept-Encoding` before the compression layer reads it (refinement 2); tested with `identity;q=0` and `*;q=0`, which answer 101.
- The reviews of Task 2 changed three things. One builder method serves the door and documents it, so neither comes without the other, and it passes only GET and HEAD to the door. The server hands every request the peer's address, which the rate limit of spec §6.1 counts by. And `TestClient` lets the door through for GET and HEAD alone.
- The builder method that adds event schemas to `components` and `x-realtime` to the root (A.6). It refuses a schema name the document already holds, since `components.schemas` is a map and would replace it silently; `metadata_problems` fails a name in `x-realtime` that the document lacks.
- A bare 429 becomes the `RATE_LIMITED` envelope, keeping `Retry-After`.
- Tests first for each; `just openapi` when the document changes.
- Commits: `feat(BAR-5): serve one upgrade route beside the documented ones`, `feat(BAR-5): document realtime events in the openapi document`, `feat(BAR-5): answer 429 with its own code and retry-after`.

## Task 3: The Valkey adapter, its container and the local service

- **Workspace:** `redis` 1.8.3 without default features, with `tokio-comp`, `connection-manager`, `streams` and `script` (A.9); BSL-1.0 in `deny.toml`'s allowlist with its reason; `just hakari`. The websocket crates and their bans come with Task 4, which first takes them.
- **`compose.yaml`:** the `valkey` service (spec §10), pinned by tag and digest, on `127.0.0.1:6380`, run as `valkey-server --save "" --appendonly no`, since the image saves to disk by default (A.7); `just db-up` and `db-down` start and stop both services.
- **`barras-adapter-redis`:** the client with its two connection managers, RESP3 set in code, the URL without a query (A.1); the pub/sub manager retrying without end, at most one second apart, and every command limited to one second (refinement 1); `EventLog`, with one Lua script that appends (`XADD … MAXLEN ~ 1000`), sets the stream's expiry and publishes `<user id> <event id>`, and one that reads `XINFO STREAM` as a map, since redis-rs's typed reply lacks `entries-added`, and replays or answers `Resync` (A.2); `Fanout`, which also says when the subscription is back after a drop (refinement 1); `LatestValues`, `RateLimiter`, the readiness check (spec §4.2, §7); the crate doc.
- **`barras-testkit`:** the Valkey container per test, the image and the command read from `compose.yaml`'s `valkey` service, ready on `Ready to accept connections tcp` on standard output (A.7); for the restart test, a container that keeps its host port across a restart, since Docker gives a new one at every restart (A.7).
- **Tests:** `int_` targets against a container each: pub/sub back after a restart, and after an outage longer than redis-rs's default retries (A.1); append, replay and the resyncs of A.2, a stream that no longer exists included; the cache; the limiter's windows; a command during an outage failing within its limit; the readiness check up and down, with a fixed sentence.
- Commits: one per part.

## Task 4: The gateway in `barras-adapter-realtime`

- **Workspace:** axum's `ws` feature in the realtime adapter; `tokio-tungstenite` 0.29, the version axum 0.8.9 takes, without default features, in the realtime adapter and in the testkit; the bans: `tokio-tungstenite` with `axum`, `barras-adapter-realtime` and `barras-testkit` as its wrappers (spec §4.6), and `tungstenite` with `tokio-tungstenite` alone (A.5, A.9); `{ name = "axum" }` under `third-party` in `[traversal-excludes]` of `.config/hakari.toml`, as `hyper` is, since two members then take axum with different features and the hack would take it past its ban (A.9); `just hakari`.
- **`barras-testkit`:** the websocket client for the tests and the load smoke (spec §4.6).
- The router and its ports (spec §4.3); the handshake, re-authentication and close 4401 (§6.2, §6.3); channels and their limits (§6.4); coalescing with the current quote first (§6.5); the queue, replay and resync, and the replay of every connection when the node's subscription is back (§6.6, refinement 1); pings, idle close, a 4 KiB read buffer, and the 16 KiB limit on frames and on messages (§6.7, A.5); malformed frames (§6.8); the close on shutdown (§6.9, A.4); the metrics; the event and frame schemas (§8, A.6).
- tungstenite answers a frame or a message over the limit with a capacity error and sends nothing, so the gateway sends `Close(1009)` itself. It tells that error from the others by tungstenite's error type, reached through `tokio-tungstenite`'s re-export, so the adapter takes `tokio-tungstenite` without default features (A.5).
- Every check that can refuse the upgrade, such as the rate limit or Valkey being down, runs before `on_upgrade`, which comes last. An error answered after it leaves an upgrade pending, which hyper still completes (the audit of Task 2).
- Each socket's task holds a task tracker token taken in the handler, before the 101; on the cancellation signal it sends `Close(1001)` and waits up to 2 seconds for the client's reply (A.4).
- Events are structs, each with its own one-value `type` enum, gathered in an untagged enum with a discriminator, which serde writes as the envelope; client frames are an internally tagged enum, whose errors name the frame's type (A.6).
- Tests: unit tests for every rule above, with tokio's paused clock where time matters, and the gateway served on `127.0.0.1:0` with fake ports.
- Built in two runs. 4a: the workspace, the testkit's client, the frames, schemas and description, the door's handler, the handshake and re-authentication, pings, limits, malformed frames, the close on shutdown and the first metrics. 4b: channels, ticks, user events, replay and resync, the replay after the node's subscription comes back, and the remaining metrics.
- Commits: one per part of the protocol.

## Task 5: `barras-api`: the setting, the wiring and the card's test

- `API_VALKEY_URL` (spec §5) in `ApiConfig` and `.env.example`; the Valkey client built lazily; the bridges from the gateway's ports to the adapter; `RefuseEveryToken`; the `valkey` probe, optional; the gateway's close alongside the HTTP drain.
- `e2e_` tests on a real socket, each with its containers and a fake verifier injected (spec §9): the card's publish, receive, reconnect and replay; resync; coalesced ticks; the binary refusing every token; close 1001 on SIGTERM; the 429 envelope.
- Commits: `feat(BAR-5): read the valkey setting`, `feat(BAR-5): wire the realtime gateway`, `test(BAR-5): publish, receive and replay across a reconnect`.

## Task 6: The load smoke, the commands and CI

- `just load-smoke [connections]` (A.8) runs `apps/api/examples/load_smoke.rs` in a release build: the app of `barras-api` with Valkey, built as an example and so with the features of its dev-dependencies, 10,000 connections unless told otherwise, ramped up and held, an event checked on a sample, resident memory recorded. It needs Docker. As an example, clippy lints it, coverage does not measure it (ADR-0027), and `check-structure` does not read it.
- The program starts a Valkey container from the testkit, then starts itself again as `load_smoke node <valkey url> <users>`, so that the node is a process of its own and the resident memory recorded is the node's alone. The node is `build_app` plus `serve`, as the binary runs them, with `FixedTokens` holding one token per user: the binary refuses every token (spec §3.3), so it could hold no connection. Each socket is a user of its own, since a node takes 8 connections of one user.
- `Dependencies::connect_limiter: Option<Arc<dyn ConnectLimiter>>` takes the place of the limit the wiring builds: `None` in the binary and in `offline()`. The smoke hands in one that admits every connection, since every socket comes from `127.0.0.1`, and the binary's limit, 30 upgrades a minute per address, in Valkey and on the node alone while Valkey cannot answer, would refuse the 31st. A unit test checks that a limiter handed in decides each upgrade.
- Both processes raise their open-files limit with `rlimit` 0.12.0 (MIT, needing only `libc`), a safe API; the node logs its pid in its `listening` line, by which the run reads its memory. The client keeps at most 256 handshakes in flight, since macOS's `somaxconn` is 128 (A.8). It waits for the node's subscription, opens and holds the sockets, appends a user event for 100 users through the Valkey adapter and checks that each arrives, and reads the node's memory at rest and with the sockets held. The hold is the sample plus 3 seconds, short of the 25-second ping; a longer hold is a change of one constant. The run ends with SIGTERM to the node: every socket must get `Close(1001)` and the node exit 0; its `Close(1001)` leaves the TIME_WAIT sockets on the node's port, so a second run can start at once.
- `.github/workflows/load-smoke.yml` runs it every night (`17 4 * * *`) and on `workflow_dispatch`, with `contents: read` alone, no `${{ }}` expression and no secret. It pins its actions by the same SHAs as `ci.yml`, with `persist-credentials: false`; runs the mirror step of `ci.yml`, now in three identical copies; pulls the Valkey image in a step bounded to 5 minutes; prints the runner's limits, read from `/proc`; and keeps no sccache, so the build is cold every night, within a job of 60 minutes and a step of 50. GitHub runs it, and offers to start it by hand, only once the file is on the default branch: its first run is read then (Task 8).
- CI's `test` job pulls the Valkey image through the registry mirror, read from `compose.yaml`, in a step bounded to 5 minutes.
- Commits: `test(BAR-5): add the 10,000-connection load smoke`, `ci(BAR-5): run the load smoke every night`, `ci(BAR-5): pull the valkey image through the mirror`.

## Task 7: Docs

- ADR-0032 and ADR-0033 (spec §13), `Accepted`, with their rows in the index; pointers in ADR-0004, ADR-0011, ADR-0024, ADR-0028, ADR-0029 and ADR-0030; the design's §6.1, §6.10 and §6.14 say Valkey. BAR-93, on another branch, also takes ADR-0032: the pull request that merges second renumbers its ADRs.
- `CLAUDE.md`: Valkey, the realtime rules as built, the setting, the commands, the bans and the licence. `README.md`: Valkey in the tools and the local routine, and the load smoke. `CONTRIBUTING.md`: the load smoke. `docs/standards/testing.md`: the Valkey container. This plan: Task 6 as built, and the load smoke's row of Task 8.
- Commits: `docs(BAR-5): record valkey and the realtime gateway in two adrs`, `docs(BAR-5): bring claude.md, the readme and contributing up to date`, `docs(BAR-5): fill the plan's load smoke and measurements`.

## Task 8: Whole-branch verification and review (gate)

- `just verify` from a clean clone, cold and warm; `just test-int`; the start time of a Valkey container.
- The card's "Done when": the `e2e_` test of Task 5; `just load-smoke` on the owner's machine, recorded here; the nightly workflow's first run, read once it exists.
- A whole-branch `agent-skills:code-reviewer` and `agent-skills:security-auditor`.
- The card to EN PRUEBA; stop for the owner's decision to push.

**Measurements** (Apple M4; budgets from ADR-0014):

| Measure | Result | Budget |
| --- | --- | --- |
| `just verify` from a clean clone, cold | 3 min 16 s, at `2e56f65`, with two review agents reading on the same machine | 10 min |
| `just verify`, warm | 1 min 26 s in that clone; 1 min 18 s on the branch's tip | 10 min |
| `just test-int`, warm | 46 s on the branch's tip, 166 tests | none |
| one Valkey container, start to ready | 85 to 100 ms with the image pulled (S7, A.7) | none |
| 10,000 connections: time to open, resident memory | `just load-smoke`, three passing runs: 10,000 opened (upgrade, `auth`, `ready`) in 0.25–0.26 s with 256 handshakes in flight; a handshake at median 6 ms, p99 14–16 ms, slowest 17–18 ms; no failure; 100 of 100 sample events delivered, the slowest 20–22 ms after its append; node memory 13.5–13.7 MiB at rest and 170.0–170.7 MiB with 10,000 held, about 16 KiB a socket against the spike's 6.5 KiB (A.5); after SIGTERM, 1001 × 10,000, the last 261–388 ms after the signal, exit 0; open files 61,440. A run takes about 4 s after a 55 s release build, and a second run straight after passes too | one node |
| CI, pull request | read it from the first run | 10 min |
| CI, nightly load smoke | read it from the first run | none |

## Appendix A: what the spikes found

Run on 2026-11-28 in a scratch workspace outside the repository, on an Apple M4 (10 cores, 16 GiB) under macOS 27.2.1, with Docker Desktop (engine 29.9.2). Toolchain: Rust 1.100.0, cargo 1.100.0 (the repository's `rust-toolchain.toml`). The base is BAR-4's commit `bd1c830` (`git archive`), with three probe crates added to its workspace.

Crates, from the lock file: redis 1.8.3 (`default-features = false`, `tokio-comp`, `connection-manager`, `streams`, `script`; backon 1.6.0, xxhash-rust 0.8.21), axum 0.8.9 (`default-features = false`; `http1`, `tokio`, `matched-path`, `ws`), axum-core 0.5.6, hyper 1.12.0, hyper-util 0.1.21, tower-http 0.7.1, tokio 1.54.1, tokio-util 0.7.20 (`rt`), tungstenite and tokio-tungstenite 0.29.0, utoipa 6.0.0 (utoipa-gen 6.0.1), utoipa-axum 0.3.0, testcontainers 0.28.0 (`watchdog`; bollard 0.21.1), rlimit 0.10.2, cargo-deny 0.20.2, cargo-hakari 0.9.39. Valkey: `valkey/valkey:9.2.1-trixie@sha256:169567d6288e5f08aa141847c0c3e0864a32e727682ca6f052a20567c7103ef8`, which reports `valkey_version:9.2.1` (and `redis_version:7.2.4` for compatibility).

The probes, the scripts and their full output stayed in a scratch folder outside the repository, which is not kept. The probes were three crates: `valkey` (S1, S2, S7), `gateway` (S3, S4, S5, S8) and `docs` (S6); the door and the event builder were tried as a patch to BAR-4's HTTP adapter. S9 ran on a fresh copy of BAR-4 of its own. Every container carried the label `barras-spike=1`, was published on a random port of `127.0.0.1`, and was removed.

Contradictions with the spec are marked **Contradicts**.

### A.1 S1, pub/sub across a restart

**Answer.** A connection manager with RESP3, a push sender and `set_automatic_resubscription()` gets its subscription back after a `docker restart` or a SIGKILL and start, with no call of ours. The subscriber hears nothing for about 0.57 s. The push channel says what happened: a `Disconnection` push when the socket drops, then a `Subscribe` push when the manager has subscribed again, which is the signal the gateway needs to replay each connection (spec §6.6, last point).

What is lost in the gap: every message published after Valkey is back and before the subscriber has subscribed again (`PUBLISH` answers 0 receivers then); with SIGKILL, also a message Valkey had accepted but not yet written out. Messages published while Valkey is down are not lost on the producer's side: its command waits for the reconnection.

But the manager gives up after its retry budget: 6 retries, delays of 100 ms doubling each time, each with up to 100 % jitter, so about 6 to 13 s. When Valkey is down longer, the subscription does not come back when Valkey does: it stays dead until a command is sent on that same manager. With `set_number_of_retries(usize::MAX)` and `set_max_delay(1 s)` it comes back by itself.

Commands on the command manager do not fail fast during an outage: they wait for the reconnection, up to 9.5 s with the defaults, then fail with `Connection refused`.

The URL needs no query string for RESP3: the client is built from `redis://127.0.0.1:<port>` and switched in code (`RedisConnectionInfo::set_protocol(ProtocolVersion::RESP3)`).

**Evidence** (`probes/valkey/src/bin/s1.rs`; one `PUBLISH` every 20 ms from a second manager, each in its own task; the host port pinned, see A.7):

| Scenario | Push sequence | Silence at the subscriber | Lost |
| --- | --- | --- | --- |
| `docker restart` (SIGTERM, then start), run 1 | `Subscribe` 0.10 s, `Disconnection` 2.23 s, `Subscribe` 2.78 s | 0.55 s | 0 of 866 |
| `docker restart`, run 2 | `Disconnection` 2.230 s, `Subscribe` 2.778 s | 580 ms (seq 106 at 2.217 s, seq 135 at 2.798 s) | 28 of 867 (seq 107 to 134, each `PUBLISH` answered 0) |
| `docker kill`, then `docker start` | `Disconnection` 2.142 s, `Subscribe` 2.691 s | 570 ms | 1 of 862 (seq 102: `PUBLISH` answered 1, never received) |
| stopped 20 s, default retries | `Disconnection` 2.242 s, nothing more | 35.3 s | the subscription was still dead 15 s after the container was up again |
| stopped 20 s, `set_number_of_retries(usize::MAX)`, `set_max_delay(1 s)` | `Disconnection` 2.232 s, `Subscribe` 23.121 s | back 0.66 s after the container (up at 22.459 s) | 0 with 0 receivers |

The 20-second outage with the defaults, after the 15 s of silence:

```
  37.492s PING on the subscriber's manager
  37.492s PING -> Err(Connection refused (os error 61))
  37.495s push: Subscribe [bulk-string('"barras:rt:user"'), int(1)]
  42.496s PING again -> Ok("PONG")
PUBLISH failed with an error: 946      (Io: Connection refused (os error 61))
PUBLISH answered 0 receivers (lost while unsubscribed): 816
PUBLISH calls slower than 200 ms: 1039; slowest: 9.447030583s
```

The failing `PING` returns the stored error, and only then starts a new reconnection. Read in the source (`redis-1.8.3/src/aio/connection_manager.rs`): with RESP3 the manager reconnects on a `Disconnection` push even when unused; the reconnection retries `ExponentialBuilder::with_max_times(number_of_retries)` (backon: delay `d + d * rand[0,1)`); when the retries run out, only a command that fails with an I/O error starts another. The resubscription pipeline's own failures are ignored (`let _ = pipeline.exec_async(...)`). Defaults: `response_timeout` 500 ms, `connection_timeout` 1 s. redis-rs's `StreamInfoStreamReply` has no field for `entries-added` (see A.2).

**Contradicts §4.2** ("with RESP3 and automatic resubscription, so a Valkey restart costs a reconnect, not the subscriptions"): true for a restart shorter than the manager's retry budget, false for a longer outage with the defaults. The pub/sub manager needs unbounded retries with a capped delay (shown above), or a task that sends it a `PING` on a timer. Also, the gateway can learn "subscription back" from the `Subscribe` push that follows a `Disconnection`. And the adapter needs its own timeouts on commands, since a command can wait for seconds during an outage. Refinement 1 answers it.

### A.2 S2, append and replay

**Answer.** One Lua script appends with `XADD … MAXLEN ~ 1000 * …`, refreshes the expiry with `PEXPIRE` and publishes `"<user id> <new id>"`; the id it returns is the one it published. `XRANGE key (<id> + COUNT n` starts after the id. `XINFO STREAM` runs inside a Lua script too, so the resync decision and the replay can be one atomic script.

Which fields tell the three cases on Valkey 9.2.1, for the client's last id `L`:

- **older than the stream:** `L` < the id of `first-entry`, and `entries-added` > `length` (this stream has lost entries to trimming);
- **newer than its last:** `L` > `last-generated-id`;
- **recreated** (it expired or Valkey lost it, then new events made it again): `L` < the id of `first-entry`, and `entries-added` = `length` (this stream never lost an entry, so it began after `L`);
- **no longer exists:** `XINFO STREAM` fails with `ERR no such key` (a plain `XRANGE` answers an empty list, so it cannot tell "missing" from "nothing new").

Otherwise (`first-entry` ≤ `L` ≤ `last-generated-id`) every entry after `L` is still there, since trimming removes the oldest only, and the replay is complete.

`max-deleted-entry-id` does not help: it moves on `XDEL` only, never on `MAXLEN` trimming, and stays `0-0` after 500 entries were trimmed. No field names the last trimmed id, so a client whose last id is exactly the last one trimmed gets a needless resync. `recorded-first-entry-id` equals the first entry's id.

**Evidence** (`probes/valkey/src/bin/s2.rs`, the scripts are in the file):

```
1500 appends in 306.456917ms (204.304µs each, sequential, one connection)
published 1500 messages; each is "42 <id the script returned>": true
XLEN after 1500 appends with MAXLEN ~ 1000: 1000; PTTL 86399793 ms
XINFO STREAM: entries-added=1500, first-entry=[1795887455087-3 …], groups=0, last-entry=[1795887455287-4 …],
  last-generated-id=1795887455287-4, length=1000, max-deleted-entry-id=0-0, radix-tree-keys=10, radix-tree-nodes=24,
  recorded-first-entry-id=1795887455087-3
XRANGE barras:rt:user:42 (1795887455226-1 + COUNT 1000 -> 300 entries, first 1795887455226-2 (= ids[1200]: true)
replay after within the stream (ids[1200]): replay: 299 entries
replay after the last id (ids[1499]): replay: 0 entries
replay after exactly the last trimmed (ids[499]): resync: older than the stream
replay after older than the stream (ids[10]): resync: older than the stream
replay after newer than its last (last ms + 1): resync: newer than its last
after DEL: XINFO STREAM -> Err(ResponseError: no such key)
recreated with 5 events: XINFO STREAM: entries-added=5, … length=5, max-deleted-entry-id=0-0
replay after an id of the old stream: resync: recreated: this stream never lost an entry, so it began after that id
after XDEL of the last entry: … length=4, max-deleted-entry-id=1795887455519-1, last-generated-id=1795887455519-1
append after SCRIPT FLUSH -> 1795887455524-0 (EVALSHA got NOSCRIPT, the script was loaded again)
4000 appends from 8 tasks on one multiplexed connection in 164.380917ms; XLEN 1000
```

A first version of the replay script read `max-deleted-entry-id` and labelled the trimmed case "recreated"; that is how the field's behaviour showed. Over RESP3, `XINFO STREAM` answers a map, read as `HashMap<String, redis::Value>`; redis-rs's typed `StreamInfoStreamReply` lacks `entries-added`, `max-deleted-entry-id` and `recorded-first-entry-id`. `Script::invoke_async` loads the script again after `NOSCRIPT`, which is what a restart without persistence causes.

### A.3 S3, the upgrade through the HTTP stack

**Answer.** A door outside `ApiRouter` (`HttpAppBuilder::upgrade_route(path, MethodRouter)`, merged before `middleware::wrap`, so every layer applies) serves the upgrade. The final method is `HttpAppBuilder::realtime(route, schemas, description)`, which serves and documents the door in one call (Task 2; ADR-0033):

- the 101 carries `x-request-id` (the caller's, when well formed), is logged (`request finished`, status 101, path `/api/v1/realtime`) and counted (`http_requests_total{method="GET",path="/api/v1/realtime",status="101"}`);
- the 5-second request limit never cuts the socket: it waits for the head of the answer only, and an echo 6.5 s after the upgrade still works;
- the safety net turns the extractor's 400s into `MALFORMED_REQUEST` envelopes, and the router answers `POST` with the `METHOD_NOT_ALLOWED` envelope and `allow: GET,HEAD`;
- the extractor's 426 (no `OnUpgrade` extension) never reaches a real HTTP/1.1 client: only a request sent in process, without a connection, gets it, and the safety net makes it `MALFORMED_REQUEST` at status 426. `TestClient`'s route guard panics on the door's route today, as Task 2 expects.

When `Accept-Encoding` refuses every encoding (`identity;q=0` or `*;q=0`), tower-http 0.7.1's compression layer overwrites the 101's status with 406 before it looks at its predicate, so no predicate can exempt it; the safety net then writes the `NOT_ACCEPTABLE` envelope. The 406 keeps the 101's `connection: upgrade`, `upgrade: websocket` and `sec-websocket-accept`. And hyper still hands the connection to the upgrade callback when the client hangs up: hyper upgrades whenever the request asked for it and the connection ends with the upgrade pending, whatever the status. So the gateway's session starts on a dead socket and ends at once. **Corrected by the audit of Task 2:** when that request, or a later one on the same connection, carries `Connection: close`, hyper hands over a socket that still works both ways, so a working session runs behind a 406 that the stack logged and counted. Dropping `Accept-Encoding` from upgrade requests before the compression layer reads it (a 101 has no body to encode) gives a normal 101 in both cases.

**Evidence** (`probes/gateway/src/bin/s3.rs`; requests written by hand over TCP):

```
== 1. upgrade: status 101 Switching Protocols; x-request-id: "spike-s3-0001"
   echo at 6.503475417s (past the 5 s request limit): Text("still here")
== 2. plain GET, no upgrade headers:
     HTTP/1.1 400 Bad Request | content-type: application/json | x-request-id: 01a2233e-… |
     {"success":false,"message":"Request could not be handled","data":null,"code":400,"error":{"code":"MALFORMED_REQUEST"}}
   (the same 400 envelope for Connection: keep-alive, Sec-WebSocket-Version: 8, no Sec-WebSocket-Key)
== 2. POST: HTTP/1.1 405 Method Not Allowed | … | allow: GET,HEAD | … {"code":405,"error":{"code":"METHOD_NOT_ALLOWED"}}
== 2. upgrade, Accept-Encoding: gzip, br: HTTP/1.1 101 Switching Protocols (no vary, no content-encoding)
== 2. upgrade, Accept-Encoding: identity;q=0:
     HTTP/1.1 406 Not Acceptable | connection: upgrade | upgrade: websocket | sec-websocket-accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo= |
     vary: accept-encoding | content-type: application/json | x-request-id: 01a2233e-… |
     {"success":false,"message":"No acceptable content encoding","data":null,"code":406,"error":{"code":"NOT_ACCEPTABLE"}}
     sessions started +1, failed upgrades +0
== 3. TestClient panicked (its route guard): GET /api/v1/realtime served the request, and the OpenAPI document has no
     such operation: register the route with ApiRouter::route
== 3b. in process, no connection: 426 Upgrade Required {"content-type": "application/json", "x-request-id": …}
     {"success":false,"message":"Request could not be handled","data":null,"code":426,"error":{"code":"MALFORMED_REQUEST"}}
== 4. http_requests_total{method="GET",path="/api/v1/realtime",status="101"} 2, …"400"} 4, …"406"} 2, …"426"} 1;
     http_requests_total{method="POST",path="/api/v1/realtime",status="405"} 1
{"level":"INFO","fields":{"message":"request finished","status":101,"duration_ms":0.389292},
 "span":{"method":"GET","path":"/api/v1/realtime","request_id":"spike-s3-0001","name":"request"}}
with SPIKE_STRIP_AE=1 (Accept-Encoding dropped from upgrade requests before compression):
== 2. upgrade, Accept-Encoding: identity;q=0: HTTP/1.1 101 Switching Protocols
== 2. upgrade, Accept-Encoding: *;q=0: HTTP/1.1 101 Switching Protocols
```

Read in the source: `tower-http-0.7.1/src/compression/future.rs` (no encoding satisfiable: `*res.status_mut() = NOT_ACCEPTABLE`, headers passed through); `hyper-1.12.0/src/proto/h1/dispatch.rs` (`if self.is_done() { if let Some(pending) = self.conn.pending_upgrade() { … Dispatched::Upgrade(pending) } }`). A `HEAD` to the door answers 405 with no body. axum spawns the socket's task with `tokio::spawn` before the 101 leaves, so the panic layer never sees a panic inside a socket.

**Contradicts §4.4 in an edge case** ("with the middleware of every route"): the compression layer breaks the 101 when `Accept-Encoding` refuses every encoding, and the 406 it leaves behind still upgrades. No browser sends such a header; the fix is one request layer before compression for upgrade requests, which keeps the rest of the stack. Refinement 2 answers it.

### A.4 S4, the close on shutdown

**Answer.** Yes. Each socket's task holds a `TaskTracker` token taken in the handler, before the 101; on SIGTERM a `CancellationToken` makes each send `Close(1001)` and wait up to 2 s for the client's reply; the binary waits on the tracker, inside the 10-second drain, beside `serve_api`. With 1,000 sockets every client got `Close(1001)` and completed the closing handshake within 18 ms of SIGTERM; the process exited 0. Without the gateway's own close, axum's graceful shutdown returned 0.3 ms after SIGTERM (it does not wait for upgraded sockets), the runtime dropped every socket, and every client saw a reset without a closing handshake (1006), which is the premise of spec §6.9.

**Evidence** (`probes/gateway/src/bin/gw-server.rs`, `gw-client.rs`, `scripts/s4.sh`; spike profile: release without LTO):

```
$ s4.sh 1000 yes
OPENED 1000/1000 in 34.595417ms with at most 64 handshakes in flight; failures: {}
ENDED 1000/1000: close codes {1001: 1000}; without a close frame {}; unclean 0
time from SIGTERM to the end: first 6.947792ms, median 12.748458ms, p99 17.886833ms, last 18.038458ms
server exit status: 0
EXIT served=Ok(()) since_signal=19.629792ms … sent_1001=1000 peer_replied=1000 sessions=1000

$ s4.sh 1000 no            # BAR-4's shutdown alone
ENDED 1000/1000: close codes {}; without a close frame
  {"WebSocket protocol error: Connection reset without closing handshake": 1000}
EXIT served=Ok(()) since_signal=291.416µs … open_now=1000 sent_1001=0

clients that never read again (--deaf): sent_1001=1000 peer_replied=0, since_signal=2.007501166s, exit 0
10,000 sockets (from S8): close codes {1001: 10000}, last at 371 ms, exit 0 at 360 ms
```

### A.5 S5, limits and memory

**Answer.** With `max_frame_size` and `max_message_size` of 16 KiB, 16,384 bytes pass and 16,385 do not, and neither does a 24 KiB message made of three 8 KiB frames. But tungstenite answers a frame or message over the limit with `Error::Capacity` and sends nothing: the gateway has to send `Close(1009)` itself, and to tell a capacity error from the others it needs tungstenite's own error type (axum wraps it in `axum::Error`; `into_inner()` then `downcast_ref::<tungstenite::Error>()`). So the realtime adapter depends on tungstenite, directly or through tokio-tungstenite (see A.9).

Memory: tungstenite allocates the read buffer eagerly and zero-fills its whole capacity before each read (`FrameCodec::read_in`), so every idle socket holds its full read buffer in resident memory. With the 4 KiB buffer, 10,000 idle sockets cost 63.5 MiB over the process's 4.2 MiB at rest, about 6.5 KiB each: "tens of megabytes", as spec §6.7 says. With tungstenite's default of 128 KiB they cost 1.18 GiB.

**Evidence** (`gw-client --then oversize`; `scripts/s5-mem.sh`; RSS read with `ps -o rss=` 3 s after the last socket opened):

```
one text frame of 16,384 bytes (the limit): echo of 16384 bytes
one text frame of 16,385 bytes: Close(1009, "frame too large")
one binary frame of 20 KiB: Close(1009, "frame too large")
a text message of 3 frames of 8 KiB (each frame under the limit, 24 KiB in all): Close(1009, "frame too large")
```

| Read buffer | Idle sockets | Server RSS | Per socket over the 4.2 MiB at rest |
| --- | --- | --- | --- |
| 4 KiB | 1,000 | 12.2 MiB | 8.2 KiB |
| 4 KiB | 10,000 | 67.7 MiB | 6.5 KiB |
| 128 KiB (default) | 1,000 | 133.7 MiB | 132 KiB |
| 128 KiB (default) | 10,000 | 1,208.7 MiB | 123 KiB |

The client process, with its own 4 KiB buffers, held 10,000 sockets in 64 MiB; at the default it would cost as much as the server.

### A.6 S6, events in the document

**Answer.** utoipa 6 gives a `oneOf` with a `discriminator` only for an enum with `#[serde(untagged)]` whose variants each wrap one `ToSchema` type, with `#[schema(discriminator(property_name = "type", mapping(…)))]`: each event is its own struct with `id`, `type`, `ts` and `data`, and its `type` a one-value enum (`{"enum":["ready"],"type":"string"}`). Serde writes such a value exactly as the envelope of ADR-0011. A serde internally tagged enum (`#[serde(tag = "type")]`) gives a `oneOf` of inline objects, each with its own one-value `type`, and no discriminator; utoipa refuses a discriminator on it at compile time. `ToSchema::schemas` and `PartialSchema::schema` give every schema to add; a builder method adds them to `components` and `x-realtime` to the root, after the routes are nested; `metadata_problems` stays empty and `x-common-error-codes` stays.

**Evidence** (`probes/docs/src/bin/s6.rs`; the builder method was in the patch to the HTTP adapter):

```
schemas gathered: ["ReadyEvent", "ErrorEvent", "TickEvent", "ReadyType", "ReadyData", "ErrorType", "ErrorData",
                   "TickType", "TickData", "RealtimeEvent", "ClientFrame"]
metadata_problems: []
root keys: ["components", "info", "openapi", "paths", "x-common-error-codes", "x-realtime"]
RealtimeEvent = { "discriminator": { "mapping": { "error": "#/components/schemas/ErrorEvent",
  "ready": "#/components/schemas/ReadyEvent", "tick": "#/components/schemas/TickEvent" }, "propertyName": "type" },
  "oneOf": [ { "$ref": "#/components/schemas/ReadyEvent" }, { "$ref": … ErrorEvent }, { "$ref": … TickEvent } ] }
ClientFrame = { "oneOf": [ { "properties": { "lastEventId": {"type": ["string","null"]}, "token": {…},
  "type": {"enum": ["auth"], "type": "string"} }, "required": ["token","type"], … }, … ] }    (no discriminator)
a ready event as serde writes it: {"id":"1795887454982-0","type":"ready","ts":"2026-11-28T17:00:00Z","data":{"expiresAt":"…"}}

#[serde(tag = "type")] with #[schema(discriminator = "type")]:
error: Found discriminator in not discriminator supported context
       help = `discriminator` is only supported on enums with `#[serde(untagged)]` having unnamed field variants
              with single reference field.
```

`components.schemas` is a map: adding an event schema whose name a route already uses would replace it silently, so the builder method of Task 2 should refuse a name it already holds, as `ApiRouter` does. For client frames, which the server reads, the internally tagged shape is the one to deserialize (an untagged enum's errors name no variant).

### A.7 S7, the container

**Answer.** Valkey 9.2.1 prints `Ready to accept connections tcp` on standard output (nothing on standard error); `WaitFor::message_on_stdout` of that line is enough. A container is ready 85 to 100 ms after `start()` is called (image pulled). Without arguments the image keeps the default `save 3600 1 300 100 60 10000`, so persistence is off only with `valkey-server --save "" --appendonly no`; the entrypoint (`tini -- docker-entrypoint.sh`) runs that command as given. The image declares no volume, `/data` stays empty after a write, and testcontainers removes the container (with `v=true`) on drop, leaving no volume.

Docker gives a published container port a new random host port at every restart, stop and start, or kill and start. A test that restarts Valkey (S1) must pin the host port, or the client's URL points nowhere after the restart.

**Evidence** (`probes/valkey/src/lib.rs`, `src/bin/s7.rs`):

```
start-to-ready over 6 starts: min 85.297458ms, median 92.854459ms, max 100.033583ms
PING -> PONG; CONFIG GET save -> {"save": ""}; appendonly -> {"appendonly": "no"}
HELLO (RESP3 map) -> server valkey, version 9.2.1, proto 3, mode standalone, modules [lua]
INFO persistence: rdb_saves:0, aof_enabled:0;  ls -la /data after a write: total 8 (. and .. only)
7:M 28 Nov 2026 17:31:53.280 * Server initialized
7:M 28 Nov 2026 17:31:53.280 * Ready to accept connections tcp
labels: {"barras-spike":"1","org.opencontainers.image.source":"https://github.com/valkey-io/valkey",
         "org.testcontainers.managed-by":"testcontainers"}
round 1..6: container left after drop: ""; docker volumes before 23, after 23
plain container: CONFIG GET save -> 3600 1 300 100 60 10000
$ docker port <id>   (published as 127.0.0.1::6379)
before: 127.0.0.1:59850; after restart: 59852; after stop/start: 59854; after kill/start: 59856
```

### A.8 S8, the load harness

**Answer.** On this machine a Rust client opens 10,000 sockets to a local server in about 0.18 s, ramped, and the server holds them in 68 MiB.

- **Open files:** `rlimit::increase_nofile_limit(u64::MAX)` raises the soft limit through a safe API, in a crate under `unsafe_code = "forbid"`. Started under `ulimit -n 256`, both processes went to 61,440: macOS caps it at `kern.maxfilesperproc` (and lowers a larger inherited soft limit to it).
- **Ramp:** `kern.ipc.somaxconn` is 128 here, which caps tokio's backlog of 1,024. With every handshake started at once, 845 of 10,000 were reset by the peer; with at most 64 to 1,024 handshakes in flight none failed; 2,048 lost 47. A semaphore of 64 to 256 is safe.
- **Ephemeral ports:** 49152 to 65535, 16,384 ports to one server address and port, and macOS lets a process bind no loopback address but 127.0.0.1 (`127.0.0.2: Can't assign requested address`; an alias needs sudo). TIME_WAIT lasts 30 s (`net.inet.tcp.msl` 15,000 ms) on the side that closes first. When the client closes first, a second run within 30 s fails: 3,641 `AddrNotAvailable`. When the server closes first (SIGTERM, `Close(1001)`), the TIME_WAIT sits on the server's port and the client's ports are free at once.
- **What a GitHub ubuntu runner allows:** not measured here; the nightly workflow's first run prints it, as planned.

**Evidence** (`scripts/s4.sh`, `scripts/s5-mem.sh`; the client keeps 4 KiB buffers too):

```
$ (ulimit -n 256; s4.sh 10000 yes 10000)
server: READY … nofile=256->61440 …
client … open-files limit 256 -> 61440
OPENED 9155/10000 in 456.608542ms with at most 10000 handshakes in flight;
  failures: {"handshake: IO error: Connection reset by peer (os error 54)": 845}
$ (ulimit -n 256; s4.sh 10000 yes 64)
OPENED 10000/10000 in 180.845916ms with at most 64 handshakes in flight; failures: {}
TIME_WAIT now: 19155, on the server port: 10000 50870
ramp 128: 185 ms; 256: 205 ms; 512: 223 ms; 1024: 237 ms, all 10000/10000;
ramp 2048: OPENED 9953/10000 in 340 ms, 47 reset by peer
two runs where the client closes first, back to back:
  run 1: OPENED 10000/10000 in 182.005625ms; TIME_WAIT sockets after the run: 12552
  run 2: OPENED 6343/10000 in 3.493042167s; failures: {"connect: AddrNotAvailable": 3641,
         "handshake: IO error: Connection reset by peer (os error 54)": 16}
sysctl: kern.ipc.somaxconn 128, kern.maxfiles 122880, kern.maxfilesperproc 61440,
        net.inet.ip.portrange 49152-65535, net.inet.tcp.msl 15000
```

On Linux every 127.0.0.0/8 address is on `lo`, so a client there can spread its sockets over several source addresses; that is not testable here.

### A.9 S9, the dependency tree

**Answer.** On a fresh copy of BAR-4 with `redis` 1.8.3 (the four features) in the redis adapter and the testkit, axum's `ws`, `tokio-util` (`rt`) and `tungstenite` (no default features, for its error type) in the realtime adapter, and `tokio-tungstenite` 0.29 (`handshake`) in the testkit:

- `cargo deny --locked check` fails only on licences: `xxhash-rust` 0.8.21, under redis, is `BSL-1.0`. With `BSL-1.0` allowed it passes: `advisories ok, bans ok, licenses ok, sources ok`. Thirteen crates join the lock: arc-swap, arcstr, async-lock, backon, combine, data-encoding, event-listener-strategy, redis, sha1, sha1_smol, tokio-tungstenite, tungstenite, xxhash-rust; their licences are MIT, Apache-2.0, BSD-3-Clause and BSL-1.0. New duplicate warnings: rand, rand_core, getrandom and r-efi (tungstenite takes rand 0.9).
- The bans: `tokio-tungstenite` with `axum`, `barras-testkit` and, if it takes it directly, `barras-adapter-realtime` as wrappers; `tungstenite` with `tokio-tungstenite` and `barras-adapter-realtime`. With them `bans ok`, and `barras-api` taking `tokio-tungstenite` fails with `error[banned]`. If the adapter reaches tungstenite's error through tokio-tungstenite's re-export instead, the spec's wrapper list holds as written and only `tokio-tungstenite` wraps `tungstenite`. tokio-tungstenite 0.30.0 exists, but axum 0.8.9 takes 0.29: the testkit must stay on 0.29.
- `just hakari-check` fails before `just hakari` (the generated crate is stale), and passes after it. But `just hakari` then puts `axum = { default-features = false, features = ["http1", "matched-path", "ws"] }` into `crates/workspace-hack`, since two members now take axum with different features, and `cargo deny` fails: `error[banned]: crate 'axum = 0.8.9' is explicitly banned`, `direct parent 'workspace-hack' … was not marked as a wrapper`. Listing `{ name = "axum" }` under `third-party` in `[traversal-excludes]` of `.config/hakari.toml`, as `hyper` already is, fixes it: after `just hakari` the generated crate gains `event-listener`, `futures-channel` (`sink`), `futures-util` with its default features, `serde_core` (`std`, `result`) and `tokio-util` (`codec`, `io`, `rt`), and `just hakari-check` (release graph included), `cargo deny --locked check` and `just check-arch` all pass.

**Evidence** (the fresh copy of S9; `TMPDIR` inside the scratch folder for the release-graph copy):

```
$ cargo deny --locked check                   # before the policy change
error[rejected]: failed to satisfy license requirements
   ┌─ …/xxhash-rust-0.8.21/Cargo.toml:42:12   license = "BSL-1.0"   rejected: license is not explicitly allowed
   ├ xxhash-rust v0.8.21 └── redis v1.8.3
advisories ok, bans ok, licenses FAILED, sources ok
$ cargo deny --locked check                   # BSL-1.0 allowed, the two bans added
advisories ok, bans ok, licenses ok, sources ok
$ just hakari && cargo deny --locked check
error[banned]: crate 'axum = 0.8.9' is explicitly banned
warning[unmatched-wrapper]: direct parent 'workspace-hack = 0.1.0' of banned crate 'axum = 0.8.9' was not marked as a wrapper
advisories ok, bans FAILED, licenses ok, sources ok
$ # { name = "axum" } under third-party in [traversal-excludes]
$ just hakari && just hakari-check && cargo deny --locked check && just check-arch
cargo hakari verify -> info: workspace-hack works correctly; just _hack-release-graph -> exit 0
advisories ok, bans ok, licenses ok, sources ok
bans ok; cargo xtask check-arch -> exit 0
```

The plan's Task 3 ("bans for `tokio-tungstenite` and `tungstenite`; `just hakari`") needs that line in `.config/hakari.toml` too, and the bans' wrappers depend on how the realtime adapter reaches tungstenite's error type (A.5). Task 3 now holds both.
