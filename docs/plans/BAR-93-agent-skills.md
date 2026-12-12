# BAR-93: Agent skills: ub-mode and pr, implementation plan

Date: 2026-11-28. Spec: [`docs/specs/BAR-93-agent-skills.md`](../specs/BAR-93-agent-skills.md), approved by the owner on 2026-11-28. Branch: `chore/BAR-93-agent-skills`.

The spec says what and why; this plan says in which order, with which tests, and what each task leaves behind. Where the plan and the spec disagree, the spec wins until a refinement below says otherwise.

## How the work runs

- Test first wherever there is code: the step writes the failing test, sees it fail for the right reason, then changes the code. The shell of the two recipes is proven by running it; its output is the pull request's Evidence (spec §9).
- Each task is built by a subagent that loads the `agent-skills` skills it needs (`test-driven-development`, `incremental-implementation`, `documentation-and-adrs`), and reviewed by `agent-skills:code-reviewer` before it counts as done. Task 1, which touches `.github/`, and Task 2, which touches `just setup` and brings outside code onto the machine, are also reviewed by `agent-skills:security-auditor`. Findings are fixed, or answered with a reason. A whole-branch review closes the plan (Task 6).
- The subagents work in this branch's worktree, each on files no other task touches, and commit nothing: the session reviews each task's files and commits them through the hooks. Tasks 1 to 4 can run at the same time; Task 5 describes what they built, so it comes after them.
- Every cargo and just command runs with `CARGO_TARGET_DIR` set to a folder outside the BAR-5 checkout, and only this worktree uses that folder: two checkouts that share one break `just test-cov` (appendix A.6).
- Docker Desktop runs for `just test-cov`, `just quality` and `just verify`.
- Commits read `type(BAR-93): lower-case description`, go through the hooks, and carry no attribution (ADR-0018). Nothing is pushed until the owner says so.

## Refinements of the spec

From the spike (appendix A, 2026-11-28):

1. **Spec §7.2, the grammars are pinned too.** crapper and dryer parse Rust with `tree-sitter-language-pack`, whose 1.x releases ship no grammar: the first parse downloads a bundle of compiled grammars for the platform from the project's GitHub release and checks it against the SHA-256 in a manifest it also downloads (A.2). The lock file pins the package, not that bundle. So the repository commits the manifest published with the locked version, as `tools/quality/parsers.json`, and both recipes point the package at it (`TREE_SITTER_LANGUAGE_PACK_MANIFEST_URL=file://…`) and at a cache folder only they write (`TREE_SITTER_LANGUAGE_PACK_CACHE_DIR=tools/quality/.cache`): every bundle is then checked against a hash the repository holds, and no manifest or library another program cached is ever read. `just setup` fetches the Rust grammar once, so `just quality` needs no network afterwards. The recipes refuse to run when the manifest's version differs from the installed package's. Version 0.13.0, the last that bundled its grammars, cannot be used: crapper and dryer import its `download` function, which only 1.x has.
2. **Spec §7.3, the files are listed for the tools.** The recipe hands the three tools the production sources by name, 85 files today (A.3). Left to walk the tree, crapper and dryer skip every `tests` folder, but mutator skips one only at the top of the repository, so it would mutate the integration tests of every crate.
3. **Spec §7.3, the mutants' target folder** (replaced after the code review of Task 2, refinement 11). mutator's workers link every file of the repository except `target/` (A.5). Without `CARGO_TARGET_DIR`, each worker would build every dependency from scratch, and mutator makes new workers for every file. The first design shared the developer's target folder; refinement 11 says why that is wrong and what replaced it.
4. **Spec §7.2, no stored credential.** uv fetches the three tools with git over HTTPS. The repositories are public, so the recipes run uv with an empty `credential.helper` and `GIT_TERMINAL_PROMPT=0`: the fetch never reads a credential the machine stores, nor asks for one.
5. **Spec §7.3, the time it takes.** Measured on the owner's Mac (A.4): crapper 4.6 seconds over the 85 files, the grammar download included; dryer under a second; mutator 7 seconds for `crates/kernel/src/page.rs` (9 mutants) and about nine minutes for the 215 mutants outside `crates/xtask` (refinement 6), both with parallel workers sharing builds, which refinement 11 rules out: the full run of Task 2 gives the time the README quotes.
6. **Spec §7.3, mutation leaves `crates/xtask` out.** mutator's workers never link an entry named `coverage`, nor `build`, `out` or `dist`, at any depth (A.5), and `crates/xtask/src/coverage/` is a folder of xtask's source. So in a worker xtask does not compile, and every xtask file fails before its first mutant, which stops the run with exit 2. The recipe hands mutator the production sources minus `crates/xtask/`; crapper and dryer still read all of them. xtask is the repository's own check tool, not product code, and its tests stay held by the coverage bars. No other production folder has one of those names today; a test in Task 2 is not worth it, but the recipe's comment names the rule so that a new folder called `build` or `out` is understood.

