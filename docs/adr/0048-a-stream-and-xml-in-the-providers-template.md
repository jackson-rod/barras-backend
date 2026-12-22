# ADR-0048: A stream and XML in the providers template

Status: Proposed
Date: 2026-12-21

## Context

- ADR-0035 built one shape of an outbound adapter, a GET of a JSON document, and ADR-0040 a second, email over SMTP. Each keeps ADR-0012's rules: an explicit timeout, retries with backoff and jitter, typed errors, the source's attribution and a contract test against a recording.
- Stage 5 reads two sources of other shapes (BAR-32 spec §3.15). Binance's live prices come over a websocket, which stays open and sends a frame a second. El Espectador's headlines are an RSS feed, XML, whose items carry the article's text, which Barras never keeps (ADR-0021).
- The workspace's rustls speaks TLS 1.2 besides 1.3, but by accident: sqlx, reqwest and lettre turn its `tls12` feature on, and cargo unifies it, while no manifest of ours names it. Binance's market-data stream answered TLS 1.2 alone in the stage's spike.
- Only the realtime adapter and the testkit may take tokio-tungstenite (ADR-0033), and the generated crate of hakari must never become a wrapper of a banned crate (ADR-0024).

## Decision

- **A stream.** `StreamClient` of `barras-adapter-providers` opens a websocket to a source with tokio-tungstenite over the template's TLS: rustls on `ring` with the system's roots, without tokio-tungstenite's own TLS features, so that no second TLS stack or crypto provider is built (ADR-0039).
  - Only a `wss` URL, or a `ws` one on a loopback host, is opened; any other is `PROVIDER_INSECURE_ORIGIN`, before a connection, and a provider refuses such a base URL when built.
  - A connect timeout of 2 seconds and 10 for the handshake. A message or a frame over 64 KiB ends the connection, `PROVIDER_UNEXPECTED_RESPONSE`. It answers the server's pings, and ends after 30 seconds without a frame, `PROVIDER_TIMEOUT`.
  - A connection that fails or ends is made again by its caller, a feed of the runner (ADR-0035), after full jitter from 1 second, doubling up to 30. Each attempt counts in `provider_requests_total` by outcome, as a GET's does.
- **TLS 1.2 joins.** The root `Cargo.toml` names rustls's `tls12` feature, so that every rustls client of the workspace has it by decision, and a dependency that drops it takes no source away: rustls offers only forward-secret AEAD suites over 1.2, and every client still prefers 1.3.
- **The bans.** `barras-adapter-providers` joins the wrappers of `tokio-tungstenite` in `deny.toml`, so that it, the realtime adapter and the testkit alone open a websocket. tokio-tungstenite joins the third-party crates of `[traversal-excludes]` in `.config/hakari.toml`, as `axum` and `hyper` do.
- **Its contract test.** The testkit's `RecordedStream` is a websocket server on `127.0.0.1` that plays a recording's frames in order, as `RecordedSource` plays exchanges, names its `origin`, and can drop the connection or go silent where the recording says.
- **Bytes and XML.** `ProviderClient::get_bytes` is a GET whose body is handed over whole, under its provider's own cap of `ClientSettings`. The news provider reads it with quick-xml (MIT) as a stream of events, so that an item's text is skipped, never kept. A document that is not XML, or that lacks what the provider reads, is `PROVIDER_UNEXPECTED_RESPONSE`.

## Consequences

- A live source and a feed of XML follow the template's rules and are tested against recordings, with no Docker.
- TLS 1.2 is accepted from any server a client of Barras reaches, the database and Valkey included, as it already was through those dependencies.
- One more crate may open a websocket, under its ban.
- A source that streams another protocol, or sends XML too large to hold whole, needs its own shape and its own ADR.
