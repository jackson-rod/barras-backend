# ADR-0053: Rules by area

Status: Accepted
Date: 2026-12-23

## Context

- `CLAUDE.md` restates the ADRs for whoever changes the code. It grew from 27,450 bytes on 2026-11-15 to 169,792 on 2026-12-23.
- An agent session loads it whole at its start and after each compaction, and so do most subagents: about 66,000 of the 110,479 tokens a session started with (BAR-110 spec §2).
- A file under `.claude/rules/` that names paths loads when a session reads or writes a file of those paths. It does not load on every shell command, nor in a copy of the repository.
- The owner approved the BAR-110 spec on 2026-12-23, on the condition that nothing important is given up.

## Decision

- `CLAUDE.md` holds what every change needs, and an index of the areas. Each area's rules are in one file of `.claude/rules/`, whose `paths` name the files it is for. Both bind alike, and an ADR outranks both.
- The rules that guard data and money stay in `CLAUDE.md`, whole: what never reaches a log or a message, errors, money, time and ids, and forward-only migrations.
- A new rule goes in its area's file, and in `CLAUDE.md` only when every change needs it. A new area gets a file and a row of the index.
- `CLAUDE.md` and each rules file stay under 20,000 bytes. Review holds the limit; no check does.
- A rule stays written where it is read. It becomes a link only when a standard states the same text, as the module tree and the dependency table of `docs/standards/module-anatomy.md`.
- Whoever hands work to a subagent or a reviewer names the rules files that apply.

## Consequences

- A session starts with far less, and gets an area's rules when it reaches the area.
- A session that reaches a file only through the shell, or plans before it opens one, may miss an area's rules. The index says to read them first; nothing forces it.
- A change across every layer still loads most of the rules, a few at a time.
- A pattern that matches no file loads nothing, and nothing fails: whoever moves a folder updates the `paths` that name it.
