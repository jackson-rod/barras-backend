# BAR-113: A restartable test container never loses its port

Date: 2026-12-22. Status: the owner asked for this fix on 2026-12-22, before this spec was written, and reviews both in one pull request.

Ticket: BAR-113 (F-27), <https://trello.com/c/HxfRlcYR>. Changes `barras-testkit`, its tests and docs alone: no code that ships, no ADR.

**Call** marks a decision of this spec that the owner has not confirmed one by one; merging the pull request accepts them.

## 1. Intent

A test that stops Valkey and starts it again needs a container that keeps its port, so the testkit picks the port, where every other container takes one from Docker. Twice on 2026-12-22 something else took that port first, and a test failed that had nothing to do with the change under review:

- in CI, `a_fanout_taken_while_valkey_is_down_subscribes_once_it_is_up`, on a pull request that does not touch it: `Bind for 127.0.0.1:33153 failed: port is already allocated`. nextest stops at the first failure, so 1,967 of 3,776 tests did not run. The same commit passed when CI ran again;
- on a Mac, `while_valkey_is_down_no_code_is_sent_or_weighed_and_a_session_still_refreshes`, the same way.

After this ticket such a container takes a port that nothing is given by itself, and tries another when a port is taken all the same.

## 2. The cause

`start_restartable()` took its port from `closed_port()`, which asks the system for any free port and closes it. The system answers from the ports it hands out to whoever names none: 32768 to 60999 on Linux, 49152 to 65535 on macOS. Docker picks the ports of the other containers from the same kind of range, and the tests start many at once. So the port could go to another container in two windows:

- between `closed_port()` and the moment Docker publishes it, which is what failed;
- between `stop()` and `start_again()`, when the port is free and the test still needs it.

## 3. Design

### 3.1 A port outside the ranges handed out (**Call**)

`restart_port()` answers a free port from 20000 to 29999, below both ranges, starting its search at random. Neither the system nor Docker gives such a port to anyone who does not name it. That closes both windows to every other container, and leaves two tests that pick the same port at the same moment, or a program set to listen there.

### 3.2 Another port when one is taken (**Call**)

`start_restartable()` tries at most five ports. It goes on to the next only when Docker says that the port is held, by a container (`port is already allocated`) or by a process (`address already in use`). Any other failure fails the test at once, with its message.

Docker creates a container before it finds its port taken, and testcontainers fails before it holds one to remove. So such a container has a name of the testkit's, `barras-test-<process>-<port>`, by which a failed start removes it.

### 3.3 Not chosen (**Call**)

- **Try again and nothing else.** It leaves the second window open: a container that starts again cannot change its port.
- **A relay that holds the port while Valkey is stopped.** It would accept connections that a stopped server refuses, and the tests are about that refusal.
- **Run a failed test again.** nextest can; it would hide the next real fault too.

`closed_port()` stays as it is, for the tests that need a port where nothing listens.

## 4. Tests

| Check | Where |
| --- | --- |
| With its first port held, a restartable container starts on the next, and leaves no container behind | `crates/testkit/tests/int_valkey.rs` |
| Both of Docker's sentences lead to the next port; any other failure is not tried again; the last failure is answered when every port is taken | `crates/testkit/src/container.rs` |
| The port is free and below those the system hands out | `crates/testkit/src/restart_port.rs` |

## 5. Risks

- **Docker rewords its answer.** The next port is then not tried, and the test fails with Docker's words, as before this ticket. The `int_` test of section 4 fails too, and says why.
- **A machine set to hand out ports from below 30000.** The first window is still covered by 3.2; the second would be open again.
