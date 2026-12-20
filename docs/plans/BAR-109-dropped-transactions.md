# BAR-109: A dropped request never leaves a transaction open, implementation plan

Date: 2026-12-20. Spec: [`docs/specs/BAR-109-dropped-transactions.md`](../specs/BAR-109-dropped-transactions.md), approved by the owner on 2026-12-20. Branch: `fix/BAR-109-dropped-transactions`.

The spec says what and why; this plan says in which order, with which tests, and what each task leaves behind. Where the two disagree, the spec wins until a refinement below says otherwise.

## How the work runs

- Test first: each task writes the failing test, sees it fail for the reason the spec gives, then changes the code.
- One task, one commit, each green on its own. The regression test is run on sqlx 0.9.0 before the upgrade, its failure is kept for the pull request, and it is committed with the upgrade that makes it pass.
- Commits read `type(BAR-109): lower-case description`, go through the hooks, and carry no attribution (ADR-0018).

## Task 1: the testkit drops a future at a wait (spec 3.5)

`dropped_at_wait` moves from `crates/adapters/postgres/tests/int_dashboard.rs` to `crates/testkit/src/dropped_at_wait.rs`, unchanged, re-exported by the crate and named in its doc. `int_dashboard.rs` imports it, and its test does not change.

## Task 2: sqlx 0.9.1 (spec 3.1, 3.2, 3.5)

1. The test, in a new `crates/adapters/postgres/tests/int_dropped_transaction.rs`: `a_write_dropped_wherever_it_waits_never_takes_the_next_one_with_it`. A pool of one connection; `mark_named` dropped at its first wait, then at its second, until it finishes; after each drop, `set_display_currency` on the same pool, read back through a connection outside it. A person and a pool of their own per wait, so that nothing a drop left behind reaches the next. It asserts that the write waited at least three times: its opening, its statement and its `COMMIT`.
2. Run on 0.9.0: it fails at the third wait, the change answered as saved and not there. The output is kept.
3. `Cargo.toml` asks for `0.9.1`; `Cargo.lock` moves the sqlx crates and what they bring, nothing else; `just hakari`.
4. `justfile:21` and `.github/workflows/ci.yml:71` pin sqlx-cli 0.9.1, installed here with the same command. `just db-prepare` leaves `.sqlx/` as it is, or the change is committed.
5. The test passes, and so do the other `int_` tests of the adapter.

## Task 3: the helper goes (spec 3.3)

`crates/adapters/postgres/src/transaction.rs` and its `mod` are deleted; `capital/dashboard_repository.rs` opens with `self.pool.begin_with(ONE_MOMENT)`. The rule of `CLAUDE.md:403` goes in the same commit. Home's drop test passes unchanged.

## Task 4: `PGHOSTADDR` is refused (spec 3.4)

1. Tests first:
   - `apps/api/tests/e2e_process.rs` and `apps/ingest/tests/e2e_process.rs`: with `PGHOSTADDR` set to an address, the binary exits 1, names each of its database variables and `PGHOSTADDR`, never the address, and logs nothing, so it never listened. In `barras-api`'s alone, with it empty or not an address, the binary listens.
   - `apps/api/tests/e2e_database_commands.rs`: `migrate`, `seed` and `reset` are refused the same way, and a listener at the address the URL names receives no connection.
   - `database_url.rs`: the sentence of the new variant.
2. `UrlProblem::AddressInEnvironment`, and in `DatabaseUrl::parse` the question to sqlx, through options that hold a fixed host and user (refinement 1).
3. "and with PGHOSTADDR unset" in `EXPECTED` of both apps, and in the three tests that pin the text.
4. The `justfile` drops the variable from every recipe (refinement 2). Checked by hand: `just db-check` with `PGHOSTADDR` at an address where nothing answers passes.

## Task 5: the reason for refusing brackets (spec 3.6)

The doc of `parse`, the doc of `BracketedIpv6` and its sentence stop saying that the driver cannot connect. The unit test of the sentences changes first.

## Task 6: docs (spec 6)

`CLAUDE.md` (the setup row, the database URL), `README.md`, `CONTRIBUTING.md`, the pointers of ADR-0030, the row of the work plan. Then a `grep` for `0.9.0`, `begin_with` and "in brackets", for any sentence the change makes false.

## Task 7: close

- `just quality` on the sources the branch changes; `just verify`, which covers the doctests and the release build; `just test-int`; both images of the `Dockerfile`.
- One code review and one security audit of the whole branch; findings fixed or answered.
- Push through the hooks; the title `fix(BAR-109): keep a dropped request from leaving a transaction open`, the description from the `pr` skill, with both runs of the regression test.

## Refinements of the spec

1. **Spec 3.4, a fixed, harmless URL.** The question to sqlx is built from its own defaults, `PgConnectOptions::new_without_pgpass()`, with a fixed host and user set on them, instead of from the text of a URL. They are the defaults every URL starts from, so the answer is the same. Reading a text returns a `Result` whose failure could never happen and would still need an answer. The host and the user are set because sqlx writes them into the URL as they are, and panics when `PGHOST` or `PGUSER` makes one that cannot be read.
2. **Spec 3.4, the recipes that let sqlx-cli connect.** `unexport PGHOSTADDR`, once at the top of the `justfile`, takes the variable out of every recipe, where the spec had each recipe that connects unset it. One line covers the recipes to come, and the tests that open a connection without `DatabaseUrl`.
