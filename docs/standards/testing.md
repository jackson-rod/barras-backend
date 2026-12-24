# Testing

Source: [ADR-0017](../adr/0017-definition-of-done.md), [ADR-0027](../adr/0027-test-tiers-and-coverage.md), [ADR-0030](../adr/0030-database-foundation.md) and [ADR-0033](../adr/0033-realtime-gateway-protocol-and-limits.md). Change the ADR and this file in the same pull request; if they disagree, the ADR wins.

This restates the foundation design, sections 9 and 6.14, the BAR-3 spec, section 9, and the BAR-4 spec, section 11.

## Tests per layer

A change is done only when the same pull request contains tests for every layer it touches:

- Domain types are tested directly.
- Use cases are tested with fake ports.
- Mappers round trip in both directions.
- Routes are tested through e2e against the real app.
- Every adapter to an outside system has a contract test.
- Errors are asserted by `code`, never by message.

## Tiers

A test target's file name decides its tier, so a new test has nothing to register (ADR-0027).

| Tier | Where | Runs in | Needs |
| --- | --- | --- | --- |
| Unit and in-process | `#[cfg(test)]` modules, and every test target under `tests/` not named below | `just test` | Nothing outside the process |
| e2e | `tests/e2e_*.rs`: a whole binary, its app in-process through the HTTP adapter's `TestClient`; its app in process, wired by `build_app` and served by `serve` on ports of `127.0.0.1`, through a real socket, as the realtime gateway's tests reach it; or its real process through the testkit's `BinaryCommand` | `just test-int` | Docker, for the tests that give the binary a database or Valkey |
| int | `tests/int_*.rs`: one adapter against a real outside system | `just test-int` | Docker: a throwaway Postgres 18 or Valkey 9 container per test |

- `just test` runs the doctests after the tests; nextest does not run them. It needs no Docker.
- An upgrade to a websocket happens only on a real socket: in process, axum answers 426 to `TestClient`. So the realtime gateway's `e2e_` tests serve the app in their own process with `serve`, on ports of `127.0.0.1` the system picks, and connect with the testkit's `WebSocketClient`; two such apps on one Valkey container stand for two nodes ([ADR-0033](../adr/0033-realtime-gateway-protocol-and-limits.md)).
- `just test-cov` runs every test of both tiers once, under coverage, then the thresholds. `just verify` and CI run it, and the doctests apart.
- `just test-int` and `just test-cov`, and so `just verify` and the `pre-push` hook, need Docker running.
- An adapter's tests that need its `testing` feature live in `src/tests/`, declared `#[cfg(test)] mod tests;`. Under `tests/` they would need a dependency of the adapter on itself, which `check-arch` refuses.
- A test still running after 30 seconds is reported as slow; after two minutes it is killed and fails under its own name (`.config/nextest.toml`).

## Containers

- A test that needs a database starts its own container with `PostgresContainer::start()` of `barras-testkit`: Postgres 18 from the image of the `postgres` service of `compose.yaml`, with `fsync` off, since its data never outlives it, the `cluster_name` of the local database, its port published on `127.0.0.1` alone, and an empty database `barras` that no other test touches. The test applies the migrations it needs, and reaches the database through `url()`.
- One container per test, never one shared: nextest runs every test in a process of its own, and a container held in a `static` would never be removed.
- Dropping the container removes it, also while a failed test unwinds; it must be dropped inside the tokio runtime that started it. testcontainers' `watchdog` removes it when the test is stopped with SIGTERM, as nextest does at its time limit, or with SIGINT. Only SIGKILL leaves one behind: the label `barras-test=1` finds it, and `barras-throwaway=1` the throwaway database of `just db-prepare` and `just db-check`.
- Docker not running fails the test with a sentence that says so. No test skips itself: that would hide a failure.
- A test that needs Valkey starts its own container with `ValkeyContainer::start()` of `barras-testkit`: Valkey 9 from the image and the command of the `valkey` service of `compose.yaml`, without persistence, its port published on `127.0.0.1` alone. `start_restartable()` keeps its port across `stop` and `start_again`: one that neither the system nor Docker hands out, and another when it is taken; `pause` and `unpause` freeze it, and `cli` runs `valkey-cli` inside it ([ADR-0032](../adr/0032-valkey-in-place-of-redis.md)). It is removed as a Postgres container is.
- No test reaches the local database or the local Valkey. Every URL a test connects to comes from a container it started; the testkit reads no environment variable, apart from the coverage profile its process helper hands on; and the process tests hand each binary its whole environment.
- `LoopbackRelay` of the testkit reaches a container through a port of `127.0.0.1`, as `ssh -L` would, and `PostgresContainer::start_as_another_server()` starts one without the local `cluster_name`. Together they stand for a server on another machine behind a port of this one, which `seed` and `reset` must refuse. `LoopbackRelay::start_alternating` sends each new connection to two containers in turn, as a proxy in front of several servers would, so that a run that asked only its first connection would act on the second server.
- A test that counts the waits of a call to Postgres, as `dropped_at_wait` does, connects through `PostgresContainer::same_thread_url()`, never `url()`. Straight to the container, an answer can be there before the driver reads, and that round trip then has no wait, often on a machine short of CPU. Through this relay, which runs on the test's own thread, each round trip waits at least once; how many times more still varies, so a test asserts a lower bound, which counts every round trip: the pool's check of the connection it lends, `BEGIN`, two for each statement new to the connection, prepared and then run, and `COMMIT`. It needs the one-thread runtime of `#[tokio::test]`, and refuses any other (BAR-111 spec).

## Coverage

**Call** (section 9; BAR-3 spec §9.4).

- At least 95% of the production lines of `crates/kernel` and of each crate under `crates/modules/`, each on its own.
- At least 85% of the production lines of the measured crates together.

How it is measured (ADR-0027):

- `just test-cov` runs every test once with cargo-llvm-cov, writing a fresh report, then `cargo xtask check-coverage` reads it with the sources. It prints each crate's figure, cut and not rounded, and fails under either bar, or when the kernel or a module crate has no figure.
- Production lines leave out every item marked exactly `#[cfg(test)]`, at any depth, with its attributes and doc comments. Test support under `#[cfg(any(test, feature = "…"))]` counts as production.
- Measured: the files under the `src/` of the kernel, the modules, the adapters, `crates/bootstrap`, `crates/xtask` and the apps. A binary that a process test starts is measured too.
- Not measured: `barras-testkit`, the generated `workspace-hack`, a crate's `tests/`, `benches/`, `examples/` and `build.rs`, and the doctests, which a stable toolchain cannot instrument.
- A source that holds a function body outside test code must appear in the report, so a crate whose tests never run fails.
- Test code is inline under `#[cfg(test)]`, in a `tests.rs` file, or under a `tests/` folder in `src/`. `check-coverage` refuses every shape that would hide code from the measure; `.claude/rules/coverage.md` lists them and ADR-0027 says why.
