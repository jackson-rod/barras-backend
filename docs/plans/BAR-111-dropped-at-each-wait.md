# BAR-111: The tests that drop a call at each of its waits stop failing at random, implementation plan

Date: 2026-12-20. Spec: [`docs/specs/BAR-111-dropped-at-each-wait.md`](../specs/BAR-111-dropped-at-each-wait.md). Branch: `test/BAR-111-dropped-at-each-wait`.

## Task 1: docs

The spec, this plan and the row of the work plan.

## Task 2: the relay (spec 3.1)

1. The two tests of `crates/testkit/src/same_thread_relay.rs`, seen to fail against a stand-in that returns the server's own port: the question reaches the server while the test holds its thread, and a runtime of several threads is taken.
2. `same_thread_relay(target) -> port`, private to the crate: it checks the runtime before it opens anything, listens on `127.0.0.1` alone, and sends without delay on both sides, as the driver and the server do.
3. `PostgresContainer::same_thread_url()`. tokio's `rt` joins the testkit's dependencies, and `rt-multi-thread` its dev-dependencies, for the runtime that is refused.
4. `docs/standards/testing.md` and `CLAUDE.md`.

## Task 3: the two tests go through it (spec 3.1, 3.2)

`int_dashboard.rs` and `int_dropped_transaction.rs` build the pools of the dropped calls from `same_thread_url()`. Home's test takes a new pool for each wait, its connection opened first, as the write's does. Each bound counts every round trip of its call (spec 3.2).

## Task 4: close

- By hand, in throwaway copies: both tests 150 times on one CPU in Linux, with the relay and without it; both once on sqlx 0.9.0, where they must fail.
- `just verify` and `just test-int`; one code review and one security audit of the branch; findings fixed or answered.
- Push through the hooks; the title `test(BAR-111): make the dropped-at-each-wait tests deterministic`.
