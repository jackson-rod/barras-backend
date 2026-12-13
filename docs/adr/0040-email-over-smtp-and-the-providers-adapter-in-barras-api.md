# ADR-0040: Email over SMTP, and the providers adapter in barras-api

Status: Proposed
Date: 2026-12-13

## Context

- ADR-0039 makes every sign-up and sign-in by email send an email with a code, so the email provider is on the path to signing in.
- ADR-0012 puts every outbound adapter in `barras-adapter-providers`. ADR-0035 built its template for HTTP alone: every request a GET, so idempotent, and retried.
- Mailpit receives the email locally, Mailtrap's testing inbox in staging until the sending domain has its DNS records, and Amazon SES later. All three take SMTP. An HTTP API would be a different one for each.
- lettre 0.11's async transport bounds the connection alone. A server that goes silent after it holds a send forever (spike of 2026-12-13), and so does a client in the wrong TLS mode for its port.
- A send is not idempotent: one that timed out may have been delivered.
- lettre's message builder brings `quoted_printable`, under 0BSD, a licence `deny.toml` did not allow.
- BAR-16 fetches Apple's and Google's key sets from `barras-api`, which took no provider until now. ADR-0035 names one user agent, `barras-ingest/<version>`.
- The BAR-14 spec decided the stage's part of this (§3.3, and the key sets of §3.6); the BAR-15 plan refined it as the code was written (its R8, R9, R10, R17 and R18).

## Decision

### The mailer

- `SmtpMailer` of `barras-adapter-providers` sends every email, as the provider `smtp`. It uses lettre 0.11 over rustls on `ring`, and verifies the server against the system's roots, plus one extra root when its settings give one, as a test's certificate authority.
- cargo-deny bans `lettre` outside that crate, and no lettre type leaves its public surface.
- The server is one URL, `API_SMTP_URL`, a `Secret`:
  - `smtps://`: TLS from the first byte, on port 465 unless the URL says another.
  - `smtp://`: STARTTLS, required, on port 587 unless the URL says another. A server that does not offer it receives nothing.
  - `smtp://` on a loopback host (`127.0.0.0/8`, `::1` or `localhost`), as ADR-0035 allows `http` there: STARTTLS when the server offers it, verified as any other, and plaintext when it does not, as local Mailpit. A certificate refused during the upgrade fails the attempt; it never falls back to plaintext.
  - A user and a password in the URL, percent-encoded, sign in. A path, a query string or a fragment, an empty one included, is refused at start, by the variable's name.
  - The URL shows its host, its port and its mode alone, never its user or its password.
- It is the template's second shape:
  - a connect timeout of 2 seconds, and a deadline of 10 seconds on each attempt, from its connection to the server's answer to the message, which the adapter sets itself, since lettre bounds the connection alone (`SmtpSettings`);
  - an attempt that the server answered with a 2xx at the end of the message has succeeded. The adapter drives lettre's connection itself rather than its transport, whose send also waits, with no limit, for the answer to the QUIT that ends the session: a deadline around that call would fail an attempt that had delivered, and the retry would send the message again. The QUIT gets what is left of the deadline, and whatever it meets, the attempt has succeeded;
  - the template's retries: at most three attempts, each retry after a wait of full jitter, from 250 ms and doubling;
  - every attempt counted in `provider_requests_total` and timed in `provider_request_seconds`, under `smtp`;
  - each outcome mapped onto the template's `ProviderError`, whose sentence quotes no address, no reply and no message:

| SMTP outcome | `ProviderError` | Retried |
| --- | --- | --- |
| A connection refused or dropped, a TLS failure, or no STARTTLS where it is required | `PROVIDER_UNAVAILABLE` | yes |
| No connection within the connect timeout, or the attempt's deadline passed | `PROVIDER_TIMEOUT` | yes |
| A 4xx reply | `PROVIDER_UNAVAILABLE` | yes |
| A 5xx reply | `PROVIDER_REJECTED`, with the reply's code | no |

