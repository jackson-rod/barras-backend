---
paths:
  - "docs/adr/**"
---

# Decision records

## When something is not covered

- An ADR is `docs/adr/NNNN-kebab-case-title.md` with the next free number: numbers start at 0001, are unique and leave no gap. Its first line is `# ADR-NNNN: Title` (ADR-0001; `check-structure`).
- Its status line is `Status: Proposed` until the owner accepts it, then `Status: Accepted`, or `Status: Superseded by ADR-NNNN`, which names another ADR that exists (ADR-0001; `check-structure`).
- It has the sections Context, Decision and Consequences (ADR-0001).
- Add its row to the index [`docs/adr/README.md`](../../docs/adr/README.md) in the same pull request. The index links no ADR that does not exist, and `docs/adr/` holds regular files alone: no folder, link or special file (ADR-0001; `check-structure`).
