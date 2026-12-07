# ADR-0032: Agent skills and local quality tools

Status: Accepted
Date: 2026-11-28

## Context

- Every agent session in this repository should work in the same disciplined way and hand the owner pull requests that are quick to review. Two published skills describe both. Robert C. Martin's `ub-mode` says how to make a change: first make it work, then make it right, and follow practice. Matt Pocock's `pr` says how to write a pull request's description: a summary a reviewer takes in at a glance, evidence that the change works, and how dangerous the merge is (BAR-93 spec §1).
- `ub-mode` measures code with three tools by its author: crapper, dryer and mutator. They are Python programs under the 0BSD licence, with no releases yet, and need Python 3.11 or newer; the owner's Mac has only the system's Python 3.9 (spec §3.2, §7.1).
- The owner decided on 2026-11-28 (spec §3, **Decided**): both skills live in the repository's `.claude/skills/`, adapted to its rules, with their MIT licences and credits, and in no personal copy; the pull request template merges the sections of `pr` with the four boxes of ADR-0017; the three tools run locally through a new `just quality`, pinned, and gate nothing until the owner sets thresholds; a new `docs/glossary.md`; and uv, Astral's Python package manager, installs Python and the tools. The owner approved the spec the same day. Its **Calls** are accepted with it: `ub-mode` loading whenever an agent writes or changes code, the sections that replace "What and why" and "Notes for the reviewer", paths that narrow the report, dryer's figure, and what git ignores (spec §4.2, §6, §7.3, §7.5).
- A spike ran the tools on this workspace before anything was built on them (plan, appendix A). What it found, and the reviews of the template, the skills and the recipes, led to **Calls of the implementation** (plan, refinements 1 to 13): the grammars pinned by a committed manifest, the files named for the tools, mutation without `crates/xtask` and crate by crate on a target folder of its own, an environment that is exactly the lock, the git settings of the fetch, the warning against secrets in the template, and the push rule of ADR-0018 in both skills.

## Decision

### The skills

- `.claude/skills/ub-mode/` and `.claude/skills/pr/` hold the two skills, each a `SKILL.md`, a `LICENSE` and a `CREDITS.md`. They live in the repository only.
- `ub-mode` is unclebob/ub-mode at commit `3da62bf`. `pr` is `skills/engineering/pr` of mattpocock/skills at commit `bbadaa6`; its Summary section reproduces Dex Horthy's `show-me`, published by HumanLayer, almost word for word. All three are under the MIT licence, which asks that the notice travel with every copy: `ub-mode`'s `LICENSE` is its notice as published, and `pr`'s holds Matt Pocock's notice and HumanLayer's.
- Each `CREDITS.md` names the source and its commit, and lists every change the adaptation made; every other line is as published. Each frontmatter gains `license: MIT`.
- Where a skill and `CLAUDE.md`, an ADR or a check differ, the repository wins. `ub-mode` says so in its first line.
- `ub-mode` applies whenever an agent writes or changes code in this repository, without being asked, and runs on `/ub-mode`: its description says so, and so does `CLAUDE.md`. Its adaptations: the glossary is `docs/glossary.md`; crapper, dryer and mutator run through `just quality` with the paths of the change; the log of the work goes to the owner, and its proof into the pull request's Evidence; its cleanup names what this repository leaves behind; and it commits through the hooks, under the rules of ADR-0018 and ADR-0025.
- `pr` writes every pull request description, on the template below. It removes the template's HTML comments from the description it hands over, since a squash merge may take the description as the commit's body, and runs `cargo xtask check-pr` on the title and the description before the owner sees them.
- Both skills keep the rule of ADR-0018: no push and no pull request unless the owner asks in that conversation. The owner usually opens the pull request in the browser, so the agent hands over the compare link, the title and the checked description (plan, refinement 8).
- Git ignores the local files of Claude Code that must never be committed beside the skills: `.claude/settings.local.json` and `.claude/worktrees/`.

### The pull request template

