---
paths:
  - "crates/modules/**"
  - "crates/kernel/**"
  - "apps/*/src/*.rs"
---

# Modules, ports and errors

## Module anatomy

The tree of a module crate is in [module anatomy](../../docs/standards/module-anatomy.md#module-tree): read it before adding a file to a module.

- A module's package is `barras-<module>` ([module anatomy](../../docs/standards/module-anatomy.md); `package-name`, `check-arch`).
- `cargo xtask check-structure` fails a module whose folder name is not snake_case, or that lacks `README.md`, `src/lib.rs`, `src/domain/errors.rs`, `src/ports/` or `src/application/`.
- It also fails a `src/ports/` or `src/application/` with no `.rs` file directly inside: git does not track an empty folder, so the module would fail in CI.
- It also fails any `.rs` file at any depth under `src/domain/` or `src/application/` that contains no `#[cfg(test)]`, except a `mod.rs`, a `tests.rs`, a file under a `tests` folder, and `errors.rs` directly in `src/domain/`. Hidden files and folders are ignored, and a symlinked folder is not followed. Such a source that is a symlink or a special file fails without being read, and so does a required file or folder of a module that is one.
- The hooks check the working tree, not the commit: a file that exists on disk but is not committed passes locally and fails in CI.
- Adapters mirror the modules: `crates/adapters/postgres/src/<module>/<name>_repository.rs` with an explicit mapper in both directions, and `crates/adapters/http/src/<module>/` with `routes.rs` and `dto/<action>.rs` (spec §6.3).

## Ports and wiring

- Ports are traits named for the role. Use cases hold `Arc<dyn Port>`; `main.rs` builds every adapter and use case by hand (ADR-0003).
- Async port traits use `async-trait`. Native async traits may replace it if they work behind `dyn` on the pinned toolchain (ADR-0003).
- A step that must happen whole, such as a sign-in's account and session or a refresh token's rotation, is one port method, which the Postgres adapter runs in one transaction. Its decision stays a pure function of the domain, such as `rotation::decide`, which the adapter calls inside the transaction and the fakes call too. A use case reads what can fail before the step that spends a code or a token, so that an outage of a read spends nothing; a write that only the spend allows, as a sign-in's account and session, comes after it (ADR-0039).
- A module that needs another module declares its own port; the composition root supplies a bridge that calls the other module's use case. Example: `capital` declares `ExchangeRates`; the bridge, `apps/api/src/exchange_rates.rs`, calls `indicators` (ADR-0003). Markets' `HeadlineCounts` is bridged in `apps/ingest/src/trends.rs` to news' `CountTaggedHeadlines` (BAR-38 plan, task 4).
- An adapter that needs another adapter does the same: the realtime adapter declares `EventFeed`, `EventHistory`, `Quotes` and `ConnectLimiter`, which `apps/api/src/realtime.rs` bridges to the Valkey adapter, call for call. Valkey not answering in time, not reached, or refusing for a while with `LOADING`, `BUSY` or `READONLY` is `PortError::Unavailable`; anything else is `Failed`. A test makes such a refusal with `ValkeyError::refused_with`, behind the Valkey adapter's `testing` feature (ADR-0003, ADR-0033).

## Errors

- Every use case, and every port that can fail, returns `Result<T, <Module>Error>`; a port that cannot fail, as the kernel's `Clock` or identity's `Digester`, answers a plain value. No exceptions, and no `anyhow` outside `main.rs` (ADR-0006, ADR-0039).
- `<Module>Error` is one enum per module, in `src/domain/errors.rs`, with one variant per failure case (ADR-0006; spec §6.3).
- Each variant has a stable `SCREAMING_SNAKE_CASE` code and an `ErrorKind`: validation, unauthenticated, forbidden, not found, conflict, rate limited, unavailable or internal (ADR-0006).
- A module error that knows when a request may succeed again, as a limit on the rate does when its window ends, says so through `AppError::retry_after`; the HTTP adapter sends it as `Retry-After`, in whole seconds, rounded up and at least 1, so that a client that waits as told never comes back early (BAR-14 spec §3.9).
- The code is public API: renaming it is a breaking change (ADR-0006).
- The domain does not know HTTP. Only the `http` adapter maps `ErrorKind` to a status. A handler returns `ApiResult<T>`, and `?` turns any `AppError` into its answer (ADR-0006, ADR-0029).
- A domain type owns its invariants: its constructor returns `Result` (spec §6.3), with an error of its own, such as `EmailAddressError`, that has no code and names the rule broken, never the input; the DTO's validation turns it into a field of `VALIDATION_FAILED` (ADR-0039).
- An error message states what failed, never the value the caller sent, which may be a secret (`http.md`, Validation).

## Tests in a source

- Test code is inline under `#[cfg(test)]`, in a `tests.rs` file, or under a `tests/` folder in `src/` (`coverage.md`).
