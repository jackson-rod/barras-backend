# BAR-121: split the tests of CI

Ticket: BAR-121 (F-29), <https://trello.com/c/Ro4Sofep>. It restores a limit that is already decided, the 10 minutes of [ADR-0014](../adr/0014-performance-budgets.md), so it needs no ADR.

## 1. The problem

The run of CI on PR #64:

| Job | Time |
| --- | --- |
| `test` | 19 min 49 s, 18 min 21 s of it in `just test-cov` |
| `build` | 3 min 38 s |
| `checks` | 3 min 3 s |
| `image` | 2 min 33 s |

On PR #63 `test` was cancelled at its limit of 20 minutes with every test passed, and the limit went up to 30. In the last log at hand, of 2026-12-22, the build for the tests took 2 min 22 s of that step: what is long is running them.

## 2. What changes

```text
before   test ─────────────────────────── 20 min

after    test-parts 1/5 ─┐
         …               ├─ test: join the reports, hold the thresholds
         test-parts 5/5 ─┘
```

1. **`test-parts`**, a matrix of 5 jobs. Each builds the tests and runs one part in five of them under coverage, with nextest's `--partition slice:<n>/5`, which takes every fifth test of the whole list. So each test runs in one part and only one. A part that fails cancels no other.
2. **`test`**, which keeps its name, since the deploy of staging waits for it and the merge is to. It joins the 5 reports and holds ADR-0017's thresholds on the whole. `check-coverage` counts a line as run when any record ran it, so a joined report is one report after another.
3. **The doctests** go to `build`, and still run once.
4. `just verify` does not change: on a developer's machine the suite still runs whole.

## 3. What it must not allow

- **A part that did not pass and a green `test`.** GitHub skips a job whose needs failed, and takes a skipped check as passed. So `test` always runs, and fails unless every part succeeded.
- **A part missing from the figure.** `test` fails unless it holds 5 reports.
- **A test that no part runs.** The five counts must add up to the suite's, which the pull request shows.
- Each part still refuses a stray `.profraw` file and a changed tree.

## 4. Cost

None: GitHub's standard runners are free for a public repository. Each part builds the tests again, which costs machine time and no wait.

Reports pass between jobs as artifacts, kept for 7 days, so that a failed part can be run again alone. They hold paths and line counts of public code.

## 5. Done when

- A run of CI on the pull request takes 10 minutes at most. By the times above, some 8 to 9 are expected; if 5 parts do not reach it, their number goes up.
- It runs as many tests as `just verify`, and its coverage is the same but for lines that vary between two runs of the whole suite.
- `just verify` is green, locally and in CI.

Outside: removing or weakening a test, making a slow one faster, and paid runners.
