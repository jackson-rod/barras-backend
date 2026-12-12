# Credits

The **Summary** section's menu of visuals (pseudocode, call trees, component trees, file trees, Mermaid, diffs) and its placement guidance come from [Dex Horthy](https://github.com/dexhorthy)'s [`show-me`](https://github.com/humanlayer/humanlayer) skill, reproduced almost word for word and aimed at a diff instead of a live conversation. `pr` does not depend on `show-me` as a skill (it isn't part of this repo, and a hard dependency would break standalone installs), so the content is copied in rather than pointed at; this file is the attribution a dependency would otherwise have carried.

## Source

`pr` is the skill [`skills/engineering/pr`](https://github.com/mattpocock/skills/tree/bbadaa631c37af594e5a05c9cefacd9956136b18/skills/engineering/pr) of [mattpocock/skills](https://github.com/mattpocock/skills) by Matt Pocock, taken at commit [`bbadaa6`](https://github.com/mattpocock/skills/commit/bbadaa631c37af594e5a05c9cefacd9956136b18) and adapted for barras-backend. The paragraph above and the frontmatter's credits are upstream's, kept as published.

`show-me` is published in [humanlayer/skills](https://github.com/humanlayer/skills), at `plugins/show-me/skills/show-me/SKILL.md`, the path in the frontmatter's credits. Both are under the MIT licence: [LICENSE](LICENSE) holds Matt Pocock's notice, then HumanLayer's, from humanlayer/skills at commit [`4d69d20`](https://github.com/humanlayer/skills/tree/4d69d20f6e9b57b4fcf0d501ccfb1be961f0f329).

## Adaptations

The changes to the upstream `SKILL.md`, decided in [the BAR-93 spec](../../../docs/specs/BAR-93-agent-skills.md), section 5.2. Every other line is as published, the menu of views, its guidance, the tiers of Evidence and the door and blast radius of Merge Danger included.

- Frontmatter: `license: MIT` is added; `name`, `description` and the credits stay as published.
- The template: the skill's own Markdown block gives way to the repository's `.github/pull_request_template.md` (Ticket, Summary, Evidence, Merge Danger, Definition of done), whose four boxes are ticked only when true.
- The template's HTML comments: removed from the description handed over, since they guide the author and a squash merge may take the description as the commit's body.
- The title and the text: the title reads `type(BAR-<n>): description` (ADR-0025); the title, a blank line and the description go into a file outside the repository, and `cargo xtask check-pr <file>` must exit 0 on it before the owner sees them; no AI attribution and no skip-CI marker.
- Who opens it: an agent pushes and opens a pull request only when the owner asks in that conversation (ADR-0018); the owner usually opens it in the browser, so the agent gives the compare link, the title and the checked description, and the owner merges it by squash.
- The glossary: `docs/glossary.md`, not `GLOSSARY.md`.
- Summary: one line names the views that fit this backend most often: a call tree from handler to use case, port and adapter; a file tree; a diff.
- Evidence: one paragraph says that here it is usually execution (the failing then passing test, `just verify`, an HTTP exchange through the e2e `TestClient`), and a screenshot only when the app shows the change.
- Evidence: the description is public, and an edit does not erase what it held, so it never takes a token, a password, a database URL, a `.env` value or anyone's personal data.
- Merge Danger: one paragraph names this repository's one-way doors: a merged migration (ADR-0030), a renamed error code (ADR-0006), a breaking change to `openapi.json` (ADR-0002), deleting data.
