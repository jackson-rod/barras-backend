# BAR-121 plan: split the tests of CI

Spec: [BAR-121](../specs/BAR-121-split-ci-tests.md).

1. `just test-cov-part <n>/<m>` and `just check-cov-parts <m>`, which fails on a missing report.
2. In `ci.yml`, the matrix `test-parts`, the job `test` that joins it and always runs, and the doctests in `build`.
3. The five lists of tests compared with the whole one, and the joined coverage with that of `just verify`.
4. `tooling.md`, `coverage.md` and the work plan's row.
5. The time of CI read on the pull request, and the number of parts changed if it takes over 10 minutes.
