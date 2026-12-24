---
paths:
  - "**/Cargo.toml"
  - "deny.toml"
  - ".config/hakari.toml"
  - "crates/workspace-hack/**"
  - ".cargo/config.toml"
---

# Crates and dependencies

## Dependency rule

The table of what each crate may depend on, and what enforces it, is in [module anatomy](../../docs/standards/module-anatomy.md#dependency-rule): read it before adding a dependency.

- In that table, the "May depend on" column is the design rule (ADR-0003). The "Enforced by" column names what a check enforces (ADR-0024, ADR-0026); review enforces the rest.
- `just check-arch` runs two checks: `cargo deny check bans`, then `cargo xtask check-arch`, which reads `cargo metadata` and the manifests. Each failure names the rule it breaks.
- A dependency on a workspace member is recognised by the member's package name and judged by the member's folder, never by a name written in a rule. The package in each known folder has its expected name: `barras-kernel`, `barras-<module>`, `barras-adapter-<name>`, `barras-<app>`, `barras-bootstrap`, `barras-testkit`, `workspace-hack` and `xtask` (`package-name`). So renaming a package slips no rule, and a `git` copy of a member is caught as the member is (`check-arch`; ADR-0024).
- An allowed member counts only as the path dependency at its own folder: `barras-kernel` at `crates/kernel`, `workspace-hack` at `crates/workspace-hack`. Every other allowed name counts only from crates.io (`check-arch`; ADR-0024).
- For every crate, in any kind of dependency: no path dependency outside the members' folders (`path-outside-members`), and no dependency on a crate under `apps/` (`apps-are-roots`) (`check-arch`; ADR-0024).
- A member's `testing` feature is turned on only in a dev-dependency, and in a crate's own `[features]` only its `testing` feature may turn on `testing`, `<dep>/testing` or `<dep>?/testing`, never `default` or another feature. The testkit is no exception (`testing-dev-only`, `check-arch`; ADR-0024).
- No `[patch]` or `[replace]` table in the root `Cargo.toml`, and no `[patch]` table in `.cargo/config.toml` or in the legacy `.cargo/config`, which cargo reads in its place when both exist. The check parses each file as TOML, so a key is found however it is written, and a file that does not parse fails it (`no-patch`, `check-arch`; ADR-0024).
- Every folder directly under `apps/`, `crates/modules/` and `crates/adapters/` that holds a `Cargo.toml`, and `crates/kernel`, `crates/bootstrap`, `crates/testkit`, `crates/workspace-hack` and `crates/xtask`, is listed in `members` (`not-a-member`); a crate in any other folder fails (`unknown-location`) (`check-arch`; ADR-0024).
- `cargo deny check bans` lets only these crates depend directly on a technology crate; every other crate, apps included, fails, and an app reaches them through its adapter (`deny.toml`; ADR-0024):
  - `sqlx`: `barras-adapter-postgres` and `barras-testkit`.
  - `sqlx-core`, `sqlx-postgres`, `sqlx-macros` and `sqlx-macros-core`: their parents inside sqlx alone, so that no crate reaches the driver past the ban on `sqlx`.
  - `h2`: `hyper` and `tonic` alone, so that no crate serves or calls HTTP/2 past the ban on `hyper`; no release build takes it (ADR-0030).
  - `axum`: `barras-adapter-http` and `barras-adapter-realtime`, and the third-party `utoipa-axum` and `tonic`, a crate of the Docker client (below).
  - `axum-core`, `hyper` and `hyper-util`: the HTTP and realtime adapters, and the third-party crates that wrap them (`axum`; `hyper-util` for `hyper`; `reqwest` and `wiremock` for `hyper` and `hyper-util`; the crates of the Docker client) (ADR-0035).
  - `utoipa-axum`: `barras-adapter-http`.
  - `tokio-tungstenite`: `axum`, `barras-adapter-realtime`, `barras-adapter-providers`, for a source's stream, and `barras-testkit`; and `tungstenite`: `tokio-tungstenite` alone, so that no crate serves or opens a websocket past the ban on `axum` (ADR-0033, ADR-0048).
  - `reqwest`: `barras-adapter-providers`.
  - `lettre`: `barras-adapter-providers`, which sends email over SMTP (ADR-0040).
  - `wiremock`: `barras-testkit`, for the recorded sources of the providers' contract tests; it serves through `hyper` and `hyper-util`, so that no crate serves HTTP past their bans (ADR-0035).
  - `redis`: `barras-adapter-redis` alone; the testkit takes no Valkey client (ADR-0032).
  - `jsonwebtoken`: `barras-adapter-crypto` alone, which signs and verifies the access tokens (ADR-0039).
  - `ring`: `barras-adapter-crypto`, and `rustls`, `rustls-webpki` and `rcgen`, which take it as their crypto provider: random values, digests and keys live in the crypto adapter (ADR-0039).
  - `webauthn-rs`: `barras-adapter-crypto` alone, which verifies the passkeys; and `webauthn-rs-core`, `webauthn-rs-proto`, `webauthn-attestation-ca` and `crypto-glue` their parents inside the library alone, so that no crate reaches it past the ban on `webauthn-rs` (ADR-0041).
  - `testcontainers`: `barras-testkit`. Each crate of the Docker client under it (`bollard`, `bollard-stubs`, `bollard-buildkit-proto`, `tonic`, `tonic-prost`, `hyper-named-pipe`, `hyper-rustls`, `hyper-timeout`, `hyperlocal`) is banned with its parents on that path as its wrappers, so that only the testkit reaches them and no crate reaches `hyper`, `hyper-util` or `axum` through them (ADR-0030). `hyper-rustls` is the one exception: `reqwest` takes it too, as its TLS connector (ADR-0035).
  - `astral-tokio-tar`: `testcontainers` alone, which scopes the advisory `deny.toml` ignores (ADR-0030).
- No crate, an adapter included, depends on `actix-web`, `rocket`, `warp`, `poem`, `salvo`, `tide`, `tokio-websockets`, `fastwebsockets`, `soketto`, `fred`, `diesel`, `sea-orm`, `tokio-postgres`, `ureq`, `surf`, `isahc` or `curl`: each would be a second way to do what one adapter owns. A `*` version requirement fails, a path dependency between our crates aside. cargo-deny reads every feature of every member, so a banned crate cannot hide behind an optional dependency (`deny.toml`; ADR-0024).
- No crate turns on axum's `json`, `query` or `form` feature, nor its `default`, which turns on all three: they bring axum's own `Json`, `Query` and `Form` extractors, whose rejections are not envelopes and quote the caller's input (`[[bans.features]]` in `deny.toml`; ADR-0024, ADR-0029).

## Adding a crate or a dependency

- List the crate in `members` of the root `Cargo.toml`. The list is explicit, with no globs (`Cargo.toml`). A crate folder of the table left out of it fails (`not-a-member`, `check-arch`).
- List it in `default-members` too, unless only the tests or the checks use it, as `barras-testkit` and `xtask`: a plain `cargo build` builds the default members alone, so the features of those two never reach the binaries there (ADR-0030).
- Its folder decides its layer: `crates/kernel`, `crates/modules/<module>`, `crates/adapters/<name>`, `apps/<name>`, `crates/bootstrap`, `crates/testkit`, `crates/workspace-hack` or `crates/xtask`. A crate anywhere else fails (`unknown-location`, `check-arch`).
- Its folder also decides its package name: `barras-<module>` for a module, `barras-adapter-<name>` for an adapter, `barras-<name>` for an app (`package-name`, `check-arch`).
- Give its `Cargo.toml` the fields every member has, under that name:

```toml
[package]
name = "barras-<module>"
version.workspace = true
edition.workspace = true
rust-version.workspace = true
publish.workspace = true

[lints]
workspace = true
```

- A module crate has the files and folders `check-structure` requires (see `modules.md`). `just new-module <name>` writes them and lists the crate in the root `Cargo.toml`.
- Declare each dependency once, with its version, in `[workspace.dependencies]` of the root `Cargo.toml`, and take it in the crate with `<name>.workspace = true`. Enable only the features you use (spec §6.2, spec §6.12).
- Its licence, and every licence it brings, is on the allowlist of `deny.toml`: MIT, Apache-2.0, Apache-2.0 WITH LLVM-exception, BSD-2-Clause, BSD-3-Clause, ISC, Unicode-3.0 and Zlib. BSL-1.0 is allowed for `xxhash-rust` alone, which redis-rs requires, through `[[licenses.exceptions]]`: another crate under it is refused, and reviewed for itself (`just deny`; ADR-0032). CDLA-Permissive-2.0 is allowed for `webpki-root-certs` alone, the same way: Mozilla's root-certificate data, which `rustls-platform-verifier` takes on wasm32 alone, so no binary builds it (ADR-0035). 0BSD, more permissive than MIT, is allowed for `quoted_printable` alone, which lettre's message builder takes (ADR-0040). MPL-2.0, copyleft by file, is allowed for the five crates of the passkeys' library alone, `webauthn-rs`, `webauthn-rs-core`, `webauthn-rs-proto`, `webauthn-attestation-ca` and `crypto-glue`, on the owner's condition that the rest of its tree is clean (ADR-0041).
- A workspace crate is declared there too, with its `path`, as in `barras-kernel = { path = "crates/kernel" }`, and taken with `barras-kernel.workspace = true` like any other dependency.
- After adding a member, or changing a dependency or its features, run `just hakari` and commit what it changes: `crates/workspace-hack/Cargo.toml`, the members' `workspace-hack.workspace = true` lines and `Cargo.lock`. `just hakari-check` fails while the generated crate or a member's line to it would change; `just verify` and CI run it (ADR-0024).
- Every member that depends on the generated crate takes whatever it holds into its release build. `just hakari-check` fails, naming the crate and the feature, when the generated crate changes what the release build of `just build` compiles. When only tests ask for that feature, the crate joins `third-party` under `[traversal-excludes]` in `.config/hakari.toml`, never `[final-excludes]`; then run `just hakari`. Only hakari writes `crates/workspace-hack/Cargo.toml`, its `[lints.cargo]` table aside (ADR-0024).
- `barras-testkit` and `xtask` are left out of hakari's traversal (`workspace-members` under `[traversal-excludes]`): they take no line to the generated crate, and their dependencies never shape it (ADR-0024).
- A banned crate that two members take with different features would enter the generated crate, past its ban: `hyper`, `hyper-util`, `axum`, `ring` and `tokio-tungstenite` are under `third-party` in `[traversal-excludes]` for that, so that the generated crate never takes them directly (ADR-0024, ADR-0033, ADR-0039, ADR-0048).
- A new member that depends on the generated crate names it once, in `lib.rs`, or in `main.rs` when it has no library. Without that line, cargo can report it as a dependency no code uses, which fails `just lint` (ADR-0024):

```rust
// Taken for its features, not code; named so that cargo never reports it as an unused dependency.
use workspace_hack as _;
```

- If `cargo deny check bans` names `workspace-hack` under a ban, add it to that ban's wrappers in `deny.toml`, with a comment that says why (ADR-0024).
- A member's test support lives behind a feature named `testing`, under `#[cfg(any(test, feature = "testing"))]`, and other crates turn it on only in their dev-dependencies (`testing-dev-only`, `check-arch`).
- Refresh `Cargo.lock` with a plain `cargo build` before committing. The checks run with `--locked`, so the hooks fail on a stale lock file (`justfile`, `.cargo/config.toml`).

## Code style

- Every crate inherits the workspace lints with `[lints] workspace = true` (`Cargo.toml`). `crates/workspace-hack` is the exception: it holds no code, and its own `[lints.cargo]` table allows cargo's unused-dependency lint (ADR-0024).