- `.github/pull_request_template.md` has five sections, in order: Ticket, the `BAR-n` id and the Trello card; Summary, the smallest view that makes the change clear; Evidence, before and after; Merge Danger, whether the merge is a one-way or a two-way door, and its blast radius; and Definition of done, the four items of ADR-0017 as checkboxes, unticked and word for word as before. Summary takes the place of "What and why", since the why lives in the ticket's spec, and Merge Danger that of "Notes for the reviewer".
- Its guidance sits in HTML comments, so a description pasted as written shows no placeholder text. The comment of Evidence says that the text is public and that editing it later does not erase it, so it never holds a token, a password, a database URL, a `.env` value or anyone's personal data: a description is mailed to watchers, kept in its edit history and printed in the log of every CI run that checks it (plan, refinement 7).
- A test in `crates/xtask/tests/pr_text.rs` pins the template: under a valid title it passes `cargo xtask check-pr`, with LF and with CRLF line ends, as GitHub stores a description; its `##` headings are the five sections, in order; and its only boxes are the four under Definition of done, unticked, each beginning with its item.
- `check-pr` keeps its rules: it checks the title and the description as before.

### The glossary

- `docs/glossary.md` lists the terms that the code, the specs, the pull requests and the app use, each with its meaning and the document it comes from, which wins when the two disagree. Both skills send agents to it.
- A change that brings a new domain term adds it to `docs/glossary.md` in the same pull request.

### The quality tools

- crapper reports the CRAP score of each function, `CC² × (1 − coverage)³ + CC`; dryer, the pairs of functions whose structure is alike, with their similarity; mutator, for each function, the mutants its tests killed, those that survived and those on lines no test reaches.
- They are pinned. `tools/quality/pyproject.toml` names each tool by commit: crapper `fdd0c01`, dryer `ad371d4`, mutator `264dc96`. `tools/quality/uv.lock` pins every Python package they need by version and hash, `tree-sitter` 0.27.0 and `tree-sitter-language-pack` 1.28.0 among them, and `tools/quality/.python-version` pins Python 3.13.18.
- The grammars are pinned too. crapper and dryer parse Rust with `tree-sitter-language-pack`, whose 1.x releases ship no grammar: its first parse downloads a bundle of compiled grammars for the platform and checks it against the SHA-256 in a manifest. The repository commits the manifest of the locked version, `tools/quality/parsers.json`, and the recipes point the package at it and at a cache folder that only they write, `tools/quality/.cache/`. They refuse to run when the manifest's version differs from the installed package's (plan, refinement 1).
- `just setup` installs them with uv. It first stops, before anything installs, when uv is missing. Last, it builds `tools/quality/.venv/` with exactly the packages of the lock, failing when the lock no longer matches `pyproject.toml`, and fetches the Rust grammar, so that `just quality` needs no network afterwards (plan, refinements 1 and 12).
- `just quality [paths…]` lists the production sources that ADR-0027 measures, from git, files not yet added included: the `.rs` files under the `src/` of the kernel, the modules, the adapters, `crates/bootstrap`, `crates/xtask` and the apps, outside any `tests` folder and `tests.rs` file. It names them to the tools one by one: left to walk the tree, mutator would mutate the integration tests of every crate (plan, refinement 2). Given paths, it keeps the sources they name or hold, and a path that holds none stops it before any test.
- It then runs `just test-cov`, so that no score comes from stale coverage, and stops where `test-cov` stops. crapper scores each function with that coverage. dryer reports the pairs at 0.8 or above, the figure of `ub-mode`, where its own default is 0.82. mutator runs each covered mutant against its own crate's tests, `cargo test` in the crate's folder.
- Mutation leaves `crates/xtask` out (plan, refinement 6); crapper and dryer still read it.
- mutator runs once per crate, with one worker, on a target folder of its own, `target/mutation`, where the crate is cleaned before its run and after. So the baseline always builds the crate from its real sources, no mutant's build of it outlives the run, and the developer's target folder never sees one. The dependencies, never mutated, stay compiled there between runs (plan, refinement 11).
- The snapshots of the three reports go to `.metrics/`, which git ignores, as it does `tools/quality/.venv/` and `tools/quality/.cache/`. mutator's later runs start from them, and redo only the functions whose text changed and the mutants not killed.
- `just quality` exits 0 once the three reports are written, whatever the scores, survivors included. It fails when a tool cannot run, when the tests fail before any mutant runs, or when `test-cov` fails.

