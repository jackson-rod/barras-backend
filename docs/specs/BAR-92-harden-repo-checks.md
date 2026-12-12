# BAR-92: Harden the repository checks

Date: 2026-12-12. Status: approved by the owner on 2026-12-12.

Ticket: BAR-92 (F-14), <https://trello.com/c/N4td4M3l>. Depends on BAR-3, merged into `develop`. Holds the fixes deferred from BAR-2, split from BAR-3 in its spec, section 3.6. Touches [ADR-0001](../adr/0001-record-architecture-decisions.md), [ADR-0018](../adr/0018-git-workflow.md), [ADR-0024](../adr/0024-enforcement-of-the-layer-rule.md) and [ADR-0025](../adr/0025-tickets-cards-and-merges.md), and changes none of their Decisions.

**Decided** marks what the owner said. **Call** marks a decision of this spec that the owner has not confirmed one by one; approving the spec accepts them.

## 1. Intent

The `cargo xtask` checks enforce the rules of ADR-0018, ADR-0024 and ADR-0025, and they have gaps. Some let a broken rule through, and others refuse an honest change. This ticket closes the gaps the BAR-2 review listed. Each fix comes with a test that fails before it.

After this ticket:

- `no-patch` reads the manifests with a TOML parser, so no way of writing a `[patch]` or `[replace]` table slips past it, and no text that only looks like one trips it.
- The attribution rule matches tool names as whole words, and catches the trailer and "made with" forms it misses today.
- A pull request title never passes as a merge or revert subject.
- `check-commits` cannot be handed a git option, and every subcommand has a test through the binary.
- `check-structure` looks inside nested folders and checks the ADR that a superseded ADR names.
- A violation that names no dependency reads cleanly and says what to do.

## 2. Scope

In scope, each with its section:

1. `no-patch`: a TOML parser, and the legacy `.cargo/config` (3.1, 3.2).
2. Attribution: whole-word names, more trailer forms, "made with" (3.3).
3. `check-pr`: no exemption for the title (3.4).
4. `check-commits`: `--end-of-options`; `check-branch HEAD`; tests through the binary for `check-branch`, `check-commits` and `check-arch` (3.5).
5. `check-structure`: nested folders, entries of `docs/adr`, `Superseded by` a missing ADR (3.6).
6. The line of a violation that has no dependency (3.7).
7. Docs (section 6).

Not in this ticket, as the card says (**Decided**, BAR-3 spec section 3.6): `deny.toml` changes, the order of the CI steps, `barras-kernel` at the member's path, a wider clippy rule on reading the environment, and the document fixes BAR-3 took. Also left out: a `revert` commit type, and any check on cargo configuration outside the repository.

## 3. Decisions

**Answered by the owner in this review (Decided, 2026-12-12):** every Call below is accepted. No form of AI attribution passes, a co-authored trailer in any spelling included (3.3). `check-branch HEAD` stays refused, with a clearer message (3.5).

What today's binary does, run on `develop` at `98f3443`:

| Input | Today | After |
| --- | --- | --- |
| A commit with a `Signed-off-by:` trailer whose person's name holds a listed tool name inside a longer word | refused | accepted |
| `Co-authored-by : <tool>`, with a space before the colon | accepted | refused |
| `> Co-authored-by: <tool>`, quoted | accepted | refused |
| `Made with <tool>` | accepted | refused |
| `check-pr` with the title `Merge branch 'x' into develop` | accepted | refused |
| `check-commits "--output=<file>"` | exit 0, and git **writes the file** | refused, nothing written |
| `check-branch HEAD` | refused, as a badly named branch | refused, with a message that says why |
| A crate folder outside `members` | `crates/adapters/x:  (not-a-member)` | `crates/adapters/x (not-a-member): ` and what to do |

CI is not open to the `check-commits` injection: its range starts with `origin/`. A person running the command by hand is, and that is enough to fix it.

### 3.1 `no-patch` reads the manifests with `toml_edit`, parsing alone (**Call**)

Today `top_level_tables` scans lines. It misses `["patch".crates-io]`, where an escape spells the key, and a `[patch]` on the first line after a byte-order mark. It reports a header-like line inside a multi-line string or inside a nested array.

- The check parses each file with `toml_edit`, with `default-features = false` and the `parse` feature alone. It reports each key at the root of the document named `patch` (and in `Cargo.toml`, `replace`), however it is written: a table header, a dotted key, an inline table, quoted, spelled with escapes, after a byte-order mark, or as an array of tables.
- `toml_edit` 0.25.19 is already in `Cargo.lock`, through `proc-macro-crate`, with exactly these features. Declaring it in `[workspace.dependencies]` and taking it in `xtask` adds one line to `Cargo.lock` and no package. `xtask` is outside hakari's traversal, so `workspace-hack` does not change. Its licence is MIT or Apache-2.0.
- A file that does not parse is an error that names the file, never a pass.
- One violation per key found, named as decoded: `Cargo.toml: patch (no-patch)`. The existing unit test keeps its cases and expects the decoded keys in place of the headers as written.
- Not chosen: keeping the line scan and patching each case. It already missed three forms; a parser cannot.

