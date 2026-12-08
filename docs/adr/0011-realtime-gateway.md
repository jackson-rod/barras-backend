# ADR-0011: The realtime gateway

Status: Accepted
Date: 2026-11-15

## Context

- Prices and the user's own data must reach the phone fast: a tick from source to phone has a p95 budget of 1 s (ADR-0014).
- One API node must hold 10,000 connections, and a slow connection must not hurt the others.
- Websockets are the owner's decision (section 1, Decided). The gateway details of section 6.10 below are a set of **Calls** of the designer, not confirmed by the owner.

## Decision

- One websocket endpoint in `barras-api`. The first frame authenticates with the access token, so tokens never appear in a URL.
- Channels: `user:{id}` (private changes and the chatbot stream), `market:{symbol}` (ticks) and `trends` (ranking changes).
- Envelope: `{ id, type, ts, data }`. User events say what changed and the app refetches it; a lost event only delays freshness.
- The app resumes with `lastEventId`; the replay buffer is a capped Redis stream.
- Ticks are coalesced to at most one update per second per instrument per connection. On subscribe the app gets the current quote first.
- A slow connection loses old ticks and never blocks the others.
- `barras-ingest` publishes ticks to Redis; each API node subscribes once and fans out in memory.

## Consequences

- Cost: Redis is on the live path, and the app must refetch on user events.
- Event names and payloads are part of `openapi.json` (ADR-0002).
- The nightly load test checks the budgets (ADR-0014).
- Pointer: Valkey 9 takes the place of Redis 8, so Valkey is on the live path: the replay buffer is a capped Valkey stream, and `barras-ingest` publishes ticks to Valkey (ADR-0032).
- Pointer: ADR-0033 records the gateway as BAR-5 built it: the door of its route, the handshake and re-authentication in band, the channels and their limits, coalescing, replay and resync, the close codes, the close on shutdown and the rate limit on the upgrade. The gateway's own events are in `openapi.json`, as schemas and `x-realtime`; a user's events join it with the module that sends them. Its nightly load smoke checks that one node holds 10,000 connections, none of the budgets of ADR-0014.