- A refused certificate is a connection error to lettre, so it is tried three times. No attempt goes on in plaintext once a server offers STARTTLS: a server that requires it would refuse the message with 530, and the tests check that a failed upgrade is `PROVIDER_UNAVAILABLE` instead.
- A send is retried though it is not idempotent. The mailer builds the message once, with a `Message-ID` of its own on the sender's domain, and sends the same bytes on every attempt. At worst the person gets the same code twice.
- The sender and every recipient are email addresses in ASCII: a server without SMTPUTF8 could take no other. The sender is refused when the mailer is built, and a recipient when its message is composed. ADR-0039 keeps a user's address in visible ASCII, so no user's address meets the refusal.
- The email carries no data of a source, so the mailer declares no `Attribution`.
- Its contract tests:
  - in `src/tests/smtp.rs`, under `just test`, against a scripted SMTP server on `127.0.0.1`: its replies 4xx and 5xx, a server that never greets, one that never answers the QUIT, a closed port, a sign-in, TLS from the first byte, and a required STARTTLS that the server does not offer, before which nothing, a sign-in included, is sent;
  - in `tests/int_smtp.rs`, against the testkit's Mailpit container, in plaintext and over STARTTLS, reading the message back through Mailpit's API.
- No recorded HTTP exchange fits SMTP, so these take the place of the recorded sources.

### The queue

- The identity module declares `CodeMailer`. `apps/api` implements it with a bounded queue of 1,024 messages, and a worker that sends at most 4 at once through `SmtpMailer`. So the providers adapter knows nothing of identity, and identity nothing of SMTP.
- The send stays off the request's path. The use case takes a place in the queue before the step that spends, so a full queue answers 503 `SIGN_IN_UNAVAILABLE` and spends nothing (ADR-0039).
- A message still queued when the process ends is lost: the person asks for a new code.

### The providers adapter in `barras-api`

- `barras-api` takes `barras-adapter-providers` with BAR-15's sign-in routes, for the mailer, and BAR-16 adds the key sets. Until then no binary builds the mailer: `barras-ingest` takes the adapter as a dev dependency alone.
- Each binary names its own user agent, `<binary>/<version>`, built with `UserAgent::new`, each part an HTTP token: `barras-ingest/<version>` and `barras-api/<version>`. SMTP sends none.
- `barras-api` fetches each of Apple's and Google's key sets through the providers adapter, a GET of the template, at start, every 6 hours, and at most once a minute when a token names a key it does not hold. The fetch never runs on a request's path.
- A token that arrives before its key set has loaded answers 503 `SIGN_IN_UNAVAILABLE`.
- The providers adapter fetches the key sets, the crypto adapter verifies the tokens, and `apps/api` bridges the two.

### The licence

- 0BSD is allowed for `quoted_printable` alone, through `[[licenses.exceptions]]` in `deny.toml`: the owner's decision of 2026-12-13 (BAR-14 spec §9, question 4). 0BSD is more permissive than MIT. Any other crate under it is refused, and reviewed for itself.
- `webpki-roots`, which lettre's other root feature would bring, stays out: CDLA-Permissive-2.0 is allowed for `webpki-root-certs` alone (ADR-0035).

## Consequences

- Gain: one adapter and one protocol for every provider of email. Moving from Mailtrap to SES is a change of `API_SMTP_URL`.
- Gain: a slow or silent email server never holds a request. The request only takes a place in the queue, or is answered 503 when there is none; the worker waits for the server, each attempt for 10 seconds at most.
- Gain: plaintext reaches a loopback host alone. Anywhere else, a server that offers no STARTTLS, or whose certificate fails, receives nothing.
- Cost: a send that timed out after the server took it is sent again, so a person can get the same code twice.
- Cost: while the provider is down, each email is tried three times and then dropped, and every sign-up and sign-in by email fails until it comes back (ADR-0039).
- Cost: a message still queued at shutdown is lost.
- Cost: build time. In a release build, lettre takes about 2.6 seconds of compilation and `nom`, which it alone brings, about 1.4, in parallel with the rest. `barras-api`'s release build gains reqwest and lettre once it takes the adapter. `barras-ingest` takes the adapter as a dev dependency alone, so its release build compiles neither until its first real provider; from then on it compiles lettre too, which it never calls.
- Not run against a real server:
  - `smtps://`, since the testkit has no Mailpit with TLS from the first byte;
  - a required STARTTLS that succeeds, since a loopback URL always takes the opportunistic mode;
  - a sign-in, which only the scripted server answers;
  - a connection that does not open within the connect timeout, which needs an address that drops packets, and so the network: no test makes it, and its mapping to `PROVIDER_TIMEOUT` is read, not run.
- Each mode is tested from its URL, and the STARTTLS upgrade is run against Mailpit in the opportunistic mode. Staging uses `smtp://` on port 587.
- ADR-0012 and ADR-0035 keep their Decisions; each points here.
