# BAR-109: A dropped request never leaves a transaction open

Date: 2026-12-20. Status: approved by the owner on 2026-12-20.

Ticket: BAR-109 (F-24), <https://trello.com/c/BXWosHHD>. Depends on BAR-26, merged into `develop` at `4655cc4`, whose plan found the fault (S2). Touches [ADR-0007](../adr/0007-data-access.md), [ADR-0030](../adr/0030-database-foundation.md) and [ADR-0036](../adr/0036-tls-to-the-data-stores-and-the-clients-address.md), and changes none of their Decisions.

**Decided** marks what the owner said. **Call** marks a decision of this spec that the owner has not confirmed one by one; approving the spec accepts them.

## 1. Intent

Seventeen writes open their transaction with `Pool::begin`. With sqlx 0.9.0, a request dropped while Postgres has not yet answered its `BEGIN` gives its connection back to the pool with the transaction still open. The next person whose request takes that connection can be told that a change was saved when it was not.

sqlx 0.9.1, published on 2026-11-18, fixes this in the library. This ticket takes it, so the seventeen writes stay as they are, and closes the one door the new version opens: an environment variable that now wins over the URL and can send a connection to another server.

After this ticket:

- A request dropped at any moment leaves no transaction open behind it, whichever write it was.
- A test proves it: it fails on sqlx 0.9.0 and passes on 0.9.1.
- Home opens its transaction as every other use does, without the workaround of BAR-26.
- A binary whose environment sets an address for Postgres besides its URL refuses to start, and says why.

## 2. Scope

In scope, each with its section:

1. sqlx and sqlx-cli go from 0.9.0 to 0.9.1 together (3.1, 3.2).
2. The helper `begin_with` and its rule go (3.3).
3. `PGHOSTADDR` is refused (3.4).
4. The regression test (3.5).
5. The reason for refusing an IPv6 address in brackets, which the new version makes false (3.6).
6. Docs (section 6).

Not in this ticket: any change to the seventeen writes, to a route, to `openapi.json`, to a migration or to a query; the pools' settings; accepting an IPv6 address in brackets; the other `PG*` variables, whose handling does not change.

## 3. Decisions

**Found, on `develop` at `4655cc4`.** In sqlx 0.9.0, `begin` waits for the answer to `BEGIN` and only then counts the transaction as open; the guard that rolls back on a drop reads that count, so a drop during the wait rolls back nothing. The seventeen calls are all `self.pool.begin()`, on the primary pool, under `crates/adapters/postgres/src/`:

| File | Lines |
| --- | --- |
| `settings/onboarding_repository.rs` | 90, 105, 126 |
| `identity/session_repository.rs` | 43 |
| `identity/account_repository.rs` | 48, 61, 101 |
| `identity/passkey_repository.rs` | 82, 133 |
| `capital/account_repository.rs` | 70, 118, 149 |
| `capital/investment_repository.rs` | 83, 135, 164, 188, 232 |

The victim is a write that opens no transaction of its own: `set_details` (`identity/account_repository.rs:86`), the sign-out (`identity/session_repository.rs:81`), and the currency, the language and the tour (`settings/settings_repository.rs:74`, `:99`, `:124`). A request is dropped when it reaches its 5 seconds (`crates/adapters/http/src/middleware/timeout.rs:29`) or when the app closes its connection.

A spike ran one write, `mark_named`, on a real Postgres and a pool of one connection, dropped it at each of its waits in turn, and then used the connection again:

| Case | sqlx 0.9.0 | sqlx 0.9.1, the same code |
| --- | --- | --- |
| Dropped at its third wait, then a change of currency | answers as saved; no other connection sees it, and it is lost when the connection closes | saved |
| Dropped at any wait, then a write with a transaction of its own | saved | saved |
| Home without its helper, dropped at its second wait, then a write | the write fails, SQLSTATE 25006 | saved |
| `PGHOSTADDR=127.0.0.2` in the environment | no effect: the URL's host wins | **every connection goes to that address, whatever host the URL names** |

On 0.9.0 the open transaction does more harm while it lasts: a write of the same row from another connection failed after 5 seconds with `SETTINGS_UNAVAILABLE`, and after one failed statement inside it every later one was refused with SQLSTATE 25P02, the readiness probe's included. The pools are set to close a connection after 30 minutes at most (`pools.rs:18`). The fault was found by reading the code, not from a report of lost data.

### 3.1 sqlx goes to 0.9.1, and the seventeen writes do not change (**Call**)

