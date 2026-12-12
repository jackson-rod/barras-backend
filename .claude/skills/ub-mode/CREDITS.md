# Credits

`ub-mode` is [unclebob/ub-mode](https://github.com/unclebob/ub-mode) by Robert C. Martin, taken at commit [`3da62bf`](https://github.com/unclebob/ub-mode/tree/3da62bf3fcfd2034de41f30d920d2739e566171f) and adapted for barras-backend. It is published under the MIT licence; [LICENSE](LICENSE) is its notice, as published.

By its author's account, in its README, `ub-mode` "is loosely based on portions of [@poteto](https://github.com/poteto)'s rules (`poteto-mode` / `pstack`)".

## Adaptations

The changes to the upstream `SKILL.md`, decided in [the BAR-93 spec](../../../docs/specs/BAR-93-agent-skills.md), section 4.2. Every other line is as published.

- Frontmatter: the description also calls for the skill whenever code is written or changed in this repository, besides `/ub-mode`; `license: MIT` is added.
- A first line under the title: the skill is adapted for barras-backend, and where it and `CLAUDE.md`, an ADR or a repository check differ, the repository wins.
- Model the Domain: the glossary is `docs/glossary.md`, and a change that brings a new domain term adds it there.
- Crapper, Dryer, Mutator: one `just quality <paths of the change>` run gives the three reports; their figures (a CRAP score under 10, no duplicate pair at 0.8 or above, zero surviving mutants) are the targets for the code written or changed, not gates, until the owner sets thresholds (ADR-0034).
- Crapper, on the `just quality` line: mutator leaves out `crates/xtask`, which its workers cannot build (ADR-0034).
- Crapper, on the `just quality` line: the three tools run only through `just quality`, never by hand (ADR-0034).
- Mutator: a survivor in code that only another crate's tests reach, such as an HTTP route that `barras-api`'s e2e tests drive, may not be a real gap, since each mutant runs its own crate's tests.
- Keep a Log: the log is reported to the owner in the conversation, and its proof goes into the pull request's Evidence.
- Worktree Cleanup: what this repository leaves behind: worktrees under `.claude/worktrees/`, a `.profraw` file outside `target/`, and containers labelled `barras-test=1` or `barras-throwaway=1`.
- Worktree Cleanup: those containers are removed only when no test and no `db-*` command is running in any checkout on the machine, since every checkout shares the labels.
- Commit and Push: "Push to the main line at the end." gives way to the repository's rules: commits through the hooks, the subject `type(BAR-<n>): description`, no AI attribution or skip-CI marker, no push or pull request unless the owner asks, no push to `main` or `develop`, and pull requests into `develop` that the owner merges by squash (ADR-0018, ADR-0025).
