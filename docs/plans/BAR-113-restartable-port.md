# BAR-113 plan: a restartable test container never loses its port

Spec: [BAR-113](../specs/BAR-113-restartable-port.md).

1. A test that holds the first port, seen to fail as CI did.
2. `restart_port()`, and `start_at_the_first_free_port` in the testkit's `container.rs`, with their unit tests.
3. `ValkeyContainer::start_restartable()` on both; `start_restartable_at(ports)` for the test; the container of a failed start removed by its name.
4. `CLAUDE.md`, the testing standard and the work plan's row.
5. The tests that restart Valkey, repeated; then `just verify`.
