---
paths:
  - "crates/xtask/src/coverage/**"
  - "crates/xtask/src/coverage.rs"
  - "**/tests.rs"
  - "**/src/**/tests/**"
---

# Coverage

## Coverage

- At least 95% of the production lines of `crates/kernel` and of each module crate, each on its own, and 85% of the production lines of the measured crates together (ADR-0017, ADR-0027).
- `just test-cov` measures every test once with cargo-llvm-cov; then `cargo xtask check-coverage` prints each crate's figure and fails under either bar. `just verify` runs it, and CI the same in parts, whose reports `just check-cov-parts` joins: a line counts as run when any part ran it (BAR-121 spec).
- Production lines leave out every item marked exactly `#[cfg(test)]`, at any depth. Measured: the `src/` of the kernel, the modules, the adapters, `crates/bootstrap`, `crates/xtask` and the apps, a binary started by a process test included. Not measured: `barras-testkit`, `workspace-hack`, `tests/`, `benches/`, `examples/`, `build.rs` and the doctests (ADR-0027).
- A source that holds a function body outside test code must be in the report, so a crate whose tests never run fails (ADR-0027).
- `check-coverage` refuses these shapes in a measured `src/`, naming the file and the line (ADR-0027):
  - Outside test code: `#[cfg(test)]` on anything but an item; a `cfg` that names `test` in another form than `test` or `any(test, feature = "…")`; a `cfg` or `cfg_attr` predicate built from anything but `test`, `feature = "…"`, `debug_assertions`, `unix`, `windows` and the `target_*` keys with `all`, `any` and `not`, or with `not` around a feature or `debug_assertions`; a predicate that names `coverage`, a `coverage(…)` attribute, a `cfg_attr` that applies `cfg`; a test attribute (`#[test]`, `#[tokio::test]`) outside a `#[cfg(test)]` item; a module named `tests`, or an out-of-line one named `*_tests`, without `#[cfg(test)]`; the keyword `mod` or a test attribute in a `macro_rules!` body.
  - Anywhere: `#[path]`; `include!` other than `include!(concat!(env!("OUT_DIR"), "…"))`, and a `use` that names `include`; an out-of-line `#[cfg(test)]` module not named `tests`, or an out-of-line module inside test code that is not named `tests` and does not sit in a module named `tests`.
  - Files: a `*_tests.rs` or `*-tests.rs` file, an `examples` or `benches` folder, a symlink or a special file; a source over 1 MiB; brackets nested deeper than 256 levels.
- So test code is inline under `#[cfg(test)]`, in a `tests.rs` file, or under a `tests/` folder in `src/`. Such a file is read only for `#[path]` and `include` (ADR-0027).
- The kernel and the modules have no build script (`no-build-script`, `check-arch`; ADR-0024).