- `Cargo.toml` asks for `0.9.1`, not only the lock file, so that no resolution goes back to 0.9.0.
- The card's first idea was to move the seventeen calls to BAR-26's helper. The library's own fix covers them, Home, and every transaction written later, with no rule to remember.
- What the upgrade changes was tried on this repository: seven sqlx crates move; `libredox`, `objc2-core-foundation` and `objc2-system-configuration` come in; `sha2` 0.10.9 goes out; `just hakari` adds one line to the generated crate. `cargo deny check`, `just hakari-check` and `just lint` pass, `just test` passes, and `just test-int` passes its 477 tests.
- 0.9.1 also fixes a count in the pool that could keep its maintenance task spinning, and turns a date out of range into an error where 0.9.0 panicked.
- Not chosen: the helper in seventeen places plus a clippy ban on `Pool::begin`. It works, and it costs a spawned task per write and a rule of ours for a fault the library no longer has.
- Not chosen: staying on 0.9.0 until a later ticket. The fault loses a person's change without a trace.

### 3.2 sqlx-cli moves with it (**Call**)

sqlx-cli writes the metadata in `.sqlx/` that the library reads, so both keep one version: `justfile:21` and `.github/workflows/ci.yml:71`. Everyone runs `just setup` again, as `README.md:30` says.

`CONTRIBUTING.md` and ADR-0030 ask for an audit of the lock file sqlx-cli was published with. The audit of the lock of 0.9.1 was done on 2026-12-20 with `cargo deny check`, under our `deny.toml`. That file turns every feature on, so the report covers the whole lock; `cargo tree` with the features we install (`postgres`, `sqlx-toml`) tells which crates we build. Of those, it names:

| Finding | Crate | Why it is accepted |
| --- | --- | --- |
| RUSTSEC-2026-0385, a timing flaw | `ctutils` 0.4.3 | Accepted already for 0.9.0: it connects to the throwaway database and the local one alone |
| RUSTSEC-2026-0592, a stack overflow in `Url::origin()` | `url` 2.5.8 | Neither sqlx-cli nor the sqlx crates it builds on for Postgres call that function. The binaries take 2.5.9, which has the fix |
| RUSTSEC-2026-0649, -0650 and -0659, in reading JSON | `serde_json` 1.0.154 | It reads cargo's output and `.sqlx/`. The worst a pull request can do is fail its own check. The binaries take 1.0.157, which has the fixes |
| RUSTSEC-2026-0486, unsound | `rustix` 1.1.5 | In the functions for extended attributes; it comes in to read the terminal's size |
| Unmaintained | `backoff`, `instant`, `chrono` | The first two accepted already for 0.9.0; `chrono` names the migration files |
| Yanked | `pin-project-lite` 0.2.17, `serde`, `serde_core` and `serde_derive` 1.0.229 | No advisory names them |

The lock also holds `rsa`, `libsqlite3-sys` and `crypto-bigint` with advisories, and `webpki-roots` under a licence our list refuses. Our features build none of them. The sources pass. The bans fail, as they must: they forbid sqlx outside the Postgres adapter, a rule for our workspace and not for a tool.

- Not chosen: leaving sqlx-cli at 0.9.0. Its own lock has accepted advisories too, and two versions would write and read the same metadata.

### 3.3 The helper `begin_with` goes (**Call**)

- `crates/adapters/postgres/src/transaction.rs` is deleted, and Home, its one caller (`capital/dashboard_repository.rs:60`), opens its transaction with the pool's own `begin_with` and the same statement.
- The rule of `CLAUDE.md:403`, that a new transaction goes through the helper, goes with it.
- Home's test, which drops the read wherever it waits (`tests/int_dashboard.rs:481`), stays as it is. Without the helper it fails on 0.9.0 and passes on 0.9.1, so it now guards the library's fix for this way of opening a transaction.
- Not chosen: keeping the helper as a second guard. Two ways to open a transaction need a rule that says which, and the tests guard the fault itself.

### 3.4 `PGHOSTADDR` is refused (**Call**)

sqlx 0.9.0 reads the variable `PGHOSTADDR` as a default for the host, which the host of our URLs always replaces. 0.9.1 keeps it apart and connects to it in place of the host the URL names, with no way to clear it. It is the only such change: the calls that read the environment name the same variables in both versions of `sqlx`, `sqlx-core`, `sqlx-postgres` and the two macro crates, compared in their sources, and the defaults built from the other `PG*` variables are the same. ADR-0030 wants the URL alone to say where the database is. It matters most for `barras-api seed` and `reset`, whose guard approves the host it reads in the URL (`guard.rs:49`); `reset` drops a database. Today a second check, which asks the server itself whether it is the local one, still stands behind it.

- `DatabaseUrl::parse` refuses every URL while sqlx takes an address from the environment, with a new `UrlProblem` whose sentence names `PGHOSTADDR` and never its value. Every way to a database goes through it: both binaries, `migrate`, `seed` and `reset`.
- It asks sqlx, not the environment: it takes sqlx's own defaults, with a fixed, harmless host and user, and looks for `hostaddr` in the URL sqlx writes back. So only `barras-bootstrap` goes on reading the environment (ADR-0016), and the check sees exactly what sqlx would use. A value that is empty or not an address, which sqlx ignores, is ignored here too.
- The binaries report a refused URL by its variable and what is expected, without the adapter's reason (`apps/api/src/config.rs:330`, `apps/ingest/src/config.rs:102`). So that text gains "and with PGHOSTADDR unset" in both; otherwise a correct URL would be refused with no hint of the cause.
- No recipe of the `justfile` takes `PGHOSTADDR` from the shell, by one `unexport` line for all of them, since sqlx-cli has no such check.
- Not chosen: ignoring the variable, as 0.9.0 did. sqlx offers no way to do it.
- Not chosen: a note that no environment of ours sets it, as for `PGSSLCERT`. That one breaks a connection; this one can move it to another database in silence.