From the reviews of Task 1 (2026-11-29):

7. **Spec §6, the template.** Evidence opens with a comment saying the text is public, and that editing it later does not erase it, so it never holds a token, a password, a database URL, a `.env` value or anyone's personal data: a pull request's description is mailed to watchers, kept in its edit history, and printed in the log of every CI run that checks it. The Door comment names deleting data as a one-way door too, as the `pr` skill does. The test takes the four boxes from the Definition of done section, holds the whole template to four boxes, and also runs `check-pr` on the template with CRLF line endings, the way GitHub stores a description.

From the review of Task 3 (2026-11-29):

8. **Spec §5.2, who opens the pull request.** Spec §4.2 lets an agent push or open a pull request when the owner asks in that conversation, as ADR-0018 does; §5.2 said an agent never opens one. Both skills now say what ADR-0018 says: no push and no pull request unless the owner asks in that conversation; the owner usually opens it in the browser, so the agent hands over the link, the title and the checked description.
9. **Spec §5.2, the description handed over.** The `pr` skill removes the template's HTML comments from the description it hands over, since a squash merge may take the description as the commit's body, and repeats the template's warning against pasting secrets into Evidence (refinement 7).
10. **If this ADR is renumbered** (spec §3.2), the skills and their credits cite ADR-0032 in plain text: the rename searches the whole tree for `ADR-0032` and `0032-`, not only the links.

From the code review of Task 2 (2026-11-30):

11. **Spec §7.3, mutants never share a build.** cargo keys a workspace member by its path inside the workspace and decides freshness by file times. On one shared target folder, mutator's parallel workers can test a mutant with another mutant's build (the reviewer reproduced a breaking mutant reported `Fresh` and passing), and the last mutant's build of a crate stays in the folder, where the next build of a crate that depends on it, or a later normal build, can pick it up. So the recipe runs mutator once per crate, with one worker, on a target folder of its own, `target/mutation`, and runs `cargo clean -p` on that crate in that folder before and after: the baseline always builds the crate from the real sources, no mutant's build of it outlives its run, and the developer's target folder never sees one. The dependencies, never mutated, stay compiled between runs. The spike's mutation results (A.4) predate this and are replaced by the runs of Task 2.
12. **Spec §7.2, the environment is the lock, exactly.** The helper runs `uv run --locked --exact`, so a package the lock no longer names leaves the environment.
13. **Refinement 4, what the git settings really block.** `GIT_TERMINAL_PROMPT=0` only stops the terminal prompt. The recipes also run git with `GIT_ASKPASS=` empty, which skips any askpass program, and with no system or global configuration (`GIT_CONFIG_NOSYSTEM=1`, `GIT_CONFIG_GLOBAL=/dev/null`): no credential helper and no `url.*.insteadOf` of the machine applies.

From the security review of Task 2 (2026-12-06):

14. **Spec §7.2, everything the tools run is pinned or refused.** uv builds the three tools from git with setuptools, which the lock did not pin: `build-constraint-dependencies` pins it, `exclude-newer` caps what a new resolution may take, and `no-build-package` makes `tree-sitter` and `tree-sitter-language-pack` install from wheels only, never from a source build with unpinned tools. The helper also clears what the shell could slip in: settings passed by an outer `git -c` (`GIT_CONFIG_PARAMETERS`), any git protocol but HTTPS (`GIT_ALLOW_PROTOCOL=https`), an environment elsewhere that `--exact` would prune (`UV_PROJECT_ENVIRONMENT` set to `tools/quality/.venv`), a grammar folder the package would search before its checked cache (`TREE_SITTER_LANGUAGE_PACK_LIBS_DIR` set to that cache), and Python's search path (`PYTHONPATH`, `PYTHONHOME` unset; the version check runs `python -I`). What stays out of reach is said in ADR-0034: `~/.netrc`, uv's own credential store, and uv, git and Homebrew themselves.

From the merge of BAR-5 (2026-12-08):

