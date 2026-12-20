# ADR-0047: The writes on an account's security check their session

Status: Proposed
Date: 2026-12-20

## Context

- No request reads the database to authorise: the access token carries all it needs (ADR-0010). So a token lives on for up to 15 minutes after its session is closed, which ADR-0039 accepts.
- Until now a session ended only by signing out, by a reused token or by its age. From stage 4 a person closes the session of a phone they lost, and the account can be deleted.
- In those 15 minutes, whoever holds the closed phone could register a passkey of their own, close the owner's session or ask for the deletion. Closing the session would then protect nothing.

## Decision

- **Six writes check, in their own transaction, that the session that asks is live:** finishing a passkey's registration, deleting a passkey, closing a session, closing the others, asking for the account's deletion and cancelling it. An ended session is answered 401 `SESSION_ENDED`.
- **The check is of the use case and its store, not of the bearer guard.** The session's id comes from the access token. Every other route stays as ADR-0010 and ADR-0039 say.
- **The locks have one order:** the person's row first, then the session's. So two sessions that close each other at once never block each other for good: one wins, and the other finds itself ended.
- A later write that changes who can get into an account, or that ends it, joins the six.

## Consequences

- Closing a lost phone's session takes away its power over the account at once, not 15 minutes later.
- A closed session can still read and edit the person's data until its token expires. Changing that means a read on every request, which this does not do.
- The six writes read one more row, in a transaction they open already.