### 3.2 The legacy `.cargo/config` is read too (**Call**)

cargo 1.100.0 still reads `.cargo/config`, the name before `config.toml`, with a deprecation warning. When both files exist, it reads `.cargo/config` and **ignores** `config.toml`. So a `[patch]` there takes effect, and the check never looks.

- `no-patch` reads `.cargo/config` when it exists, as it reads `.cargo/config.toml`.
- Not chosen: refusing `.cargo/config` itself, under a new rule. Simpler, and it would also guard the `cargo xtask` alias and `SQLX_OFFLINE`, which that file would silently switch off. But it adds a rule to ADR-0024, and the card asks for the file to be read.

### 3.3 Tool names match as whole words; more forms are attribution (**Call**)

ADR-0018 says: no AI attribution in commits or pull requests. Its Decision does not change.

- A listed name matches only as a whole word: the characters on each side are not letters. So "precursor", and a person's name that holds a listed name inside it, pass. A name followed by digits, such as a model's version, still matches.
- A trailer is its key, then optional spaces or tabs, then `:`, in any case, after the characters before the first letter are trimmed: `>` of a quote, a list mark, an emoji. The words of the key may be joined by a hyphen or a space: `Co-authored-by`, `Co-authored by`.
- A line that starts, after the same trim, with "made with" or "made by" and names a tool is attribution, as "generated with" and "generated by" already are.
- Still refused, as regression cases in the tests: a tool's standard trailer with its no-reply address, and an emoji line "Generated with [<tool>](<link>)".
- Not chosen: refusing any line that names a tool. It would refuse honest text, such as a commit that changes how the repository talks to a model.

### 3.4 A pull request title is never exempt (**Call**)

ADR-0025 says the title becomes the subject of the commit on `develop` and follows the commit subject rule. The exemption for merge and revert subjects exists for the commits git and GitHub write on a branch. A title never is one, but `check-pr` reuses `check_commit_message` and exempts it.

- A new library function checks a pull request's text: the title by the subject rule alone, with no exemption, then attribution and skip markers over the whole text. `check-pr` calls it. `check-commit-msg` and `check-commits` keep the exemption.
- The cost: GitHub's revert button titles its pull request `Revert "…"`, which now fails. The author retitles it, such as `fix(BAR-<n>): revert the …`.

### 3.5 Git options, `check-branch HEAD`, and tests through the binary (**Call**)

- `check-commits` runs `git log --format=%H --end-of-options <range>`. git (2.24 and later) then reads the range as a revision, never as an option, and refuses one that starts with `-`. Checked with git 2.54: `--output=<file>` is refused and nothing is written.
- `check-branch HEAD` stays refused: what it does does not change, only its message. `git check-ref-format --branch HEAD` refuses the name. But `git push` accepts `refs/heads/HEAD` to a bare repository (checked), and whether GitHub does was not checked. Passing an explicit `HEAD`, as a detached `HEAD` passes, would let such a branch past CI, which passes the branch name. The message changes to say that `HEAD` names no branch, and to run the command without a name to check the current branch. Not chosen: passing it, as the card first suggested.
- New tests through the binary: `check-branch` (a good name, a bad one, `HEAD`; with no name, on a detached `HEAD` and on a badly named branch), `check-commits` (a good range, a bad commit named by its short hash, the injection) and `check-arch` (the real workspace passes). The tests that run git make a repository in a temporary folder, and remove from the command the variables that make git read another repository or configuration (`GIT_DIR`, `GIT_INDEX_FILE` and the like, which a hook sets). They point the global configuration at an empty file and give `user.name`, `user.email` and `commit.gpgsign=false` on the command line. Under `pre-push` they must not reach this repository.

### 3.6 `check-structure`: nested folders, the entries of `docs/adr`, superseded ADRs (**Call**)

- **Nested folders.** Today only the `.rs` files directly in `src/application` and `src/domain` must hold `#[cfg(test)]`. The module anatomy allows `src/application/services/`, and nothing looks inside. After: every `.rs` file at any depth under both folders, with these exemptions: `mod.rs` anywhere, `errors.rs` directly in `src/domain`, a file named `tests.rs`, and anything under a folder named `tests` (test code, ADR-0027). A symlinked folder is not followed.
- **`docs/adr` holds regular files.** Today a folder in `docs/adr` is skipped without a word. After: a folder, a symlink or a special file there is refused, as one in `migrations/` is.
- **`Superseded by ADR-NNNN`.** After: the ADR it names must exist and must not be the ADR itself.
- Not chosen: checking the ADR index for a superseded ADR's status. The index has no status column to agree with.

### 3.7 The line of a violation moves into the library (**Call**)

`main.rs` prints `{krate}: {dependency} ({rule})`. `not-a-member` and `unknown-location` have no dependency, so they print a double space and nothing to act on.

