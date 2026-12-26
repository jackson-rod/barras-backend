# BAR-108: the plan

Date: 2026-12-26. Spec: [BAR-108](../specs/BAR-108-request-limits.md). Decision: ADR-0062.

- **R1.** `crates/adapters/http/src/person_limits.rs` holds the limits: one map by person under a lock never held across an `await`, with the counts of the minute and a semaphore of 2 turns. A new minute forgets everybody who has no request running or waiting.
- **R2.** The app's `Authenticator` holds them, so an app that verifies tokens has them and none can be built without. The bearer guard asks once it let the token in, and keeps the turn until the handler answered. sqlx gives a dropped request's connection back only once its statement ended, so the turn of one stays taken for the 5 seconds a statement may run.
- **R3.** Time is tokio's steady clock. A wall clock that jumps, or that a test holds still, changes no count.
- **R4.** A request counts before it waits, so waiting ones are bounded by the count of the minute.
- **R5.** The refusal is an error of the HTTP adapter, `RATE_LIMITED`, 429, with `Retry-After`. `ApiRouter::route` adds the code and the 429 to every signed-in route that does not document its own.

## Tasks

1. The limits, with their tests on a paused clock.
2. The guard, the document, `openapi.json` and the tests that list a route's codes.
3. `e2e_request_limits`: every signed-in route past each limit; one person stuck on a lock, hanging up again and again or listing goals, beside another; ten reads at once.
4. `http.md`, the READMEs that list codes.
5. The measure: Home alone, and eight reads at once.