15. **The ADR is ADR-0034.** BAR-5 merged into `develop` first, as `24c3d50`, with ADR-0032 and ADR-0033. This branch merged `develop`, resolved the conflicts in `CLAUDE.md`, `README.md`, `CONTRIBUTING.md`, the ADR index and the `justfile` by keeping both sides, and renumbered its ADR: the file, its title line, its index row, and every mention of it, found by searching the tree, while the mentions of BAR-5's ADR-0032 stay. The glossary's quote, tick and replay rows now say Valkey, as `develop` does. The merge also brought BAR-5's fix of the serde_json advisories and the yanked pin-project-lite.

## Task 1: The pull request template and its test

Files: `crates/xtask/tests/pr_text.rs`, `.github/pull_request_template.md`.

1. Test first, in `pr_text.rs`: read `.github/pull_request_template.md` from the workspace root (`xtask::arch::workspace_root`), put the title `chore(BAR-93): give the pull request template the sections of the pr skill` and a blank line before it, run `check-pr` through the existing helper, and expect exit 0. Then expect the `## ` headings to be exactly Ticket, Summary, Evidence, Merge Danger and Definition of done, in that order, and the lines starting with `- [` to be four unticked boxes that begin with `Tests per layer`, `OpenAPI metadata`, `Docs` and `` `just verify` is green ``. Run it: it fails on today's template, naming the headings.
2. Write the template of spec §6, keeping today's four boxes word for word. Run the test again: it passes. Run `just test`.

Done when: the test passes, `just lint` is clean, and the reviews are answered (code reviewer, security auditor).

## Task 2: The quality tools

Files: `tools/quality/pyproject.toml`, `tools/quality/.python-version`, `tools/quality/uv.lock`, `tools/quality/parsers.json`, `justfile`, `.gitignore`.

1. `tools/quality/`: the virtual project of appendix A.1, with a comment that says what pins what and how to move a pin (spec §7.2); `.python-version` with `3.13.18`; `uv lock`; `parsers.json`, the manifest published with the locked `tree-sitter-language-pack` (A.2), byte for byte.
2. `.gitignore`: `.metrics/`, `/tools/quality/.venv/`, `/tools/quality/.cache/`, `/.claude/settings.local.json`, `/.claude/worktrees/` (spec §7.5).
3. `just setup`: first, fail with `install uv first, as README.md says` when `uv` is missing, before anything installs; last, `uv sync --locked --project tools/quality`, then fetch the Rust grammar through the pinned manifest (refinement 1).
4. `just quality [paths…]`, after `test-cov`:
   - the production sources as spec §7.3 defines them, from `git ls-files`; given paths, only those files and the ones under the folders named, failing on a path under which there is none;
   - the manifest's version checked against the installed package's;
   - `crapper --use-existing-coverage` and `dryer --threshold 0.8` on those files, and `mutator --use-existing-coverage` on those outside `crates/xtask/` (refinement 6), skipped with a line that says why when none is left, through `uv run --locked --project tools/quality`, with the manifest, the cache folder (refinement 1), the shared target folder (refinement 3) and the credential settings (refinement 4);
   - mutator's exit 3, survivors, counts as a written report; any other failure of a tool fails the recipe.
5. Run `just setup`'s new lines, then `just quality crates/kernel`, `just quality crates/kernel/src/page.rs` and `just quality nowhere` (which must fail naming the path), and keep the output for the Evidence.

Done when: those runs behave as spec §7.3 says, `just verify` does not run the tools, `git status` shows nothing they wrote, and the reviews are answered (code reviewer, security auditor).

## Task 3: The two skills

Files: `.claude/skills/ub-mode/SKILL.md`, `LICENSE`, `CREDITS.md`; `.claude/skills/pr/SKILL.md`, `LICENSE`, `CREDITS.md`.

1. `ub-mode`: the upstream `SKILL.md` of commit `3da62bf` with the changes of spec §4.2, and nothing else changed; `license: MIT` in its frontmatter; the upstream `LICENSE` byte for byte; `CREDITS.md` as spec §4.3 says.
2. `pr`: the upstream `SKILL.md` of commit `bbadaa6` with the changes of spec §5.2, its frontmatter kept, `license: MIT` added; `LICENSE` with Matt Pocock's notice and HumanLayer's (spec §5.3); `CREDITS.md` with the upstream credits and the adaptations.
3. Check that each `SKILL.md` parses as YAML frontmatter plus Markdown, that `name` matches its folder, and that the description stays under Claude Code's 1,536 characters.

Done when: a diff against each upstream file shows only the changes the spec lists, and the review is answered (code reviewer).

