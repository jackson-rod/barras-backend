# BAR-93: Agent skills: ub-mode and pr

Date: 2026-11-28. Status: approved by the owner on 2026-11-28.

Ticket: BAR-93 (F-15), <https://trello.com/c/SRYQ6fU9>. Depends on BAR-4, merged into `develop` as `ee577f0`. Built beside BAR-5. Touches [ADR-0017](../adr/0017-definition-of-done.md), [ADR-0018](../adr/0018-git-workflow.md), [ADR-0025](../adr/0025-tickets-cards-and-merges.md) and [ADR-0027](../adr/0027-test-tiers-and-coverage.md), and changes none of their Decisions.

**Decided** marks what the owner said. **Call** marks a decision of this spec that the owner has not confirmed one by one; approving the spec accepts them.

## 1. Intent

Every agent session in this repository should work in the same disciplined way and hand the owner pull requests that are quick to review. Two published skills already describe both. Robert C. Martin's `ub-mode` says how to make a change: first make it work, then make it right, and follow practice. Matt Pocock's `pr` says how to write a pull request body: a summary a reviewer can take in at a glance, evidence that the change works, and how dangerous the merge is. This ticket brings both into the repository, adapted so that they never contradict its rules, and adds the three measuring tools `ub-mode` relies on, as a local report that blocks nothing yet.

After this ticket:

- A session started in the repository lists both skills. `/ub-mode` runs, and an agent that changes code follows it without being asked.
- The pull request template asks for what the `pr` skill writes, keeps the four boxes of ADR-0017, and passes `cargo xtask check-pr`.
- `just quality` reports CRAP, duplication and mutation scores for the production code of the workspace, and neither `just verify` nor CI runs it.
- `docs/glossary.md` holds the domain terms both skills ask agents to use.

## 2. Scope

In scope:

