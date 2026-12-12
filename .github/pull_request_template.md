<!-- The title becomes the commit on develop (the pull request is merged by squash) and must read type(BAR-n): description, as in feat(BAR-15): add email sign-up with a verification code. .claude/skills/pr/SKILL.md says how to fill each section. -->

## Ticket

BAR-n:
Trello:

## Summary

<!-- The smallest view that makes the change clear: a call tree, a file tree, a diff, pseudocode or a Mermaid diagram, each beside one line of text. -->

## Evidence

<!-- This text is public, and editing it later does not erase it: never paste a token, a password, a database URL, a .env value or anyone's personal data. -->

- **Before:** <!-- the failing test run, or the output before the change -->
  **After:** <!-- the passing test run, or the output after it -->

## Merge Danger

**Door:** <!-- one-way or two-way. A merged migration, a renamed error code, a breaking change to openapi.json or deleting data is one-way. -->

**Blast Radius:** <!-- one word, then what could break and for whom -->

## Definition of done

- [ ] Tests per layer: domain types tested directly, use cases with fake ports, mappers round trip, routes through e2e, every adapter to an outside system with a contract test, errors asserted by `code`.
- [ ] OpenAPI metadata on every route, including its error codes and the permission and plan feature it needs.
- [ ] Docs: the module `README.md` is current, and a new or changed decision is an ADR listed in the index.
- [ ] `just verify` is green locally and in CI.
