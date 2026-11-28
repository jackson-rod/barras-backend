# BAR-5: Valkey and the realtime gateway, implementation plan

Date: 2026-11-28. Spec: [`docs/specs/BAR-5-realtime-gateway.md`](../specs/BAR-5-realtime-gateway.md), approved by the owner on 2026-11-28. Branch: `feat/BAR-5-redis-realtime-gateway`.

The spec says what and why; this plan says in which order, with which tests, and what each task leaves behind. Where the plan and the spec disagree, the spec wins until a refinement below says otherwise.

## How the work runs

- The code starts once BAR-4 is merged into `develop`: `develop` is then merged into this branch, so that the code builds on BAR-4's testkit, `compose.yaml`, `Secret` and readiness. Until then only Task 0 runs, in a scratch copy of BAR-4's branch.
- Test first: each step writes the failing test, sees it fail for the right reason, then writes the code.
- Each task is built by a subagent and reviewed by `agent-skills:code-reviewer` before the next task builds on it. A task that touches CI, the hooks, the justfile's gates, `deny.toml`, the token verifier or the upgrade door is also reviewed by `agent-skills:security-auditor`. Findings are fixed, or answered with a reason. A whole-branch review closes the plan (Task 8).
- A subagent in a worktree of its own checks its base first (worktrees here start at the repository's first commit) and cannot commit: it stages its work, marks each commit with `git write-tree`, and hands back the diffs between marks as patches. The session applies them in order and commits each through the hooks. Finished worktrees are removed before `just test-cov` runs on the main checkout.
- Docker Desktop runs for Task 0 and from Task 3 on.
- Commits read `type(BAR-5): lower-case description`, go through the hooks, and carry no attribution (ADR-0018). Nothing is pushed until the owner says so.

## Refinements of the spec

None yet. A decision made during the work that changes what the spec says is numbered here, with where it is recorded.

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

## Task 1: The token verifier in `barras-kernel`

- Files: `crates/kernel/src/auth.rs` (new), `crates/kernel/src/lib.rs`.
- `AccessTokenVerifier` (synchronous), `Principal`, `AuthError` with `UNAUTHENTICATED` and `TOKEN_EXPIRED`; `RefuseEveryToken`; `FixedTokens` behind `testing`.
- Tests: the refusal of every token, the fake's mapping, expiry against a given time; the kernel stays at 100%.
- Commit: `feat(BAR-5): add the access token verifier port`.

## Task 2: The upgrade door, the events in the document and the 429 in `barras-adapter-http`

- The door of spec §4.4 at `/api/v1/realtime`, with the middleware of every route (S3); `TestClient`'s route guard knows it.
- The builder method that adds event schemas to `components` and `x-realtime` to the root (S6); `metadata_problems` fails a name in `x-realtime` that the document lacks.
- A bare 429 becomes the `RATE_LIMITED` envelope, keeping `Retry-After`.
- Tests first for each; `just openapi` when the document changes.
- Commits: `feat(BAR-5): serve one upgrade route beside the documented ones`, `feat(BAR-5): document realtime events in the openapi document`, `feat(BAR-5): answer 429 with its own code and retry-after`.

## Task 3: The Valkey adapter, its container and the local service

- **Workspace:** `redis` with the features of S9; BSL-1.0 in `deny.toml`'s allowlist with its reason; bans for `tokio-tungstenite` and `tungstenite`; `just hakari`.
- **`compose.yaml`:** the `valkey` service (spec §10), pinned by tag and digest, on `127.0.0.1:6380`, without persistence; `just db-up` and `db-down` start and stop both services.
- **`barras-adapter-redis`:** the client with its two connection managers; `EventLog`, `Fanout`, `LatestValues`, `RateLimiter`, the readiness check (spec §4.2, §7); the crate doc.
- **`barras-testkit`:** the Valkey container per test (S7), the image read from `compose.yaml`'s `valkey` service.
- **Tests:** `int_` targets against a container each: pub/sub back after a restart (S1); append, replay and the three resyncs (S2); the cache; the limiter's windows; the readiness check up and down, with a fixed sentence.
- Commits: one per part.

## Task 4: The gateway in `barras-adapter-realtime`

- The router and its ports (spec §4.3); the handshake, re-authentication and close 4401 (§6.2, §6.3); channels and their limits (§6.4); coalescing with the current quote first (§6.5); the queue, replay and resync (§6.6); pings, idle close and size limits (§6.7); malformed frames (§6.8); the close on shutdown (§6.9, S4); the metrics; the event and frame schemas (§8).
- Tests: unit tests for every rule above, with tokio's paused clock where time matters, and the gateway served on `127.0.0.1:0` with fake ports.
- Commits: one per part of the protocol.

## Task 5: `barras-api`: the setting, the wiring and the card's test

- `API_VALKEY_URL` (spec §5) in `ApiConfig` and `.env.example`; the Valkey client built lazily; the bridges from the gateway's ports to the adapter; `RefuseEveryToken`; the `valkey` probe, optional; the gateway's close alongside the HTTP drain.
- `e2e_` tests on a real socket, each with its containers and a fake verifier injected (spec §9): the card's publish, receive, reconnect and replay; resync; coalesced ticks; the binary refusing every token; close 1001 on SIGTERM; the 429 envelope.
- Commits: `feat(BAR-5): read the valkey setting`, `feat(BAR-5): wire the realtime gateway`, `test(BAR-5): publish, receive and replay across a reconnect`.

## Task 6: The load smoke, the commands and CI

- `just load-smoke` (S8): `barras-api` with Valkey, 10,000 connections ramped up and held, an event checked on a sample, resident memory recorded.
- A workflow on a schedule every night and on demand, with `contents: read`, that runs it and prints the runner's limits.
- CI's `test` job pulls the Valkey image through the registry mirror.
- Commits: `test(BAR-5): add the 10,000-connection load smoke`, `ci(BAR-5): run the load smoke every night`.

## Task 7: Docs

- ADR-0032 and ADR-0033 (spec §13), `Accepted`, with their rows in the index; pointers in ADR-0011, ADR-0024, ADR-0028 and ADR-0029; the design's §6.1 and §6.10 say Valkey.
- `CLAUDE.md`: Valkey, the realtime rules as built, the setting, the commands, the bans and the licence. `README.md`: Valkey in the tools and the local routine. `CONTRIBUTING.md`: the load smoke.
- Commit: `docs(BAR-5): record the realtime gateway`.

## Task 8: Whole-branch verification and review (gate)

- `just verify` from a clean clone, cold and warm; `just test-int`; the start time of a Valkey container.
- The card's "Done when": the `e2e_` test of Task 5; `just load-smoke` on the owner's machine, recorded here; the nightly workflow's first run, read once it exists.
- A whole-branch `agent-skills:code-reviewer` and `agent-skills:security-auditor`.
- The card to EN PRUEBA; stop for the owner's decision to push.

**Measurements** (Apple M4; budgets from ADR-0014):

| Measure | Result | Budget |
| --- | --- | --- |
| `just verify` from a clean clone, cold | to measure | 10 min |
| `just verify`, warm | to measure | 10 min |
| `just test-int`, warm | to measure | none |
| one Valkey container, start to ready | to measure | none |
| 10,000 connections: time to open, resident memory | to measure | one node |
| CI, pull request | read it from the first run | 10 min |
| CI, nightly load smoke | read it from the first run | none |

## Appendix A: what the spikes found

Filled by Task 0.