### 3.5 The regression test (**Call**)

- A new `int_` test of the Postgres adapter: on a pool of one connection, it drops `mark_named` at its first wait, then at its second, and so on until it finishes. After each drop it changes the currency on the same pool, and reads it from another connection.
- The write after the drop opens no transaction of its own. One that does hides the fault, as the table of section 3 shows.
- It fails if the write never waited, so that it cannot pass by testing nothing.
- One write stands for the seventeen: they all make the same call. Home's test covers the other way to open a transaction.
- The function that drops a future at a given wait moves from `int_dashboard.rs` to `barras-testkit`, for both tests. It needs the standard library alone.

### 3.6 An IPv6 address in brackets stays refused, for another reason (**Call**)

`DatabaseUrl` refuses `[::1]` because, it says, sqlx 0.9 cannot connect to it. 0.9.1 can. The rule stays, since nothing of ours needs such a host and `localhost` reaches `::1`. Its comments and its sentence (`database_url.rs`, lines 37 and 141 and the `Display` of `UrlProblem`) stop blaming the driver.

## 4. Tests

| Check | Where | Fails today because |
| --- | --- | --- |
| A write dropped at each of its waits, then a change of currency, read from another connection | `crates/adapters/postgres/tests/`, a new `int_` file | on 0.9.0 the change is answered as saved and is not there |
| Home's read dropped at each of its waits, then a write | `int_dashboard.rs:481`, unchanged | it passes today thanks to the helper; without it, it fails on 0.9.0 |
| `barras-api` and `barras-ingest` with `PGHOSTADDR` set to an address stop before they open a socket, and the line names `PGHOSTADDR` and not its value | `apps/api/tests/e2e_process.rs`, `apps/ingest/tests/e2e_process.rs` | nothing refuses it |
| `barras-api migrate`, `seed` and `reset` with it set are refused before they connect | `apps/api/tests/e2e_database_commands.rs` | the same |
| With `PGHOSTADDR` empty, the binary starts | one of the same files | it passes today; it guards against refusing too much |
| The new `UrlProblem` has its sentence, which quotes nothing | `database_url.rs`, unit test | it does not exist |

A test cannot change its own environment without `unsafe`, so the refusal is tested through the real process, which takes its environment from the test.

## 5. Commands, CI and dependencies

- No new recipe and no new job. `just setup` and CI install sqlx-cli 0.9.1.
- `.sqlx/` is expected to stay as it is; `just db-check` says so or the change is committed.
- The licences of what comes in are on the list of `deny.toml`, which does not change.
- Not tried yet on 0.9.1, and due before the push: `just verify` whole, the doctests, the release build and its Linux images, and the installation of sqlx-cli 0.9.1.

## 6. Docs

- `CLAUDE.md`: the versions (line 56), the rule of the helper removed (403), `PGHOSTADDR` in the paragraph on the database URL (507).
- `README.md`: the version of sqlx-cli (line 20), and that `just setup` is due again since this ticket (line 30).
- `CONTRIBUTING.md:84` and ADR-0030: a pointer with the version and the result of the audit of 3.2, and another on `PGHOSTADDR` and the brackets. The Decision keeps its text.
- `docs/backlog/work-plan.md`: the row of BAR-109, F-24.
- The analyses and the plans already written keep the versions of their day.

## 7. Done when

- The regression test fails on sqlx 0.9.0 and passes on 0.9.1, both runs shown in the pull request.
- A test shows each binary refusing `PGHOSTADDR`.
- No code or rule mentions the helper `begin_with` of BAR-26, its plan aside.
- `just verify` is green locally and in CI.
- The work plan lists the ticket.

## 8. Decisions to record

No new ADR: the Decisions of ADR-0007, ADR-0030 and ADR-0036 stand. ADR-0030 gains the pointers of section 6.

## 9. Left to the plan

- The names of the test file, of the `UrlProblem` variant and of the testkit's function.
- The order of the commits, so that the regression test is seen to fail before the upgrade.

## 10. Risks

- **A month-old release.** 0.9.1 could bring a fault of its own. The whole integration suite passed on it, and going back is one commit, after which the new test fails and says why.
- **A variable that a later version of sqlx starts to read, or reads in another way.** The check of 3.4 knows `hostaddr` alone. Each change of sqlx's version compares how the two versions use the environment, as 3.4 did; the pointer in ADR-0030 says so.
- **The check leans on how sqlx writes its options back as a URL.** If a later version stops writing `hostaddr`, the process tests of section 4 fail.