## Task 4: The glossary

File: `docs/glossary.md`.

1. Read the foundation design, the ADR index and its ADRs, the schema, the standards and `CLAUDE.md`. Write the groups of spec §8: each term, one line that defines it, and where it is decided. No term the documents do not use.

Done when: every definition matches its source, and the review is answered (code reviewer).

## Task 5: ADR-0034 and the docs

Files: `docs/adr/0034-agent-skills-and-local-quality-tools.md`, `docs/adr/README.md`, `CLAUDE.md`, `README.md`, `CONTRIBUTING.md`, `docs/README.md`, `docs/backlog/work-plan.md`.

1. ADR-0034, `Accepted` (the owner decided it, spec §3): Context, Decision, Consequences, as spec §13 lists, with the refinements above; its row in the index.
2. The docs of spec §11, each saying what Tasks 1 to 4 built, measured where a number is given: the time of a mutation run comes from appendix A.4.

Done when: `just check-structure` passes, every command a doc names exists, and the review is answered (code reviewer).

## Task 6: Whole-branch verification and review (gate)

1. `just verify`, green.
2. `just quality` over the whole workspace, its three reports kept for the Evidence.
3. `agent-skills:code-reviewer` over the whole branch against `develop`; findings fixed or answered.
4. The pull request's title and description, written with the `pr` skill and the new template, checked with `cargo xtask check-pr`.
5. The card to `EN PRUEBA`. Stop for the owner's word on pushing.

## Appendix A: what the spike found

Run on 2026-11-28 on the owner's Mac (Apple silicon, macOS), with uv 0.13.10 from Homebrew, against a `git archive` copy of this branch at `e366bd1`, in the session's scratchpad.

### A.1 The pinned environment

```toml
[project]
name = "barras-quality-tools"
version = "0.0.0"
requires-python = "==3.13.*"
dependencies = ["crapper", "dryer", "mutator"]

[tool.uv]
package = false
required-version = ">=0.13"

[tool.uv.sources]
crapper = { git = "https://github.com/unclebob/crapper", rev = "fdd0c01387e4211c74b23c2cdd11c06d90883838" }
dryer = { git = "https://github.com/unclebob/dryer", rev = "ad371d460854b937039410d2c3889a4da94a753a" }
mutator = { git = "https://github.com/unclebob/mutator", rev = "264dc965fa79b60942018143e7e323b517635a69" }
```

- `uv lock` resolved six packages: the project, the three tools at those commits, `tree-sitter` 0.27.0 and `tree-sitter-language-pack` 1.28.0, each wheel and source archive with its SHA-256. `uv sync --locked` took 5 seconds and downloaded CPython 3.13.18 (24.3 MiB) the first time; the environment holds 7 MB.
- mutator imports crapper from the same environment, so it needs no checkout of crapper beside it.

### A.2 The grammars

- `tree-sitter-language-pack` 1.x reads `https://github.com/xberg-io/tree-sitter-language-pack/releases/download/v<version>/parsers.json`, or the URL in `TREE_SITTER_LANGUAGE_PACK_MANIFEST_URL`, which may be `file://`. The manifest names one bundle per platform, `parsers-<platform>.tar.zst`, with its URL, SHA-256 and size; the package refuses a bundle whose hash differs (`ChecksumMismatchError`).
- The manifest of v1.28.0 is 29,981 bytes, SHA-256 `4a3dd08e2c47b92036de4d4aee2a5bf990faa9ccbcbfadded6f869b074c524b1`. Bundles: macOS arm64 26.7 MB, macOS x86_64 22.8 MB, Linux x86_64 23.7 MB, Linux aarch64 23.0 MB.
- The cache sits under `TREE_SITTER_LANGUAGE_PACK_CACHE_DIR`, or the platform's cache folder, as `tree-sitter-language-pack/v<version>/` with `manifest.json`, `bundles/` and `libs/`. A library already in `libs/` is loaded with no check and no network, and a cached `manifest.json` of the same version is read before the URL: hence a cache folder of the repository's own.
- With the manifest as a `file://` URL and a fresh cache, the first crapper run downloaded the macOS arm64 bundle, checked it, and extracted `libtree_sitter_rust_orchard.dylib`; the cache held 28 MB.
- A copy of the manifest with a wrong SHA-256 for the macOS arm64 bundle made the download fail with `ChecksumMismatchError: … expected 0000…, got 4609cff6…`, and nothing was extracted.
- A cache folder with mode 0755 works: the package creates its own `tree-sitter-language-pack/` inside it with mode 0700.
- Version 0.13.0 bundles every grammar in a 33 MB wheel, but has no `download` function, which crapper and dryer import.