1. `.claude/skills/ub-mode/`: `SKILL.md`, adapted from [unclebob/ub-mode](https://github.com/unclebob/ub-mode) at commit `3da62bf`; its `LICENSE`; a `CREDITS.md` (section 4).
2. `.claude/skills/pr/`: `SKILL.md`, adapted from [mattpocock/skills](https://github.com/mattpocock/skills), `skills/engineering/pr`, at commit `bbadaa6`; a `LICENSE` with Matt Pocock's notice and HumanLayer's, whose `show-me` skill the summary section reproduces; a `CREDITS.md` (section 5).
3. `.github/pull_request_template.md`: Ticket, Summary, Evidence, Merge Danger, Definition of done (section 6).
4. A test that the template passes `check-pr` and carries those five sections and the four boxes (section 9).
5. `tools/quality/`: the pinned environment of crapper, dryer and mutator (section 7).
6. The `justfile`: `just setup` installs the three tools; a new recipe, `just quality` (section 7).
7. `.gitignore`: the tools' reports, their environment, and the local files of Claude Code (section 7.5).
8. `docs/glossary.md` (section 8).
9. ADR-0034 (sections 3.2 and 13).
10. Docs: `CLAUDE.md`, `README.md`, `CONTRIBUTING.md`, `docs/README.md`, and the row of BAR-93 in the work plan (section 11).

Not in this ticket:

- Thresholds. The tools gate nothing: no `just verify`, no hook, no CI. A later ticket measures the current code, and the owner sets the numbers (**Decided**).
- New rules in `check-pr`: it keeps checking the title and the text as it does today.
- The frontend. The card names TypeScript, which the tools also read, but this repository holds only Rust. Skills and measurements for `barras-frontend` would be a ticket of their own.
- uml-viewer, the fourth companion tool of `ub-mode`.
- A personal copy of the skills: they live in the repository only (**Decided**).

## 3. Decisions

### 3.1 Taken with the owner (**Decided**, 2026-11-28)

1. Both skills live in the repository's `.claude/skills/`, adapted to its rules, with their MIT licences and credits kept. For example, `ub-mode` ends with "Push to the main line at the end"; here that becomes: commit locally through the hooks, never push without the owner's word, pull requests target `develop`, and the owner merges by squash.
2. The pull request template merges the sections of the `pr` skill (Summary, Evidence, Merge Danger) with the four definition-of-done boxes of ADR-0017. An ADR records it.
3. crapper, dryer and mutator run locally through a new `just quality` recipe, with pinned versions. They are not in `just verify` or CI until the owner sets thresholds.
4. A new `docs/glossary.md`.
5. `CLAUDE.md`, `README.md` and `CONTRIBUTING.md` say all of the above.

### 3.2 Answered by the owner in this review (**Decided**, 2026-11-28)

**Q1. The number of the ADR.** The owner first gave this ticket ADR-0034, leaving 0032 and 0033 to BAR-5. But `cargo xtask check-structure` refuses a gap in the ADR numbers (`ADR 0032 is missing`), and the `pre-commit` hook runs it on the working tree. So ADR-0034 could not be committed on this branch while BAR-5's two ADRs are not on `develop`, and they are planned for BAR-5's last task.

- **Answer:** this branch takes ADR-0032, the next free number. Whichever pull request merges second renumbers, as it already resolves the conflicts in `CLAUDE.md` and the `justfile`. If BAR-5 merges first, this ADR becomes ADR-0034: one file renamed, its index row and its links. If this ticket merges first, BAR-5 numbers its two ADRs 0033 and 0034.
- BAR-5 merged first, as `24c3d50` on 2026-12-08, so this ADR is ADR-0034.
- Not chosen: keeping ADR-0034 and merging this ticket after BAR-5.

**Q2. Python for the three tools.** crapper, dryer and mutator are Python programs that need Python 3.11 or newer; the owner's Mac has only the system's Python 3.9.

- **Answer:** `uv`, Astral's Python package manager, becomes a prerequisite installed like just and lefthook (`brew install uv`); the agent installs it on the owner's Mac. The repository pins Python 3.13, the three tools by commit, and every Python dependency by version and hash in a lock file. `just setup` installs them with `uv sync --locked`, which downloads once a Python 3.13 build, the three tools from GitHub and two packages from PyPI, `tree-sitter` and `tree-sitter-language-pack`.
- Not chosen: Homebrew's `python@3.13`, with pip and a requirements file with hashes. The tools have no releases, so pip would hash the archives GitHub builds of each commit, whose bytes GitHub does not promise to keep the same.

## 4. The `ub-mode` skill

### 4.1 What stays

Uncle Bob's text, section by section: First Make it Work (Laziness Protocol, Foundational Thinking, TDD, Redesign From First Principles, Attack the Premise, Subtract Before You Add, Outcome-Oriented Execution, Build the Lever, Architecture), Then Make it Right (Fix Root Causes, Sequence work into verifiable units, Test Behavior Not Implementation, Crapper, Dryer, Mutator, Refactoring) and Practice (Keep a Log, Guard the Context Window, Worktree Cleanup, Commit and Push). Each change below edits or adds lines inside these sections; none is dropped.

### 4.2 What changes

- **A first line:** the skill is adapted for this repository; where it and `CLAUDE.md`, an ADR or a check differ, the repository wins.
- **When it applies (Call):** its description lets Claude load it whenever it writes or changes code in this repository, as well as on `/ub-mode`, and `CLAUDE.md` says agents follow it. The card's goal is that every session follows it, not only those that ask.
- **Model the Domain:** the glossary is `docs/glossary.md`. A change that brings a new domain term adds it there.
- **Crapper, Dryer, Mutator:** each runs through `just quality` with the paths the change touched. The skill's figures, a CRAP score under 10, no duplicate pair at 0.8 or above, no surviving mutant, are targets for the code the agent writes or changes, not gates: nothing fails on them until the owner sets thresholds (ADR of section 13).
- **Keep a Log:** the log is reported to the owner in the conversation, and its proof goes into the pull request's Evidence.
- **Worktree Cleanup:** what this repository leaves behind: worktrees under `.claude/worktrees/`, a `.profraw` file outside `target/`, which fails `just test-cov`, and containers labelled `barras-test=1` or `barras-throwaway=1`. Uncommitted work still waits for a decision.
- **Commit and Push:** commit often, through the hooks, never with `--no-verify` or `LEFTHOOK=0`. The subject reads `type(BAR-<n>): description`; the body says why, what changed and how it was proved; neither carries AI attribution nor a skip-CI marker. Never push and never open a pull request unless the owner asks in that conversation; never push to `main` or `develop`. Pull requests target `develop`, and the owner merges them by squash (ADR-0018, ADR-0025).

### 4.3 Licence and credits

`LICENSE` is the MIT notice of ub-mode, as published. `CREDITS.md` names the source and its commit, says that `ub-mode` is, by its author's account, loosely based on portions of poteto's rules (`poteto-mode`, `pstack`), and lists the adaptations of section 4.2. The frontmatter gains `license: MIT`, which Claude Code reads.

## 5. The `pr` skill

### 5.1 What stays

The menu of views for the Summary (pseudocode, call tree, component tree, file tree, Mermaid, diff, whole block) with its guidance, the tiers of Evidence, and the door and blast radius of Merge Danger. The menu comes almost word for word from Dex Horthy's `show-me`, and stays as credited.

### 5.2 What changes

- **The template:** the skill fills the repository's `.github/pull_request_template.md` (section 6), not a block of its own.
- **The glossary:** `docs/glossary.md`, not `GLOSSARY.md`.
- **The views of a backend:** one line says which fit most often here: a call tree from handler to use case, port and adapter; a file tree; a diff.
- **Evidence in a backend:** usually execution: the test that failed and now passes, the output of `just verify`, an HTTP exchange through the e2e `TestClient`. A screenshot only when the app shows the change.
- **Merge Danger here:** one-way doors include a merged migration (forward-only, ADR-0030), a renamed error code (public API, ADR-0006) and a breaking change to `openapi.json` (the contract with the app, ADR-0002); deleting data is one too.
- **The title and the text:** the title reads `type(BAR-<n>): description` (ADR-0025). Both pass `cargo xtask check-pr <file>` before the owner sees them, with no AI attribution and no skip-CI marker.
- **Who opens it:** an agent never opens the pull request. When the owner asks, it gives the link `https://github.com/jackson-rod/barras-backend/compare/develop...<branch>?expand=1`, the title and the checked description; the owner opens it in the browser and merges it by squash.

### 5.3 Licence and credits

`LICENSE` holds Matt Pocock's MIT notice and HumanLayer's, since the summary section reproduces `show-me` almost word for word and the MIT licence asks that its notice travel with such a copy. `CREDITS.md` keeps the upstream credits and adds the source commit and the adaptations of section 5.2. The upstream frontmatter, credits included, stays.

## 6. The pull request template

```markdown
<!-- The title becomes the commit on develop (the pull request is merged by squash) and must read type(BAR-n): description, as in feat(BAR-15): add email sign-up with a verification code. .claude/skills/pr/SKILL.md says how to fill each section. -->

## Ticket

BAR-n:
Trello:

## Summary

<!-- The smallest view that makes the change clear: a call tree, a file tree, a diff, pseudocode or a Mermaid diagram, each beside one line of text. -->

## Evidence

- **Before:** <!-- the failing test run, or the output before the change -->
  **After:** <!-- the passing test run, or the output after it -->

## Merge Danger

**Door:** <!-- one-way or two-way. A merged migration, a renamed error code or a breaking change to openapi.json is one-way. -->

**Blast Radius:** <!-- one word, then what could break and for whom -->

## Definition of done

- [ ] (the four boxes of today's template, word for word)
```

- "What and why" gives way to Summary: the why lives in the ticket's spec. "Notes for the reviewer" gives way to Merge Danger, which says what could break (**Call**, following the card's list of sections).
- The guidance sits in HTML comments, so a description pasted as written renders with no placeholder text. `check-pr` reads them and finds nothing to refuse.

## 7. The quality tools

### 7.1 What they are

Three tools by Robert C. Martin, in Python, under the 0BSD licence, with no releases yet:

| Tool | What it reports | Snapshot |
| --- | --- | --- |
| crapper | The CRAP score of each function, `CC² × (1 − coverage)³ + CC`, worst first | `.metrics/crap.edn` |
| dryer | Pairs of functions whose structure is alike, with their similarity, closest first | `.metrics/dry.edn` |
| mutator | For each function, the mutants its tests killed, those that survived and those on lines no test reaches | `.metrics/mutate/` |

### 7.2 Pinned and installed

- `tools/quality/pyproject.toml` names the three tools at their commits: crapper `fdd0c01`, dryer `ad371d4`, mutator `264dc96`. `tools/quality/uv.lock` pins every Python package they need by version and hash, and `.python-version` pins Python 3.13.
- `just setup` runs `uv sync --locked`, which builds `tools/quality/.venv` from the lock and fails when the lock no longer matches the project.
- Moving a tool to a newer commit is a pull request of its own: read the tool's changes, update its commit, run `uv lock`, commit both files. `CONTRIBUTING.md` says so, as it does for sqlx-cli.
- cargo-deny never reads them: they are tools on the developer's machine, never linked into a binary, like sqlx-cli.

### 7.3 `just quality [paths…]`

1. Runs `just test-cov`, so the scores never come from stale coverage. It needs Docker running, and stops where `test-cov` stops, a missed threshold included.
2. Measures the production sources that ADR-0027 measures: the `src/` of the kernel, the modules, the adapters, `crates/bootstrap`, `crates/xtask` and the apps. Never `barras-testkit`, `workspace-hack`, a `tests/` folder at any depth, `src/tests/`, a `tests.rs` file, `benches/`, `examples/` or `build.rs`. Given paths, it measures the production sources under them only (**Call**). The recipe lists the files itself because mutator treats a `tests/` folder as tests only at the top of the repository, so left to itself it would mutate the integration tests of every crate.
3. crapper scores each function with the coverage `test-cov` wrote.
4. dryer reports pairs at 0.8 or above, the figure `ub-mode` uses; its own default is 0.82 (**Call**).
5. mutator runs each covered mutant against its own crate's tests, `cargo test` in the crate's folder, the tool's rule for Rust. Once a snapshot exists, later runs redo only the functions whose text changed and the survivors. The mutants' builds share one cargo target folder, so the dependencies compile once (**Call**).
6. Exits 0 when the three reports are written, whatever the scores, survivors included. Exits non-zero when a tool cannot run, when the tests fail before any mutant runs, or when `test-cov` fails.

- Time: crapper and dryer take seconds. A first mutation run over the whole workspace can take hours; the plan's first task measures it, and `README.md` says what to expect. An agent passes the paths of its change.
- A known limit: code that only another crate's tests reach, such as an HTTP route that `barras-api`'s e2e tests drive, shows survivors, since each mutant runs its own crate's tests.

### 7.4 Not a gate (**Decided**)

No hook, no `just verify`, no CI job runs the tools. Nothing fails on a score.

### 7.5 Ignored by git (**Call**)

`.metrics/` (the snapshots stay on the machine, and mutator's next run starts from them), `tools/quality/.venv/`, and the local files of Claude Code that must never be committed beside the skills: `.claude/settings.local.json` and `.claude/worktrees/`.

## 8. The glossary

`docs/glossary.md` lists the terms the code, the specs and the app use, each with a one-line definition and where it is decided: an ADR, the foundation design, the schema. Groups:

- The product: Lite, Pro, plan feature, entitlement, suggestion, headline, chatbot.
- Money and markets: money, currency, instrument, symbol, quote, tick, trend, indicator.
- The user's money: capital, income and expense records, budget, goal.
- The architecture: module, kernel, port, adapter, use case, composition root, read model, envelope, error code, error kind.
- Realtime: channel, event, replay, coalescing.
- The process: ticket, card, spec, plan, ADR, definition of done, Decided, Call.

Every term comes from those documents; none is invented here. `docs/README.md` and `CLAUDE.md` link it.

## 9. Tests

- **Test first:** a new test in `crates/xtask/tests/pr_text.rs` reads `.github/pull_request_template.md`, puts a valid title before it, and runs `xtask check-pr` on the result, which must pass. It also checks that the five `##` sections come in order and that the four definition-of-done boxes are there, none ticked. It fails on today's template, which has no Summary, Evidence or Merge Danger, and passes after section 6.
- The recipes `setup` and `quality` are shell. They are proven by running them, and their output goes into the pull request's Evidence. No automated test drives them: they need the Python tools, which CI does not install.
- The coverage figures do not move: `tests/` is not measured (ADR-0027).

## 10. Commands and CI

| Command | Change |
| --- | --- |
| `just setup` | Also runs `uv sync --locked` for `tools/quality/`, with a clear message when `uv` is missing |
| `just quality [paths…]` | New (section 7.3) |

CI, the hooks and `just verify` do not change.

## 11. Docs

- `CLAUDE.md`: the commands table (`setup`, `quality`); a section on the agent skills: where they live, when they apply, that the repository wins, `/ub-mode`, the `pr` skill and the template; the repository layout (`.claude/skills/`, `tools/quality/`, `docs/glossary.md`); the template's sections under the definition of done; the glossary under where the plan lives.
- `README.md`: `uv`, Python and the three tools in what you need; the Homebrew line; `just quality` in the everyday commands; the new paths; the tooling row of the stack.
- `CONTRIBUTING.md`: how to fill the template, with the `pr` skill; `/ub-mode` and `just quality`; how to move a tool to a newer commit.
- `docs/README.md`: the glossary. `docs/backlog/work-plan.md`: the row `93 | F-15`.

## 12. Done when

- A session in the repository lists both skills and can run `/ub-mode`.
- A pull request opened from the template passes `check-pr` and carries the four boxes; the test of section 9 pins it.
- `just quality` reports CRAP, duplication and mutation scores for the workspace without failing `just verify`.
- `just verify` is green, the reviews are answered, and the card is in `EN PRUEBA`.

## 13. Decisions to record

| ADR | What it records |
| --- | --- |
| ADR-0034, new (section 3.2) | Agent skills and local quality tools: the skills in `.claude/skills/` with their licences and credits, adapted, the repository winning where they differ; the sections of the pull request template; crapper, dryer and mutator pinned by commit and lock file, run by `just quality`, gating nothing until the owner sets thresholds; the glossary |

## 14. Left to the plan

- The exact wording of each adapted section and of the template's comments.
- The glossary's terms, read from the documents.
- The shell of the two recipes, the cargo target folder the mutants share, and the time each tool takes.

## 15. Risks

- **Mutation is slow.** Hours for a first run over the whole workspace. Paths and later runs, which redo only what changed, keep it usable; the README says so.
- **The tools are young.** No releases, changes every day. A newer commit may move the scores or break the recipe, so each moves by commit, in a pull request of its own.
- **Conflicts with BAR-5.** Both tickets change `CLAUDE.md`, the `justfile`, `README.md` and `CONTRIBUTING.md`, and the ADR's number may move (section 3.2). Whichever merges second merges `develop` into its branch and resolves them.
- **A skill that loads on every change costs context.** The adaptations add a few lines to the 152 of `ub-mode`; the file stays near 5 KB, about 1,300 tokens.
- **`just setup` needs `uv`.** A contributor without it cannot finish `just setup`, which also installs the hooks. The README lists it with the other tools, and the recipe says what to install. `just verify` never needs it.
