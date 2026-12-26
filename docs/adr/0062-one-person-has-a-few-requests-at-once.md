# ADR-0062: One person has a few requests at once, counted in the node

Status: Accepted
Date: 2026-12-26

## Context

- `barras-api` has 10 database connections. Home takes two at once, the list of goals up to four, and a write that waits for a lock keeps one for up to 5 seconds. So one signed-in person could take them all, and everybody else would wait or fail (audits of BAR-24, BAR-26 and BAR-118).
- A count by the minute does not bound what runs at the same time.
- The API answers today while Valkey is down.

## Decision

- A signed-in person has at most 2 requests running at once in a node. The next ones wait their turn, with no connection in hand, for up to 2 seconds, and are then refused. A request that is dropped before its answer keeps its turn for 5 seconds more, the longest its query can go on in Postgres.
- They may ask for at most 300 reads and 120 writes a minute, counted apart. Past either limit the answer is 429 `RATE_LIMITED` with `Retry-After`.
- The bearer guard applies both to every signed-in route, before the handler runs.
- Both are counted in the node's memory. Valkey keeps the limits that must hold across nodes: those of sign-in, of what costs money and of the realtime connections.

## Consequences

- Benefit: one person leaves at least 2 of the 10 connections to the others, whatever they send, hanging up included.
- Benefit: no trip is added to any request, and Valkey does not become necessary to answer.
- Cost: a phone that hangs up on two requests while they run waits for its next one. They run for milliseconds, so this is rare.
- Cost: with several nodes a person has the limit once in each, and a restart starts the count again.
- Cost: a pool smaller than 10, or a route that takes more than four connections at once, needs the 2 looked at again.
- Several people together can still fill the pool.