### A.3 The files

- 85 production sources, listed with the rules of spec §7.3: `apps/api` 5, `apps/ingest` 4, the HTTP adapter 29, the postgres adapter 8, the providers, realtime and redis adapters 1 each, `crates/bootstrap` 9, `crates/kernel` 8, `crates/xtask` 19.
- mutator's scan found 378 mutation sites in them: `crates/xtask` 163, the HTTP adapter 139, the postgres adapter 41, the kernel 22, `apps/api` 6, `crates/bootstrap` 6, `apps/ingest` 1. Its scan of `crates/kernel/src/page.rs` listed no site inside `#[cfg(test)]` code.

### A.4 The runs

- crapper over the 85 files with the coverage of `just test-cov`: exit 0 in 4.6 seconds, the grammar download included; a table, worst first, and `.metrics/crap.edn`.
- dryer at 0.8 over the 85 files: exit 0 in 0.85 seconds; 41 pairs, and `.metrics/dry.edn`.
- mutator on `crates/kernel/src/page.rs`: 9 mutants, 9 killed, exit 0, in 7.3 seconds, each mutant judged by `cargo test` in `crates/kernel`; `.metrics/mutate/barras_kernel/page/*.edn`.
- After the review of Task 2 (refinement 11), `just quality` over the whole workspace, on 2026-12-06, with another session building on the same machine: exit 0 in 16 minutes 21 seconds, `just test-cov` included. mutator, crate by crate, one mutant at a time: `apps/api` 6 of 6 killed; `apps/ingest` 1 of 1; the HTTP adapter 130 killed, 9 survived, 93.5%; the postgres adapter 40 killed, 1 survived, 97.6%; the providers, realtime and redis adapters no site; `crates/bootstrap` 5 killed, 1 survived, 83.3%; the kernel 22 of 22. In all, 204 killed and 11 survived of 215, where the run below, with parallel workers sharing builds, counted 7 survivors. One file (`crates/kernel/src/page.rs`, or its absolute path) took 36 to 44 seconds, the kernel 46 seconds, `crates/xtask/src/git_rules.rs` 34 seconds with mutation skipped; after each, `target/mutation` held nothing of the crate mutated.
- The spike's run, before that review: mutator on the 85 files: 9 minutes 10 seconds, exit 2. Outside `crates/xtask`: 215 mutants, 208 killed, 7 survived, 96.7%. The survivors: 4 in `crates/adapters/http/src/testing/test_client.rs`, 2 in `crates/adapters/http/src/server.rs`, 1 in `crates/bootstrap/src/runtime.rs`. Every xtask file failed in its worker before any mutant, with `error[E0583]: file not found for module source` and `sources` in `crates/xtask/src/coverage.rs` (A.5, refinement 6), and that failure gave the exit 2. Other work shared the machine during the run, so the time is an upper bound.

### A.5 mutator's workers

- Each worker is `target/mutation-workers/run-<uuid>/worker-<n>`: the mutated file a private copy, every other entry a link to the repository. The baseline runs once in the repository, then once in a worker on the unmutated copy.
- The entries never linked, at any depth (`SKIP_LINK` in `src/mutator/workers.py`): `.git`, `.hg`, `.svn`, `.idea`, `.venv`, `venv`, `target`, `dist`, `build`, `out`, `coverage`, `.metrics`, `__pycache__`, `.pytest_cache`, `.mypy_cache`, `.clj-kondo`, `.gradle`, `.build`, `.swiftpm`, `DerivedData`. A worker therefore has no `.git` either.
- A test command given with `--test-command` runs from the repository's root; the default for Rust runs `cargo test` in the folder of the nearest `Cargo.toml`, the crate's own. The recipe keeps the default: from the root, `cargo test` would test only the default members, which leave out `xtask`.

### A.6 Two checkouts, one target folder

- `just test-cov` in the copy, with the `CARGO_TARGET_DIR` this worktree also used, ran all 867 tests and wrote `lcov.info`, but `check-coverage` failed: the report named no line of `apps/api/src/cli.rs`, which only the process tests reach. Two workspaces with the same package names had built into one target folder: run again with a target folder of its own, `just test-cov` in the same copy passed in 50 seconds, every crate over its bar, 96.8% in total. The plan's runs give this worktree a target folder of its own.
