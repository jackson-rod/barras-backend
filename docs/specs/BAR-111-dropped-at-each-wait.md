# BAR-111: The tests that drop a call at each of its waits stop failing at random

Date: 2026-12-20. Status: the owner asked for this fix on 2026-12-20, before this spec was written, and reviews both in one pull request.

Ticket: BAR-111 (F-26), <https://trello.com/c/l700d9CZ>. Depends on BAR-109, merged into `develop` at `63759c5`. Changes tests, `barras-testkit` and docs alone: no code that ships, no ADR.

**Call** marks a decision of this spec that the owner has not confirmed one by one; merging the pull request accepts them.

## 1. Intent

Two tests drop a call to Postgres at its first wait, then at its second, and so on until it finishes, and check after each drop that the connection is fit for the next person:

- `a_read_dropped_wherever_it_waits_leaves_its_connection_fit_for_a_write`, Home's read (`crates/adapters/postgres/tests/int_dashboard.rs:465`);
- `a_write_dropped_wherever_it_waits_never_takes_the_next_one_with_it`, a write (`crates/adapters/postgres/tests/int_dropped_transaction.rs:48`).

Each ends with a bound on the count of waits: below it, the test did not drop the call at every round trip it makes. The first one failed in CI on a pull request that changes docs alone (run 50609067968, job `test`), and the bound is what fails when the fault is reproduced. A check that fails at random blocks work that has nothing to do with it, and teaches people to run it again instead of reading it.

After this ticket each round trip waits, whatever the machine, and the bound counts them all, so it always holds and every round trip is dropped at, every time.

## 2. The cause

sqlx reads an answer by trying the socket first, and waits only when nothing is there (`sqlx-core` 0.9.1, `src/net/socket/mod.rs:76-80`). Postgres works while the test does. When its answer arrives between the moment sqlx sends the question and the moment it reads, that round trip has no wait, and the count of waits comes out lower.

On a machine with free CPUs the test always reads first. On one short of CPU, as CI's can be, the system may run Postgres first.

Measured on Linux, arm64, a debug build without coverage, the tests and Postgres sharing one CPU, 150 runs of each. Before is each test as BAR-109 left it; after is this change, the bounds of 3.2 included:

| Test | Before: finished at wait (runs) | Failures | After: finished at wait (runs) | Failures |
| --- | --- | --- | --- | --- |
| Home's read | 2 (1), 4 (2), 5 (18), 6 (74), 7 (50), 8 (4), 9 (1) | 95 | 13 (150) | 0 |
| The write | 5 (1), 6 (5), 7 (13), 8 (25), 9 (35), 10 (25), 11 (46) | 1 | 11 (150) | 0 |

The relay is what does it: the changed tests, sent straight to Postgres, fail 48 and 84 times of 150.

Every failure was the bound's. No run found a write refused or lost, so the fault that BAR-109 fixed is not back.

Not known: the message CI printed. Its log was seen only as far as the test's name, so that the bound is what failed there is very likely, and not proven.

## 3. Design

### 3.1 A relay on the test's own thread (**Call**)

`PostgresContainer::same_thread_url()` of `barras-testkit` is the container's URL through a small relay: a tokio task that takes the connection on a port of `127.0.0.1` and copies its bytes to and from the container.

`#[tokio::test]` runs everything on one thread. So while sqlx sends and then reads, the relay cannot move a byte: the question leaves only once the test waits, and the answer comes only after. Each round trip waits at least once, by construction and not by speed.

- It promises a lower bound, not a count: how many times a call waits can still vary, since an answer may arrive in one piece or in two. The tests' bounds are lower bounds too (3.2).
- On a runtime of several threads the relay would run beside the test and promise nothing, so it refuses to start there.
- The pool under test goes through it, so the dropped call and the write that follows it on the same connection do. The migrations, the fixtures and the reading back go straight to the container.

### 3.2 The bounds count every round trip (**Call**)

The bounds BAR-109 set, `waits > 6` for the read and `waits > 5` for the write, counted one round trip for each statement. There are more. The pool checks a connection before it lends it, and a statement new to a connection is prepared first and run after, each a round trip:

| Call | Round trips | Bound |
| --- | --- | --- |
| Home's read | 11: the check, `BEGIN`, four statements twice, `COMMIT` | `waits > 11` |
| The write | 9: the check, `BEGIN`, three statements twice, `COMMIT` | `waits > 9` |

Home's test also kept one pool for all its drops. The statements an earlier read had prepared stayed on the connection, so the later reads made fewer round trips than the first, and a run could finish without ever dropping one at its `COMMIT`. It now takes a new pool for each wait, as the write's test does, with its connection opened before the count starts.

### 3.3 Not chosen (**Call**)

- **Lower the bound, or drop it.** The runs that count fewer waits also drop the call at fewer places. The bound is right to fail them: without it, a run that tests almost nothing passes.
- **Run a failed test again.** nextest can; it would hide this and the next real fault alike.
- **Slow the answers down**, by a pause in the relay or in the database. It makes the fault rarer, not impossible, and every run slower.

## 4. Tests

| Check | Where | Fails without the change because |
| --- | --- | --- |
| A server's answer, and even the question to it, does not move while the test holds its thread; both do once it waits | `crates/testkit/src/same_thread_relay.rs` | straight to the server, the question arrives in the meantime |
| A runtime of several threads is refused | the same file | nothing refuses it |
| The two tests of section 1, with the bounds of 3.2 | `crates/adapters/postgres/tests/` | the table of section 2 |
| The same two on sqlx 0.9.0, by hand | a throwaway copy | they must still fail there, on the fault of BAR-109, and do |

## 5. Docs

`docs/standards/testing.md` and `CLAUDE.md` name `same_thread_url()` and say when a test needs it. `docs/backlog/work-plan.md` gains the row of BAR-111, F-26, and the one it lacked of BAR-110, F-25, a ticket of docs alone.

## 6. Done when

- A test of the relay shows that an answer never arrives without a wait.
- The two tests pass 150 times each in Linux on one CPU.
- `just verify` is green locally and in CI.

## 7. Risks

- **A later test that counts waits and goes straight to the container** fails at random again. The doc of `same_thread_url()` and the testing standard say so; no check enforces it.
