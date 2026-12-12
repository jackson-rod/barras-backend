---
name: pr
description: "Use when writing a PR body."
license: MIT
metadata:
  credits:
    skill: show-me
    author: Dex Horthy
    organisation: Humanlayer
    url: "https://github.com/humanlayer/skills/blob/main/plugins/show-me/skills/show-me/SKILL.md"
---

Use the repository's template, `.github/pull_request_template.md`, for writing the PR body. Fill its sections, Ticket, Summary, Evidence, Merge Danger and Definition of done; keep its four definition-of-done boxes, and tick each only when it is true. Remove its HTML comments from the description you hand over: they are guidance for the author, and a squash merge may take the description as the commit's body.

The title reads `type(BAR-<n>): description` (ADR-0025). Before the owner sees them, write the title, a blank line and the description to a file outside the repository, and run `cargo xtask check-pr <file>`: it must exit 0. Neither carries AI attribution or a skip-CI marker.

An agent pushes and opens a pull request only when the owner asks in that conversation (ADR-0018). The owner usually opens it in the browser, so the agent gives the link `https://github.com/jackson-rod/barras-backend/compare/develop...<branch>?expand=1`, the title and the checked description; the owner merges it by squash.

## Sections

Skip all preambles and keep prose brief. Use the user's domain language from `docs/glossary.md`.

### Summary

Pick the smallest view that makes the key point clear.

- Show logic or an algorithm as pseudocode:

```text
on(save)
  if content is unchanged
    return cached result
  write new content
  return fresh result
```

- Show runtime control flow as a call tree:

```text
submitForm
  createSession
    persistPrompt
    launchAgent
  navigateToSession
```

- Show UI structure as a component tree, including state and module boundaries that matter:

```text
<SessionPage> (apps/example/src/routes/session.tsx)
  useSessionEvents()
  <SessionToolbar>
    <RunSkillButton> (packages/ui)
```

- Show file responsibility or a broad refactor as a shallow file tree:

```text
src/
├── commands/       # parses user actions
├── sessions/       # owns session state
└── transport/      # sends API requests
```

- Show component interaction, control flow, or data flow with Mermaid:

```mermaid
sequenceDiagram
    participant User
    participant UI
    participant Daemon
    User->>UI: choose command
    UI->>Daemon: send expanded prompt
    Daemon-->>UI: stream result
```

- Use `diff` when the point is what changes and the surrounding shape already exists. Match the diff shape to the topic.

For a component change:

```diff
 <SessionPage>
   useSessionEvents()
   <SessionToolbar>
+    <RunSkillButton />
   <SessionTimeline>
+    <SkillResultCard />
```

For a file-layout change:

```diff
 src/
 ├── commands/
+│   └── show-me.ts       # expands the slash command
 ├── sessions/
-└── transport.ts
+└── transport/
+    ├── client.ts
+    └── stream.ts
```

For a call-tree or call-stack change:

```diff
 submitForm
   createSession
     persistPrompt
+    expandSkillMention
     launchAgent
-  navigateToSession
+  navigateToSession
+    subscribeToEvents
```

For a state or control-flow change:

```diff
 on(save)
-  write content
+  if content is unchanged
+    return cached result
+  write new content
+  invalidate cache
```

- Show the whole block when most of it is new, when omitted context would hide ownership or order, or when the user needs a copyable target shape:

```ts
function expandSkill(command: string): string {
  const skillName = command.slice(1);
  return `use the ${skillName} skill`;
}
```

#### Guidance

Place each visual next to the short text it supports. Keep only the calls, files, props, states, and boundaries needed to answer the user's current question or the options to resolve the current discussion point.

You may use one of these, you may use several, it is unlikely you will use all of them. Use your judgement and don't overwhelm the user.

In this backend the views that fit most often are a call tree from handler to use case, port and adapter; a file tree; and a diff.

### Evidence

Concrete evidence that the change works. Show a before and after.

Screenshots are S-tier - when the environment is set up for it and the change is visual.

Execution-based evidence is A-tier. Test results, console output. Show the exact test that now fails and passes, using pseudocode.

In this backend evidence is usually execution: the test that failed and now passes, the output of `just verify`, an HTTP exchange through the e2e `TestClient`. A screenshot fits only when the app shows the change.

The description is public, and editing it later does not erase it: never paste a token, a password, a database URL, a `.env` value or anyone's personal data.

### Merge Danger

Describe whether it's a one-way or two-way door. You can walk back through two-way doors, but not one-way doors. A PR that is cheap to roll back is lower risk. Changes that involve destructive actions or hard-to-reverse decisions are one-way doors.

In this backend one-way doors include a merged migration (forward-only, ADR-0030), a renamed error code (public API, ADR-0006), a breaking change to `openapi.json` (the contract with the app, ADR-0002), and deleting data.

The blast radius is the potential impact or scope of the changes introduced by this PR. Consider all possibilities. Examples are layout shift, breakages for consumers, mobile responsiveness, etc.