### Not a gate

- No hook, no `just verify` and no CI job runs the tools, and nothing fails on a score, until the owner sets thresholds, after a later ticket measures the current code (spec §2, §7.4, **Decided**).
- `ub-mode`'s figures, a CRAP score under 10, no duplicate pair at 0.8 or above and no surviving mutant, are targets for the code an agent writes or changes, not gates.

## Consequences

- Cost: uv is a prerequisite, installed like just and lefthook. `just setup` stops without it, before it installs anything, the git hooks included. `just verify`, the hooks and CI never need uv or the tools.
- Cost: the first `just setup` downloads a Python 3.13 build of about 24 MiB, the three tools from GitHub, from PyPI the setuptools that builds them, `tree-sitter` and `tree-sitter-language-pack`, and the grammar bundle of the platform, about 27 MB on Apple silicon (plan, appendix A). It also writes outside the repository: uv's cache, in `~/.cache/uv`, and its Pythons, in `~/.local/share/uv/python`.
- Cost: a `just quality` over the whole workspace took 16 minutes on the owner's Mac, while another build shared the machine, almost all of it the 215 mutants, run one at a time; crapper and dryer take seconds, and one file under a minute, `just test-cov` included (plan, appendix A.4). The first mutation run also compiles the dependencies once more, into `target/mutation`, which then keeps a second build of them. An agent passes the paths of its change.
- Cost: `ub-mode` loads whenever an agent changes code, so every such session carries its text, about 6 KB.
- Limit: each mutant runs its own crate's tests, so code that only another crate's tests reach, such as an HTTP route that `barras-api`'s e2e tests drive, shows survivors that may not be real gaps.
- Limit: `crates/xtask` is never mutated. mutator's workers link every entry of the repository but a few names, at any depth, among them `coverage`, `build`, `out` and `dist` (plan, appendix A.5). xtask's source holds `src/coverage/`, so xtask cannot compile in a worker, and every xtask file would fail before its first mutant. xtask is the repository's own check tool, not product code, and stays under the coverage bars. A production folder given one of those names would fail the same way.
- Mutants run with the developer's environment, Docker and network, so the tests must stay hermetic. A mutant that times out is killed with SIGKILL, which can leave a test's container running; the label `barras-test=1` finds it (ADR-0030).
- What the pins trust: the commit of each tool; the hash in the lock of each file from PyPI; for Python, the downloads that uv itself pins, so uv's version; for the grammar bundle, the SHA-256 in the committed manifest. A pull request that moves the manifest shows the SHA-256 that the release gives for it. The three tools build with a pinned setuptools, and `tree-sitter` and `tree-sitter-language-pack` install from wheels only. uv and git themselves stay unpinned, like Homebrew and rustup, on which `just setup` already relied.
- The Rust grammar is a native library that runs inside the three tools. It is checked against the manifest when it is downloaded; afterwards the cache in `tools/quality/.cache/` is trusted as it is.
- A pin moves in a pull request of its own, after reading the tool's changes since its commit: the commit or the version changes in `tools/quality/pyproject.toml`, and `uv lock` rewrites `tools/quality/uv.lock`. `tree-sitter-language-pack` moves only with its manifest: the release's `parsers.json` replaces the committed one, or the recipes refuse to run. The tools are young, with no releases and changes every day, so a newer commit may move the scores or break the recipe.
- cargo-deny never reads the Python tools: they run on the developer's machine and no binary links them, as with sqlx-cli. No check reads their lock for advisories.
- uv fetches the three tools with git over HTTPS, and their repositories are public. The recipes run git with no credential helper, no askpass program, no prompt, no system or global git settings and none passed by an outer `git -c`, and no network transport but HTTPS (plan, refinements 4 and 13). So the fetch reads no credential the machine stores, asks for none, and no `url.*.insteadOf` of the machine sends it elsewhere. The settings do not cover `~/.netrc` or uv's own credential store.
- These settings live in the recipes, not in the tools: run the tools only through `just quality`.
- The snapshots live on the machine that made them. Deleting `.metrics/` makes the next mutation run start over.
- ADR-0017, ADR-0018, ADR-0025 and ADR-0027 keep their Decisions.