- `Violation` implements `Display` in the library, where a unit test covers it. With a dependency the line does not change. Without one: `{krate} ({rule}): {hint}`.
  - `not-a-member`: `list it in members of the root Cargo.toml, and in default-members unless only the tests or the checks use it; or remove the folder`.
  - `unknown-location`: `move it to a folder of the layer table in docs/standards/module-anatomy.md, or remove it`.
- The binary test of `check-arch` runs it on the real workspace, which passes: `workspace_root()` is fixed at compile time.
- Not chosen: a root argument to `check-arch`, as `check-coverage` has, to test the failing line through the binary. It adds a command line only tests use, for a line the library test already covers.

## 4. Tests

Test first: each test below is written, and fails, before its fix.

| Check | Where | Fails today because |
| --- | --- | --- |
| `no-patch` | `arch/manifests.rs` unit tests; `tests/arch_workspace.rs` | an escaped key and a byte-order mark pass; a header-like line in a multi-line string or a nested array is reported; `.cargo/config` is not read |
| Attribution | `git_rules.rs` unit tests; `tests/commit_message.rs` | "precursor" and the person's name are refused; the three forms of section 3 pass |
| `check-pr` | `tests/pr_text.rs` | a merge-like and a revert-like title pass |
| `check-commits` | new `tests/commit_range.rs` | the injection writes its file and exits 0 |
| `check-branch` | new `tests/branch_name.rs` | an explicit `HEAD` gets the generic message |
| `check-arch` | new `tests/arch_cli.rs`; `arch.rs` unit test of `Display` | the double space; no hint |
| `check-structure` | `structure.rs` unit tests; `tests/structure_repo.rs` | a nested file with no tests, a folder in `docs/adr` and a missing superseding ADR all pass |

The new files only add tests through the binary. `tests/` is not measured (ADR-0027), so the new library code is covered by its unit tests and by the binary tests that reach it.

## 5. Commands, CI and dependencies

- No command, hook or CI step changes. CI keeps passing the branch name to `check-branch` and `origin/<base>..HEAD` to `check-commits`.
- `Cargo.toml`: `toml_edit` in `[workspace.dependencies]`. `crates/xtask/Cargo.toml`: `toml_edit.workspace = true`. `Cargo.lock`: one line. `just hakari` changes nothing.

## 6. Docs

- `CLAUDE.md`: the attribution bullet (whole words, the trailer forms, "made with"); the pull request title, never exempt; the `no-patch` bullet (`.cargo/config`); the `check-structure` bullets (any depth, the entries of `docs/adr`, a superseded ADR).
- `CLAUDE.md`, the branch rule: a detached `HEAD` passes, and an explicit `HEAD` is refused, with why.
- `README.md` and `CONTRIBUTING.md`: the same rules where they state them.
- `docs/standards/module-anatomy.md`: the test rule at any depth.
- ADR-0024, Consequences: a pointer that `no-patch` parses the files and reads `.cargo/config` too. ADR-0025, Consequences: a pointer that a title never takes the exemption of the subjects git and GitHub write. Their Decisions do not change.
- Public text names no tool: `<tool>` stands for one, and "precursor" is the example of a word that passes.

## 7. Done when

- Each item of section 2 has a test that failed before its fix and passes after.
- `just verify` is green, the code review and the security review are answered, and the card is in `EN PRUEBA`.

## 8. Decisions to record

No new ADR: each fix makes a check do what its ADR already says. The two pointers of section 6 record where the enforcement reaches further than the Decision's words.

## 9. Left to the plan

- The exact messages, and the cases of each test.
- How the walk of nested folders shares `entries` with the rest of `structure.rs`.
- Which `toml_edit` type parses a document read-only.
- The list of git variables the tests remove.

## 10. Risks

- **This ticket checks itself.** Its own commits and its pull request's text pass through the new rules before it merges. That is a test, and a wrong rule shows up at once.
- **A revert pull request needs a new title** (section 3.4).
- **The repository's own names.** The repository's agent instructions file and its skills folder carry a listed name as a whole word. So a trailer, or a "generated" or "made" line, that mentions either is refused. That is true today, and "made with" and "made by" widen it. Commit bodies and pull request text name them in ordinary sentences.
- **A pull request into `main`.** CI runs `check-pr` on every pull request, whatever its base. A pull request from `develop` into `main` needs a title by the subject rule too.
- **Whole words miss a glued name.** A tool name inside a longer made-up word passes. Review catches the rest, as `CLAUDE.md` already says.
- **A listed name is also an ordinary word.** A trailer or a "made with" line that uses that word on its own is still refused. The cost is accepted, as it is today for a person who shares a listed name.
- **cargo configuration outside the repository is not read.** A `[patch]` in a parent folder's or the home folder's configuration is out of reach. CI's runner has none.
- **The git tests depend on git 2.24 or later**, for `--end-of-options`. CI and the developer machines run far newer ones.
