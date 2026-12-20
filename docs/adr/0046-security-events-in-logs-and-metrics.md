# ADR-0046: Security events in the logs and the metrics

Status: Accepted
Date: 2026-12-20

## Context

- Two things the server refuses can mean a stolen credential: a refresh token used a second time (ADR-0039) and a passkey whose counter does not advance (ADR-0041). Both happen in silence, so nobody would see an attack on many accounts.
- Logs never hold credentials or tokens (ADR-0015), and a module cannot log, since it depends on no technology (ADR-0003).
- Wrong codes, refused ID tokens and rate limits already show in the HTTP metrics by route and status.

## Decision

- **Two events leave a trace:** `refresh_token_reused` and `passkey_counter_refused`.
- Each writes one `warn` line, `a security event`, with the event's name and one id, and adds one to the counter `security_events_total`, labelled by `event` alone.
- **The id is the row's that the event is about:** the session of the reused token, or the passkey. Never a user, an address, a token or a credential. Who answers an alarm finds the person in the database, where access is controlled.
- Identity declares the port `SecurityEvents`, whose method cannot fail, and calls it from its use cases. `barras-api` implements it. The caller's answer does not change.
- A new event is added here, by a new ADR, only when it can mean a stolen credential and nothing else shows it.

## Consequences

- An alarm can watch a count that should stay near zero. Who is told, and from what count, is the launch's work (BAR-61).
- One event proves no attack: a phone that repeats an old token more than 30 seconds after its rotation, because it lost the answer, is refused the same way.
- A passkey that keeps no counter, always at 0, is never checked, so its copy would show nothing here.
- An id in the logs is data about a person, which whoever can read the database can tie to them. It goes with the logs' own term.
- Each event is counted on the node that saw it, so the sum is the metrics system's.
