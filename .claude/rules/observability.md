---
paths:
  - "crates/bootstrap/**"
  - "**/metrics.rs"
  - "crates/adapters/http/src/health/**"
  - "apps/*/src/**"
  - "crates/adapters/postgres/src/{pools,unavailable}.rs"
  - "crates/adapters/redis/src/error.rs"
  - "crates/adapters/http/src/{error,internal}.rs"
  - "crates/adapters/http/src/middleware/**"
---

# Logs, health and metrics

## Logging, observability and configuration

- `tracing` with JSON output in every deployed environment. Log at boundaries and on failure (ADR-0015).
- `APP_ENV=local` writes readable lines; any other value writes one JSON object per line with exactly the keys `timestamp` (RFC 3339, UTC), `level`, `target`, `fields` (the event's fields, `message` included) and, inside a span, `spans`. Whatever an event or a span records stays inside `fields` or `spans` (ADR-0026).
- Every event has a message, as in `tracing::info!(%addr, "listening")`: the process tests read `fields.message` of each line.
- sqlx's event for each statement has none, so the pools turn it off. A statement slower than 250 ms is logged at `warn`, target `sqlx::query`, with its SQL and its duration, never a value bound to it (ADR-0030).
- The logs drop every event and span of the passkeys library, under the targets that begin with `webauthn_rs`, `webauthn_rs_core`, `webauthn_attestation_ca` and `crypto_glue`, at every level: it logs the bytes of an authenticator data its parser refuses, a part of the request's body, and at `debug` and `trace` a ceremony's state and the platform's answer (ADR-0015, ADR-0041).
- A 5xx logs one `error` event, `request failed`, with its code, status and detail; a handler panic also logs the panic hook's event (ADR-0026, ADR-0029).
- `GET /api/v1/health` (ready: `ok`, `degraded`, or 503) and `GET /api/v1/health/live` are public and never name a dependency. Every probe runs at once, with 2 seconds to answer (ADR-0015, ADR-0029). Readiness requests share one run of the probes, on both ports, and the reports of a run that ended less than a second ago are given again (ADR-0031). `barras-api` has a critical probe per pool, `postgres` and `postgres-read`, or `postgres` alone when one pool serves both roles (ADR-0030), and an optional one, `valkey`: without Valkey the HTTP API still answers, so readiness is `degraded`, while the realtime gateway closes each new socket with 1013 (ADR-0033). `barras-ingest`'s internal `GET /health` has two: `postgres`, critical, since no job runs without its lock and its record, so while Postgres is down it answers 503 and the binary goes on serving (ADR-0035); and `valkey`, optional: without it the quotes are still written to Postgres, so readiness is `degraded` (BAR-34 plan S14).
- A probe's error is one sentence of a fixed set, such as `no connection within 2 seconds` or `the server refused it with SQLSTATE 28P01`: never a URL, a user name, a password, or a driver's or a server's text (ADR-0031). The `valkey` probe's are `no answer within 1 second`, `the connection was refused`, `the connection failed`, `the server refused it with <code>`, `the server refused it`, `the server answered outside the protocol` and `the client failed` (ADR-0032).
- Per-dependency detail and Prometheus metrics are only on an internal port: `GET /health` and `GET /metrics`, with no `/api/v1` prefix, no envelope and none of the public middleware, and not in `openapi.json` (ADR-0015, ADR-0029).
- The metrics live in a registry the composition root creates and hands over; nothing is global. A label takes bounded values: the route template, never the path (ADR-0029). The realtime gateway registers its own in the HTTP adapter's registry (`Metrics::registry()`), so that the internal `/metrics` serves both (ADR-0033). In `barras-ingest` the job runner registers its own in the same way, and `ProviderMetrics::register` the providers' in the registry it is handed: `ingest_job_runs_total` by `job` and `outcome`, `ingest_job_run_seconds`, `ingest_job_skipped_total`, `ingest_job_last_success_timestamp_seconds` and `ingest_feed_connected`, each by `job`; `provider_requests_total` by `provider` and `outcome`, one per attempt, and `provider_request_seconds` by `provider` (ADR-0035): for the rates, `datos_gov_co` and `open_er_api` (BAR-21 plan S9), for the purge's mail server, `smtp` (BAR-112 plan S13), for the market data, `bitstamp_rest` and `bitstamp_stream`, for the headlines, `el_espectador`, and for the official figures and the banks' rates, `oecd` and `bank_rates` (BAR-39 plan, task 3), all on one `ProviderMetrics`. The service registers `expo_push` there too while Expo is configured (BAR-57 plan R12); `barras-ingest notify` registers it in a registry of its own, which nothing serves (BAR-31 plan S9). `barras-api` registers the providers' in the HTTP adapter's registry, for its mail server, `smtp` (ADR-0040), for `revenuecat` when billing is on (BAR-54 plan), and for the key sets, `apple_keys` and `google_keys` (BAR-16 plan S7), and there `security_events_total` by `event`, both of its series from 0 at start (ADR-0046).
