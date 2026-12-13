# BAR-15: Email code sign-in, implementation plan

Date: 2026-12-13. Spec: [BAR-14 spec](../specs/BAR-14-sign-up-and-sign-in.md), approved, with sessions of 30 days idle and 90 days absolute, and every recommendation of its §9 accepted.

The spec says what BAR-15 builds: §2, §3.1 to §3.5, the BAR-15 rows of §3.9 to §3.13, the §4 rows marked 15, BAR-15's variables in §5, §6, the BAR-15 part of §7, ADR-0039 and ADR-0040 in §8, §10 and §11. This plan says how: the files, the types, the order, the tests, and what each step proves. Where the code made a statement of the spec wrong or incomplete, "Refinements of the spec" says so, and PR 1 amends the spec where a refinement changes a value it states.

## How the work runs

- Four pull requests, in order. Each starts from `develop` once the one before has merged, and each is green alone under `just verify` and `just test-int`:
  1. `feat/BAR-15-identity-core`: this plan, `just new-module`, the `identity` module, the kernel's additions, the crypto adapter, ADR-0039 (tasks 1 to 7).
  2. `feat/BAR-15-identity-storage`: the migrations, the Postgres repositories, the Valkey challenges and limits, `seeds/` (tasks 8 to 11).
  3. `feat/BAR-15-email-over-smtp`: the SMTP mailer, Mailpit, ADR-0040 (tasks 12 to 16).
  4. `feat/BAR-15-sign-in-routes`: the HTTP side, the configuration, the wiring, the email queue, `infra/staging` (tasks 17 to 24).
- Each PR ends with the gate (task 25), run once per PR.
- Two spikes ran before this plan was written (task 0). Their findings are appendix A, and a step that rests on one cites it as A.C or A.D.
- One task at a time, test first: each task's tests are written and seen to fail before its code (`ub-mode`). Errors are asserted by `code`, never by message (ADR-0017).
- Every commit compiles: `cargo check --workspace --all-targets` passes after it. The task order below makes this so: a type exists before its first user, and a port before its first adapter.
- `just lint` denies dead code. In `apps/api`, a configuration field or the email queue that nothing reads until task 22 would fail it, so tasks 20 to 22 share one commit, each task's tests written first.
- Commits follow `type(BAR-15): …` (ADR-0018). Nothing is pushed before its PR's gate passes.
- Each PR fixes in itself every line of `CLAUDE.md`, the glossary and the module's `README.md` that it makes false. They are not saved up for PR 4. The task that makes a line false names it.
- The card goes to `EN PROCESO` when PR 1 starts and to `EN PRUEBA` when PR 4 opens (ADR-0025).

## Refinements of the spec

R1. **Mailpit's ports.**
- §5 gives `API_SMTP_URL` locally as `smtp://127.0.0.1:1025`. `compose.yaml` publishes each service one port above its default (`compose.yaml:1-4`, `:20`, `:51`).
- Mailpit's defaults, 1025 and 8025, and the ports one above them, 1026 and 8026, are not used.
- Mailpit listens on `127.0.0.1:1027` (SMTP) and `127.0.0.1:8027` (web UI and API). Nothing on the machine that wrote this plan listens on either.
- `.env.example` gets `API_SMTP_URL=smtp://127.0.0.1:1027`. The comment at `compose.yaml:1-4` names Mailpit as the exception, and §5 is amended.

R2. **A storage failure has a code.**
- §3.12 gives `SIGN_IN_UNAVAILABLE` to Valkey, the queue and the key set alone. Refresh, sign-out, `GET /me`, `POST /me/consent`, `GET /consent`, and the account step of verify need Postgres alone (§3.10), and §3.11 gives them no code for its failure.
- `IdentityError::Unavailable` covers this: kind `Unavailable`, status 503, code `IDENTITY_UNAVAILABLE` (D2). It also covers a signer failure, which the boot check of R5 makes unreachable.
- Its source is the Postgres adapter's sentence (`crates/adapters/postgres/src/unavailable.rs:18-56`). The HTTP adapter logs it with `request failed` and answers the generic message (`crates/adapters/http/src/error.rs:215-230`).
- Every identity route lists the code and documents 503.

R3. **What the kernel lacks for the token and `Me`.**
- `Role` has no code (`crates/kernel/src/auth.rs:13-18`). `Plan` has `code()` but no parse (`crates/kernel/src/entitlements.rs:5-28`). `Entitlements` has private fields and no getters (`crates/kernel/src/entitlements.rs:61-67`).
- PR 1 adds `Role::code()` and `Role::from_code`, `Plan::from_code`, and `Entitlements::plan()` and `expires_at()`.
- `Principal` keeps no session id (`crates/kernel/src/auth.rs:20-29`): no BAR-15 route needs it. The token carries `sid` (§3.4) for later use.

R4. **The token carries `role` and `plan` from BAR-15.**
- §2 gives "the entitlements in the token" to BAR-17 (spec line 41). §3.4 lists `role`, `plan` and `plan_exp` among the claims (spec line 106), and the verifier must build a `Principal` with entitlements (`crates/kernel/src/auth.rs:20-29`).
- BAR-15 issues them. Every user is on Lite (spec line 49), so `plan` is `lite` and `plan_exp` is absent. BAR-17 makes the guard read them.

R5. **Expiry against the caller's clock, and the boot check.**
- `AccessTokenVerifier::verify` takes `now` (`crates/kernel/src/auth.rs:57-63`), but jsonwebtoken checks `exp` against the system clock.
- The crypto adapter therefore:
  - turns the library's time checks off: `validate_exp` and `validate_nbf` false, and `leeway` set explicitly to 0;
  - keeps `exp`, `iss`, `aud` and `sub` in the required claims;
  - declares them as non-optional fields of its claims type, so a token without one fails to deserialise;
  - compares `exp` with `now` itself: `now >= exp` is `AuthError::Expired`.
- A claim set that fails to deserialise is `AuthError::Invalid`, answered `UNAUTHENTICATED`, and a test proves it. jsonwebtoken's error for it quotes the value it refused (A.D), so the adapter never passes that error on.
- jsonwebtoken checks the required claims in their own loop, before and apart from its time checks (`src/validation.rs:251-265` of jsonwebtoken 12.0.0), so turning the time checks off keeps them. The non-optional fields hold either way.
- The adapter checks the header itself: `alg` is `EdDSA`, `typ` is `at+jwt`, and `kid` names a loaded key.
- Each key is read by ring's `Ed25519KeyPair::from_pkcs8_maybe_unchecked` (`src/ec/curve25519/ed25519/signing.rs:111` of ring 0.17.14). It reads PKCS#8 v1, which `openssl genpkey` and OpenTofu write, and v2; it refuses bad DER at once; and it gives the 32-byte public key (`signing.rs:233`).
  - jsonwebtoken's `DecodingKey::from_ed_der` takes that raw public key. It panics at decode on a slice under 32 bytes (A.D), so it is handed ring's output alone.
  - `EncodingKey::from_ed_der` takes the DER and checks nothing until it signs (A.D).
- At start, each key of `API_ACCESS_TOKEN_KEYS` signs a probe token and verifies it (ADR-0016). It catches a key jsonwebtoken cannot sign with, and a pair that does not match (A.D). A key that fails refuses the boot, naming the variable.

R6. **`Access::signed_in()` is enforced by the router, not left to the handler.**
- Today `Access` is public when `permission` is `None` (`crates/adapters/http/src/router.rs:17-43`), and `route` only writes the operation's extensions (`crates/adapters/http/src/router.rs:90-118`). A route could declare `signed_in()` and serve a handler that never checks the token.
- For any access but `public()`, `route`:
  - adds `UNAUTHENTICATED` and `TOKEN_EXPIRED` to `x-error-codes`;
  - inserts a 401 response with `ErrorEnvelope` into each operation that lacks one (§3.7 says "at 401");
  - wraps the method router in a guard that verifies the Bearer token before the handler runs.
- The handler's `SignedIn` extractor takes the `Principal` the guard left in the request, or verifies the header itself when there is none, so it is right on any route.
- This is how the 401 test of `GET /me` passes `TestClient`'s guard: the code is listed and the status is documented (`crates/adapters/http/src/testing/test_client.rs:229-255`). It also passes `metadata_problems`' envelope check (`crates/adapters/http/src/openapi.rs:88-101`).
- `x-permission` takes the value `signed_in` (D3).

R7. **`Retry-After` from a module error.**
- `ApiError` has no retry field (`crates/adapters/http/src/error.rs:27-35`). The adapter's own 429 only keeps the `Retry-After` of the layer that refused (`crates/adapters/http/src/error.rs:169-177`).
- `AppError` gains `fn retry_after(&self) -> Option<std::time::Duration>`, `None` by default (`crates/kernel/src/error.rs:25-31`). It uses the limiter's type (`crates/adapters/redis/src/rate_limiter.rs:75-83`).
- `ApiError` gains the field. `From<E: AppError>` copies it (`crates/adapters/http/src/error.rs:239-248`), and `into_response` writes `Retry-After` in whole seconds, rounded up, at least 1 (`crates/adapters/http/src/error.rs:276-288`).

R8. **A user agent per binary.**
- `USER_AGENT` is the constant `barras-ingest/<version>` (`crates/adapters/providers/src/client.rs:23`), set at `crates/adapters/providers/src/client.rs:91`. ADR-0035 states it (`docs/adr/0035-the-ingest-foundation.md:91`).
- `ProviderClient::new` (`crates/adapters/providers/src/client.rs:71-97`) takes a `UserAgent`, which each binary builds from its name and version. Its only callers are the sample provider (`crates/adapters/providers/src/sample.rs:41`) and the client's tests.
- SMTP has no user agent. The change readies BAR-16's key-set fetch from `barras-api`, as §4 asks.

R9. **The mailer reuses the template's retries.**
- `retrying` (`crates/adapters/providers/src/retry.rs:26-57`) retries `Timeout`, `Unavailable` and `RateLimited`, and never `Rejected` (`crates/adapters/providers/src/retry.rs:59-78`).
- SMTP maps onto `ProviderError` (`crates/adapters/providers/src/error.rs:11-41`):

| SMTP outcome | `ProviderError` | Retried |
| --- | --- | --- |
| A connection refused or dropped, or a TLS failure | `Unavailable` | yes |
| The send's own deadline passed | `Timeout` | yes |
| A 4xx reply | `Unavailable` | yes |
| A 5xx reply | `Rejected { status }` | no |

- This is §3.3's rule (spec line 94).
- The deadline and the connect timeout are fields of `SmtpSettings`, 10 s and 2 s in the binary, so a test can set 100 ms.
- `Jitter` (`crates/adapters/providers/src/retry.rs:86-90`) lets the test wait 0, so the silent-listener test runs in well under a second within `just test`.
- lettre reports a certificate it refuses as a connection error: `is_tls()` is false, and it is not permanent (A.C). So the mapping never reads `is_tls()`, and such a send is tried three times.
- A server that requires STARTTLS answers a plaintext session `530 5.7.0`, a permanent reply, so it is `Rejected` and tried once (A.C).
- A client in the wrong TLS mode for its port hangs without end (A.C). The send's own deadline is what ends it.

R10. **The queue is the app's.**
- The identity module declares `CodeMailer`. `apps/api` implements it with a bounded queue and a worker that calls the providers' `SmtpMailer`. So the providers adapter knows nothing of identity, and identity nothing of SMTP.
- The queue holds 1,024 messages (§10 leaves its size here). The worker sends at most 4 at once. A full queue answers `SIGN_IN_UNAVAILABLE` (spec line 98).
- The use case holds a place in the queue before the limits count the request and before the new code replaces the one before it; the email fills the place once the code is stored, which cannot fail. So a full queue spends nothing: the code the person has still works, and their requests are not counted (ADR-0039: what can fail comes before the step that spends).

R11. **`draft-1` comes from a migration; the demo user from a seed.**
- §2 and §4 put the demo user, with consent `draft-1`, in `seeds/`.
- The version itself is reference data, which a migration publishes (§3.1, spec line 71; CLAUDE.md: reference data never goes in a seed). The seed inserts only the user, its `email` identity and its acceptance of `draft-1`, which it finds by name.

R12. **The process tests run under `staging` with `.env.example`'s keys.**
- These runs start from `with_example_values` (`crates/testkit/src/process.rs:119`) and set `APP_ENV=staging`: `apps/api/tests/e2e_process.rs:261`, `:311`, `:349`; `apps/api/tests/e2e_realtime.rs:407`; `apps/api/tests/e2e_tls.rs:69`.
- The fingerprint check (spec line 117) refuses those keys outside `local`.
- Each such run gets fresh keys from the crypto adapter's `testing` feature (task 6), and `API_SMTP_URL` at a closed port (`crates/testkit/src/closed_port.rs:8`). These go beside the overrides at `apps/api/tests/e2e_process.rs:85-90`, `apps/api/tests/e2e_realtime.rs:401-415` and `apps/api/tests/e2e_tls.rs:65-78`.

R13. **`RateKey` for a digest, and the scopes.**
- `RateKey` has `peer` alone (`crates/adapters/redis/src/rate_limiter.rs:44-67`). PR 2 adds `RateKey::digest(&[u8; 32])`, written as lower-case hex.
- §3.9's four BAR-15 scopes are lower-case letters and `_`, as `is_scope` requires (`crates/adapters/redis/src/rate_limiter.rs:134-140`).
- The fifth, `sign_in_peer`, guards the nonce, Apple, Google and the passkey options routes (spec §3.9), none of them BAR-15's: BAR-16 and BAR-95 add it, with the method of `SignInLimits` that counts it.
- Limiters are built with `Valkey::rate_limiter(scope, limit)` (`crates/adapters/redis/src/client.rs:77-86`). `RateLimiter::new` is crate-private (`crates/adapters/redis/src/rate_limiter.rs:96-111`).

R14. **Atomic steps are port methods, and ADR-0039 records the pattern.**
- Identity is the first module, so no pattern yet says how a use case writes several tables at once.
- A step that must be atomic is one port method, which the Postgres adapter runs in one transaction:
  - the account and session step of a sign-in;
  - a rotation;
  - a sign-out.
- A rotation locks the session's row (`SELECT … FOR UPDATE`) and calls the domain's pure `rotation::decide` inside the transaction. The decision stays in the domain, and the adapter applies it.
- The fakes of the use case tests call the same function.

R15. **The OpenAPI document needs the routes without a database.**
- `build_app` adds no module routes yet (`apps/api/src/lib.rs:128-140`). `offline()` (`apps/api/src/lib.rs:73-87`) builds the app that writes `openapi.json` (`apps/api/src/lib.rs:148-154`), and `Dependencies` holds no pools (`apps/api/src/lib.rs:50-71`).
- `Dependencies` gains `identity: IdentityPorts`. `offline()` fills it with stand-ins that answer `IDENTITY_UNAVAILABLE` or `SIGN_IN_UNAVAILABLE`.
- `run()` replaces `RefuseEveryToken` (`apps/api/src/lib.rs:180`) with the crypto adapter's verifier. `offline()` keeps `RefuseEveryToken`.

R16. **Process tests cannot read Mailpit.**
- `reqwest` is banned outside the providers adapter (`deny.toml:136`), and the testkit may not take it.
- `MailpitContainer` gives addresses alone. The read-back through Mailpit's API lives in the providers adapter's `tests/int_smtp.rs` (§3.3, spec line 102).
- The full flow in `apps/api` runs with a fake `CodeMailer` (§6). The flow through Mailpit is checked by hand with `just dev` (§7).

R17. **A send is not idempotent, and is retried anyway.**
- `retrying`'s comment admits only idempotent requests (`crates/adapters/providers/src/retry.rs:26-28`). A send that timed out may have been delivered, and §3.3 retries it (spec line 94).
- The mailer builds the message once and sends the same bytes on every attempt, with the same Message-ID. At worst the person gets two emails with the same code.
- The comment is amended to say so, and ADR-0040 records it.

R18. **`smtp://` on a loopback host upgrades when it can.**
- §3.3 lets only an `smtp://` URL on a loopback host go in plaintext (spec line 97). A test's Mailpit with TLS also listens on `127.0.0.1`, so a loopback URL that always went in plaintext would never reach STARTTLS, and `int_smtp` could not test it.
- So such a URL takes lettre's `Tls::Opportunistic`: STARTTLS, verified as any other, when the server offers it; plaintext when it does not, as local Mailpit. A certificate refused during the upgrade fails the send; it never falls back to plaintext (`src/executor.rs:159-165` of lettre 0.11.26).
- Every other `smtp://` URL takes `Tls::Required`, and `smtps://` takes `Tls::Wrapper`, as spec line 97 says. Plaintext stays on loopback alone.

R19. **A constructor's error is its own, with no code.**
- ADR-0006 binds use cases and ports to `Result<T, <Module>Error>` (`docs/adr/0006-errors-as-typed-results.md:14`). The module anatomy asks only that a constructor return `Result` (`docs/standards/module-anatomy.md:20`).
- So each domain type's constructor returns a small error of its own: `EmailAddressError`, `NotACode`, `NotAConsentVersion` and `NotARefreshToken`. Its message names the rule broken, never the input, and it has no code or kind. The DTO's garde rule turns it into a field's 422 `VALIDATION_FAILED` (Task 19), and `IdentityError` keeps the seven failures of a use case.
- ADR-0039 records the pattern.

R20. **The grace happens once.**
- §3.5 rotates once more a token presented again within 30 seconds of its rotation, while its successor has never been presented (spec line 124). If that successor stayed live, a thief who presented the old token first would hold one live token and the person's app another.
- So `RotateAgain` retires the unused successor: its `replaced_at` is set, its `replaced_by` stays null, and the presented token's `replaced_by` is not changed. Presented again, the old token finds its successor used and is a reuse; the retired one is a reuse too, and earns no grace of its own (`PresentedToken::Retired`).
- `decide` takes the session's lifetimes, which the store's `rotate` passes (Task 5). `Session::ended` gives the first end: revoked, then absolute, then idle. An end is reached at its very instant, and an end past the last time `time` can hold never comes.

R21. **An address is visible ASCII alone.**
- §3.2 said "ASCII alone", which lets in a space and a control character such as a line break. An address goes into an email's headers (§3.3), so the domain refuses both, and §3.2 now says so (spec line 83).

R22. **The last wrong guess is out of attempts.**
- §3.2 answers a wrong code `CODE_INVALID` (spec line 86); §3.12, the table the app keys on, narrows it to "a wrong email code, with attempts left", and gives "out of attempts" to `CODE_EXPIRED` (spec lines 209-210).
- So a wrong fifth guess answers `CODE_EXPIRED`, and the app offers a new code rather than a sixth try that cannot work.
- `attempt` reports the facts, `Wrong { attempts_left }`, and the use case decides: none left is `CODE_EXPIRED`. The script of task 10 still deletes the challenge at the maximum.

R23. **The account and session step is one port method.**
- R14 names "the account and session step of a sign-in" one atomic step, while task 5's table first split it into `sign_up_or_in` and `SessionStore::start`.
- Split, a failure between the two would leave an account with no session and a spent code, and the retry would answer `newUser: false` to a person who never saw the first.
- So `AccountStore::sign_up_or_in` takes the first refresh token's hash and starts the session in its transaction; it answers the account, `newUser` and the session's id. `SessionStore` keeps `rotate` and `end`; BAR-95 adds `start`, for a passkey's sign-in, which creates no account.

R24. **`Me` is one query.**
- `consentCurrent` compares the user's latest acceptance with the version published last (§3.1). Read in the use case, `GET /api/v1/me` would take two queries, against "one query per read model" (`docs/standards/performance.md:23`).
- So the store answers an `Account` with `consent_current` read in the same query as the rest, and `Account::me` adds the plan's entitlements: Lite for every user (R4). The fake store compares with its own catalog, as the SQL does.

R25. **A port that cannot fail answers a plain value, and reads come before the step that spends.**
- HMAC-SHA-256 and SHA-256 cannot fail, so `Digester` answers plain values, as the kernel's `Clock::now` does (`crates/kernel/src/clock.rs:9-11`); ADR-0006's `Result` binds the ports that can (`docs/adr/0006-errors-as-typed-results.md:14`). ADR-0039 records it.
- A use case draws its refresh token and reads the consent before `attempt` or `rotate`, which spend a code or a token: a failure of either then spends nothing.
- `sign_up_or_in` writes what only a right code allows, so it follows `attempt`, and no transaction spans Valkey and Postgres: Postgres failing between them spends the right code, and the person asks for a new one. ADR-0039 records it as a cost.

R26. **A refresh reads its account in the rotation's step.**
- R25 puts reads before the step that spends; a refresh cannot, since the presented token names the user. Read after `rotate`, a failure of that read would spend the rotation: the app's retry rotates again within the grace, and a second failure makes the third try a reuse, which revokes the session. An outage of the server would sign its users out.
- So `SessionStore::rotate` answers the account with the session, `Rotated { session, account }`, read in its transaction with `consent_current` (R24). After the spend only signing is left, which is local. The fakes keep accounts and sessions in one store, as Postgres does, so that one outage fails both.

R27. **The crypto adapter's details, settled in task 6.**
- An access token key's fingerprint is the SHA-256 of its public key, not of its DER: the same key written as PKCS#8 v1 or v2 has one fingerprint, so a key of `.env.example` written again in the other form cannot slip past the check of task 20. `API_HMAC_KEY`'s is the SHA-256 of its 32 bytes.
- An entry of `API_ACCESS_TOKEN_KEYS` is `<kid>:<key>`, its `kid` 1 to 64 characters of `A-Z a-z 0-9 . _ -`. Nothing is trimmed: a space, an empty entry and a trailing comma are malformed.
- The adapter takes `base64` 0.22 with `alloc` alone, which sqlx and axum already bring into the tree, to decode the keys and encode refresh tokens.
- The issuer is `barras-api` and the audience `barras-app`, which the spec leaves to code (spec line 106).
- A code digest is the HMAC of the address digest's 32 bytes followed by the code's six ASCII digits; a token hash is the SHA-256 of the token's 43 characters. Each has a known-answer test computed with OpenSSL.
- A code is drawn from 32 random bits: a draw from 4,294,000,000 up, the last whole million, is drawn again, and the rest give `draw % 1_000_000` in six digits. No code is likelier than another, and one draw in about 4,400 is thrown away, where a rejection below 10^6 would throw away almost every 32-bit draw.

R28. **Ten wrong guesses a day per address, counted in the attempt's step.** The owner's decision on a finding of PR 1's security audit; it amends spec §3.2, §3.9 and §11.
- Five guesses a code and ten codes a day let one address take 50 wrong guesses a day. The owner set 10, across its codes.
- A `RateLimiter` scope cannot count them: `check` counts every call (`crates/adapters/redis/src/rate_limiter.rs:26-33`), and a guess is known to be wrong only after its compare. A scope before the attempt would count verifies that find no live code, so a stranger could stop an address's verifies for a day with eleven made-up codes, asking for none and emailing nobody.
- So the challenge store counts them in the attempt's own step, at `barras:auth:wrong:{digest hex}:{window}`, its windows counted from the Unix epoch on Valkey's clock, as the scopes' are. No live challenge: nothing counted. The window's count at its limit: locked, before the attempt is counted, so nothing is compared or spent. A wrong compare counts one.
- `CodeChallenges::attempt` takes `Code::GUESSES`, a `Guesses` with the attempts a code allows, the wrong guesses an address may make in a window and the window, in place of `max`. `Attempt` gains `Locked { retry_after }`, which `VerifyEmailCode` answers as `RATE_LIMITED`. The fake keeps the same rule on its clock. A test can hand the store a window of a second.
- PR 2 builds it, with the module's change first, since task 10 writes the script.

## Settled points

D1 answers spec line 363. D2 and D3 name what R2 and R6 leave open. D4 records the check of the new dependencies. D2, R1 and R18 amend the approved spec, and PR 1's description lists them; R28, PR 2's.

- D1. **`ring` is banned.** `ring` 0.17.14 (`Cargo.lock:2569`) is taken today by `rcgen`, `rustls` and `rustls-webpki` alone, in every feature and on every target (`cargo tree -i ring@0.17.14 --workspace --all-features --target all -e normal,build,dev`). Those three are its wrappers, with `barras-adapter-crypto`, the one crate of ours that calls it. `ring` joins `third-party` under `[traversal-excludes]` in `.config/hakari.toml`, as `hyper` and `axum` do (`.config/hakari.toml:44-54`), so that the generated crate never takes it directly and never becomes one of its wrappers. lettre takes no `ring` of its own: its `ring` feature turns on `rustls?/ring` (`Cargo.toml:116` of lettre 0.11.26). jsonwebtoken's `rust_crypto` tree holds no `ring`.
- D2. **The storage code (R2)** is `IDENTITY_UNAVAILABLE`, 503.
- D3. **The `x-permission` of `Access::signed_in()` (R6)** is `signed_in`. BAR-17 replaces it with the permissions of its catalog.
- D4. **No advisory in the new trees.** `cargo deny check advisories licenses`, with the workspace's `deny.toml`, found no advisory in jsonwebtoken 12.0.0 with `rust_crypto` (which brings `rsa` 0.10.0 and `ed25519-dalek` 3.0.0) or in lettre's tree (A.C, A.D). Its one error there is the workspace's own ignore of RUSTSEC-2026-0440 (`deny.toml:34`), which a tree without testcontainers never meets. The one finding is lettre's `quoted_printable` under 0BSD, which task 16 allows for that crate alone. Tasks 6 and 16 run `just deny` again on the real tree before any code; an advisory found then goes to the owner.

## Task 0: Spikes (done)

Two throwaway crates outside the workspace ran on 2026-12-13, on Rust 1.100.0. Their answers are appendix A.

- **SPIKE C**: lettre 0.11.26 over plaintext, STARTTLS and SMTPS, against Mailpit 1.35.0 with a test authority's certificate, on macOS. It settles the features, the roots, how a test hands in its root, Mailpit's TLS settings, and what lettre reports. It shapes tasks 13 to 16.
- **SPIKE D**: jsonwebtoken 12.0.0 with `rust_crypto` and Ed25519 keys. It settles how keys load, what fails where, and what the library checks. It shapes task 6.

**PR 1: the identity core (`feat/BAR-15-identity-core`).**

## Task 1: The plan and the spec's amendments

- **Files:**
  - `docs/plans/BAR-15-email-code-sign-in.md` (this plan);
  - `docs/specs/BAR-14-sign-up-and-sign-in.md`: §3.3 gets the loopback rule of R18 (spec line 97); §3.12 gets the storage code (R2, D2); §5 gets Mailpit's port (R1).
  - `docs/backlog/work-plan.md` names the stage's tickets, not their plans (`docs/backlog/work-plan.md:106`), so it does not change.
- **Proves:** nothing runs yet. `just check-structure` stays green.
- **Commit:** `docs(BAR-15): plan email code sign-in`.

## Task 2: The kernel's additions

- **Files:**
  - `crates/kernel/src/error.rs`: `AppError` gains `fn retry_after(&self) -> Option<Duration> { None }` (R7). The trait is at `crates/kernel/src/error.rs:25-31`.
  - `crates/kernel/src/auth.rs`: `Role::code()` (`"trader"`) and `Role::from_code(&str) -> Option<Role>` (R3). `Role` is at `crates/kernel/src/auth.rs:13-18`.
  - `crates/kernel/src/entitlements.rs`: `Plan::from_code(&str) -> Option<Plan>` beside `code()` (`crates/kernel/src/entitlements.rs:5-28`), and `Entitlements::plan()` and `expires_at()` (`crates/kernel/src/entitlements.rs:61-77`).
- **Tests**, inline:
  - each code round-trips through `from_code`, and an unknown code is `None`;
  - the getters give back what `new` and `lite` took;
  - a type that does not override `retry_after` answers `None`.
- **Proves:** the kernel stays at 95% or more under `just test-cov`.
- **Commit:** `feat(BAR-15): let errors carry a retry time and roles and plans read their codes`.

## Task 3: `just new-module`

- **Files:**
  - `crates/xtask/src/new_module.rs`: `fn new_module(root: &Path, name: &str) -> Result<Vec<PathBuf>, XtaskError>`.
  - `crates/xtask/src/main.rs`: the subcommand `new-module <name> [workspace-root]`, beside the others (`crates/xtask/src/main.rs:14-25`), with the same exit codes: 1 with one line per problem, 2 on a command line it does not know.
  - `justfile`: the recipe `new-module $name`. It runs `cargo xtask new-module "$name"`, then `just hakari`.
  - The commands table of `CLAUDE.md` gets a row for it.
- **What the subcommand does:**
  - It refuses a name that is not snake_case. It uses the rule `check_modules` uses (`crates/xtask/src/structure.rs:189-199`).
  - It refuses a module whose folder exists, and a root whose `Cargo.toml` it cannot read. It writes nothing then.
  - It writes `crates/modules/<name>/`, where `<Name>` is the name in PascalCase and `<NAME>` in upper case:

| File | What it holds |
| --- | --- |
| `README.md` | The headings the module anatomy asks for: routes, use cases, ports, owned and read tables. A line says the example port and use case are replaced by the module's first. |
| `Cargo.toml` | The fields every member has and `[lints] workspace = true`. `barras-kernel`, `thiserror` and `async-trait` as dependencies, `tokio` with `macros` and `rt` as a dev-dependency, all within the module allowlists (`check-arch`), and `workspace-hack.workspace = true` |
| `src/lib.rs` | `pub mod domain; pub mod ports; pub mod application;` and `use workspace_hack as _;` |
| `src/domain/mod.rs` | `pub mod errors;` |
| `src/domain/errors.rs` | `<Name>Error` with one variant, `Unavailable`: code `<NAME>_UNAVAILABLE`, kind `Unavailable`. Its `AppError` impl, and a test of its code and kind |
| `src/ports/mod.rs`, `src/ports/example_source.rs` | `ExampleSource`, an async port through `async-trait` that answers `Result<String, <Name>Error>`. Under `#[cfg(test)]`, a fake that answers a given result, and a test that calls it through `Arc<dyn ExampleSource>` |
| `src/application/mod.rs`, `src/application/get_example.rs` | `GetExample`: one struct holding `Arc<dyn ExampleSource>`, one `execute`, its own input and output types. Tests with the port's fake, for its success and its failure |

  - The template's tests reach every production line it writes, the error's `Display` included, without asserting a message. The crate has few lines, so one missed line would put it under 95%.
  - This is spec §3.14's "a port and a use case, each with its test" (spec line 248). The example is real code, so the crate is measured from its first commit, and its tests hold it at 95% or more (`crates/xtask/src/coverage/bars.rs:11`, `:57-62`).
  - The `.rs` files under `src/domain/` and `src/application/` hold `#[cfg(test)]`, and `src/ports/` and `src/application/` each hold a `.rs` file, as `check-structure` requires (`crates/xtask/src/structure.rs:233-265`, `:295-302`).
  - It edits the root `Cargo.toml` with `toml_edit`, which xtask already takes (`crates/xtask/Cargo.toml:17`). It adds the folder to `members` and `default-members` (`Cargo.toml:3-10`, `:17-24`). It leaves `[workspace.dependencies]` alone: cargo warns on a workspace dependency that no member takes (`unused_workspace_dependencies`), and `build.warnings = "deny"` makes that warning fail `just lint`, as the first run of `just verify` on the generated identity module showed. The first crate that takes the module declares it there.
  - `toml_edit` keeps the layout of every other line. A test pins that the rest of the file is byte for byte the same.
- **Tests:** `crates/xtask/tests/new_module.rs`, on a temporary workspace built as `crates/xtask/tests/arch_workspace.rs:9-55` builds one. They check that:
  - the generated module makes `check_structure` and `check_workspace` answer no problem (`crates/xtask/src/structure.rs:377`; `crates/xtask/src/arch.rs:147-155`);
  - a second run refuses, and a bad name refuses, both before any file exists;
  - `members` and `default-members` hold the folder once;
  - every other line of the root manifest is unchanged.
- **What stays outside xtask's tests:** whether the generated code compiles, passes its tests and its coverage, and whether hakari accepts its line. Task 4 proves all four on the real tree, since its first commit is the generator's output alone. A later change that breaks the template shows the next time `just new-module` runs, since its output must pass `just verify`.
- **Commit:** `feat(BAR-15): add just new-module`.

## Task 4: The identity module: its domain

- **First commit:** `just new-module identity`, then `just verify`. This commit holds the generator's output and what `just hakari` changed, and nothing else.
  - **Proves:** the generator's output passes `check-structure`, `check-arch`, `hakari-check` and `test-cov` on the real workspace.
  - The example's tests hold the crate at 95% or more under `test-cov`.
  - **Commit:** `feat(BAR-15): generate the identity module`.
- **Then the domain.** The generator gave the module `barras-kernel`, `thiserror` and `async-trait`. It now takes `time`, then `just hakari` runs: `define_id!` brings its own UUID, so the module takes no `uuid`. `SessionId` is made with the kernel's exported `define_id!` (`crates/kernel/src/id.rs:19-58`), as `UserId` is. One type per file goes under `crates/modules/identity/src/domain/`, each with its constructor returning `Result` and its tests inline (`#[cfg(test)]`, which `check-structure` requires):

| File | Type | What it owns |
| --- | --- | --- |
| `email_address.rs` | `EmailAddress`, `EmailAddressError` | The canonical form of §3.2. `parse` trims, then refuses: a character that is not visible ASCII, over 254 characters, not exactly one `@`, an empty local part, a domain without a dot; then lower-cases. Its error names the rule, never the input (R19). |
| `code.rs` | `Code`, `NotACode` | Six ASCII digits. `parse` refuses anything else. `Debug` prints `Code(******)`. `Code::LIFETIME` (10 minutes) and `Code::MAX_ATTEMPTS` (5) live here. |
| `consent.rs` | `ConsentVersion`, `NotAConsentVersion`, `Consent` | A version name, 1 to 32 characters of `a-z 0-9 . -`, and a published version with its text and time. |
| `digests.rs` | `AddressDigest`, `CodeDigest`, `TokenHash` | 32 bytes each, opaque. `TokenHash` is the SHA-256 of the refresh token's text, as sent. |
| `refresh_token.rs` | `RefreshToken`, `NotARefreshToken` | 43 characters of base64url without padding: the 32 bytes of §3.5. `Debug` prints no value. |
| `session.rs` | `SessionId` (UUID v7), `Session`, `SessionLifetimes`, `Ended`, `Revocation` | 30 days idle, 90 days absolute. `Session::ended(lifetimes, now)` gives the first end, `Revoked`, `Absolute` or `Idle` (R20). |
| `rotation.rs` | `RefreshState`, `PresentedToken`, `Rotation`, `fn decide(state, lifetimes, now) -> Rotation` | §3.5: `Rotate`, `RotateAgain` (the 30-second grace, while the successor was never presented, once: R20), `Revoke(Reuse)`, or `Refuse(Idle, Absolute, Revoked)`. Pure: no port. |
| `code_email.rs` | `CodeEmail` | The address, the code, its lifetime, and the Spanish subject and text of §3.3. The code is in the text alone. |
| `sign_in.rs` | `SignedIn`, `Me`, `IssuedToken` | The outputs of §3.11, in domain types. `Debug` prints neither token. |
| `errors.rs` | `IdentityError` | One variant per failure, in the table below. |

  - **`IdentityError`** has these variants:

| Variant | Code | Kind |
| --- | --- | --- |
| `ConsentOutdated` | `CONSENT_OUTDATED` | Conflict |
| `CodeInvalid` | `CODE_INVALID` | Unauthenticated |
| `CodeExpired` | `CODE_EXPIRED` | Unauthenticated |
| `SessionEnded` | `SESSION_ENDED` | Unauthenticated |
| `RateLimited { retry_after }` | `RATE_LIMITED` | RateLimited |
| `SignInUnavailable(source)` | `SIGN_IN_UNAVAILABLE` | Unavailable |
| `Unavailable(source)` | `IDENTITY_UNAVAILABLE` (D2) | Unavailable |

  - `RateLimited` overrides `retry_after`. Each source is a boxed `std::error::Error` and never appears in `Display`.
  - Its tests are inline and assert each code and kind. `check-structure` does not require them in `errors.rs` (see "Module anatomy" in `CLAUDE.md`), but the 95% bar does.
- **Tests** prove each invariant by `code` or by variant, never by message, and the rotation table row by row:
  - at the grace's edge: 29 s and 30 s;
  - at the idle and absolute edges;
  - a successor already presented;
  - a revoked session.
- **Commit:** `feat(BAR-15): model email codes, consent and sessions in the identity module`.

## Task 5: The identity module: ports and use cases

- The generator's example port and use case go, and `IdentityError` of task 4 has already replaced its error.
- **Ports**, under `src/ports/`, each async through `async-trait` and answering `Result<_, IdentityError>`:

| File | Trait | Methods |
| --- | --- | --- |
| `consent_catalog.rs` | `ConsentCatalog` | `current()` |
| `account_store.rs` | `AccountStore` | `sign_up_or_in(email, consent, token_hash, now) -> SignedUpOrIn` (the account, `new_user` and the session's id; one transaction, R14, R23); `me(user) -> Account`; `accept(user, consent, now) -> Account`. An `Account` carries `consent_current` (R24). |
| `session_store.rs` | `SessionStore` | `rotate(presented, replacement, now, lifetimes) -> Option<Rotated>`, which calls `rotation::decide` inside its transaction (R14) and answers the session with its account (R26), `None` for any end; `end(token_hash, now)` |
| `code_challenges.rs` | `CodeChallenges` | `store(digest, code_digest, consent, lifetime)`; `attempt(digest, code_digest, guesses) -> Attempt` (`Signed(consent)`, `Wrong { attempts_left }`, `NoChallenge`, `Locked { retry_after }`; R22, R28) |
| `sign_in_limits.rs` | `SignInLimits` | `code_request(peer, digest)` and `verify(peer)`, each `Ok` or `RateLimited` |
| `secret_source.rs` | `SecretSource` | `code()`, `refresh_token()` (synchronous) |
| `digester.rs` | `Digester` | `address(&EmailAddress)`, `code(&AddressDigest, &Code)`, `token(&RefreshToken)` (synchronous, plain values; R25) |
| `access_token_issuer.rs` | `AccessTokenIssuer` | `issue(user, session, role, entitlements, now) -> IssuedToken` (synchronous) |
| `code_mailer.rs` | `CodeMailer`, `QueuePlace` | `reserve() -> Box<dyn QueuePlace>`, then `QueuePlace::fill(CodeEmail)`, which cannot fail. Synchronous: it only queues (R10). |

  - The kernel's `Clock` gives the time (`crates/kernel/src/clock.rs:9-11`).
- **Use cases**, one per file under `src/application/`, each a struct of `Arc<dyn Port>` with one `execute`, its input and its output:
  - `get_consent.rs`;
  - `request_email_code.rs`: consent, a place in the queue, limits, code, store, the email into the place;
  - `verify_email_code.rs`: limit, consent, refresh token, attempt, consent still current, sign up or in, issue (R23, R25);
  - `refresh_session.rs`: refresh token, rotate with the account, issue (R26);
  - `sign_out.rs`: `Ok` whatever the token, a storage failure aside;
  - `get_me.rs`;
  - `accept_consent.rs`.
- **Fakes:** `src/testing.rs`, behind `#[cfg(any(test, feature = "testing"))]`, with a fake of every port. `CodeMailer`'s fake keeps what it was handed, for the `e2e_` tests of PR 4.
  - Those lines count as production lines of the module (`CLAUDE.md`, "Coverage"). Every fake method is used by a use case test, or the 95% bar fails.
- **Tests**, inline in each use case file, with the fakes:
  - every row of §3.11's codes for its route;
  - the same answer whether or not the account exists;
  - a code request that hits each limit;
  - a full queue answers `SIGN_IN_UNAVAILABLE`;
  - a consent that changed between request and verify answers `CONSENT_OUTDATED`;
  - `newUser` on the first sign-in only;
  - refresh across each `Rotation` outcome;
  - sign-out of an unknown token is `Ok`;
  - `Me.consentCurrent`.
- **Commit:** `feat(BAR-15): add the identity ports and use cases`.

## Task 6: The crypto adapter

- **Rests on:** A.D. `just deny` runs on the new tree before any code (D4).
- **Files:** `crates/adapters/crypto/`, package `barras-adapter-crypto`. It is listed in `members` and `default-members`, then `just hakari` runs; the first crate that takes it declares it in `[workspace.dependencies]`, for the reason of Task 3.
  - `jsonwebtoken = { version = "12", default-features = false, features = ["rust_crypto"] }`.
  - `ring`, at the version the lock file holds (`Cargo.lock:2569`).
  - It depends on `barras-kernel` and `barras-identity`.
- **Its parts:**
  - `keys.rs`: `AccessTokenKeys::parse(&str) -> Result<Self, KeysProblem>`.
    - It splits on `,` and `:`, and decodes standard base64.
    - Each DER goes through ring's `Ed25519KeyPair::from_pkcs8_maybe_unchecked`, and its public key to `DecodingKey::from_ed_der` (R5).
    - It refuses a `kid` used twice, an empty list, and a key that fails the sign-and-verify round trip (R5).
    - `fingerprints()` gives the SHA-256 of each key's public key, for the check in task 20 (R27).
  - `access_tokens.rs`: `AccessTokens`, which implements identity's `AccessTokenIssuer` and the kernel's `AccessTokenVerifier` (`crates/kernel/src/auth.rs:57-63`).
    - The issuer, audience and lifetime of 15 minutes are constants (§3.4).
    - The verifier does, in order: `decode_header`; check `alg`, `typ` and `kid`; decode with leeway 0, `validate_exp` and `validate_nbf` false, and the four required claims; check `exp` against `now`; build the `Principal` through `Role::from_code`, `Plan::from_code` and `Entitlements::new`.
    - Any failure but expiry is `AuthError::Invalid`. It is never a message of jsonwebtoken's.
  - `secrets.rs`: `RingSecrets`, which implements `SecretSource` and `Digester`.
    - It uses `ring::rand::SystemRandom`. A code is drawn by rejection below 10^6, with no modulo bias.
    - It uses `ring::hmac` with `HMAC_SHA256` under `API_HMAC_KEY`, and `ring::digest::SHA256`.
    - `HmacKey::parse` takes standard base64 of exactly 32 bytes.
  - `src/testing.rs`, behind the `testing` feature: `TestKeys::generate()`. It gives an `API_ACCESS_TOKEN_KEYS` value and an `API_HMAC_KEY` value, never `.env.example`'s (R12).
    - Its key is PKCS#8 v1: the fixed 16-byte prefix of an Ed25519 key and 32 random bytes from ring, the form `openssl genpkey` writes, which jsonwebtoken signed with in A.D.
    - `TestKeys::sign_claims(header, claims)` signs any JSON header and claim set with the generated key, for the tests of malformed tokens. The adapter takes `serde_json` for it, as jsonwebtoken already does.
- **Tests**, in `src/tests/`. They need no Docker, so `just test` runs them:
  - round trips;
  - a wrong `aud`, a wrong `iss`, an expired token at `now == exp`, a changed payload, another key, a `kid` not loaded, HS256, `none`, `typ: JWT`;
  - a claim set that lacks each of `exp`, `iss`, `aud` and `sub`, or holds one of the wrong type, signed with a good key, answers `AuthError::Invalid`, which the HTTP adapter answers `UNAUTHENTICATED` (R5; task 18);
  - rotation: two keys, the second verifies, the first signs;
  - keys: a malformed entry, a duplicate `kid`, bad DER, an RSA key, an empty list; a v1 key from `openssl genpkey` and a v2 key from ring's `generate_pkcs8` both load and sign;
  - HMAC: a known-answer test vector;
  - a code always has six digits over many draws.
- **`deny.toml`:**
  - `jsonwebtoken` is banned with `barras-adapter-crypto` as its only wrapper (§3.4, spec line 116).
  - `ring` is banned with the wrappers of D1.
  - `.config/hakari.toml`: `ring` under `third-party` in `[traversal-excludes]`, with a comment that says why (D1); then `just hakari`.
  - Each ban carries its reason, as the others do (`deny.toml:77-162`).
- **Commit:** `feat(BAR-15): sign and verify access tokens in a crypto adapter`.

## Task 7: ADR-0039 and the docs of PR 1

- **Files:**
  - `docs/adr/0039-<title>.md`, with `Status: Proposed`. It records §3.1, §3.2, §3.4 to §3.7 and §3.9 to §3.14, and R14's pattern for atomic steps, and R19's for a constructor's error.
  - Its row in `docs/adr/README.md`.
  - `crates/modules/identity/README.md`: its use cases and ports. Its routes and tables come in PRs 2 and 4.
  - `docs/glossary.md`: session, refresh token, ID token, nonce, account linking (§8).
  - `CLAUDE.md`:
    - the line "`crates/modules/` and `seeds/` do not exist yet" now holds for `seeds/` alone;
    - the layout gains `crates/adapters/crypto/` and the module;
    - the ban list gains `jsonwebtoken` and `ring` (D1);
    - the commands table gains `just new-module`.
- **Proves:** `just check-structure`, which reads the ADRs and the index.
- **Commit:** `docs(BAR-15): propose adr-0039 for identity`.

**PR 2: storage (`feat/BAR-15-identity-storage`).**

## Task 8: The migrations

- **Files:** two migrations, each made with `just db-migrate`.
  - `migrations/<ts>_create_identity.sql` creates §3.13's BAR-15 tables in `barras`, with the columns that `docs/schema/barras-schema.md` describes (lines 12-42):

| Table | Columns and rules |
| --- | --- |
| `roles` | `name text` primary key. The row `trader`. |
| `users` | `id uuid`; `email text` unique; `role` references `roles`; `created_at timestamptz`. A CHECK keeps `email` lower case and at most 254 characters, with a comment: the domain makes it so, and the table refuses a path that skips it. |
| `user_identities` | `provider text` with a CHECK on `email`, `apple` or `google`; `subject`; `user_id`; `email`; `created_at`. Primary key `(provider, subject)`. An email identity's subject is the canonical address. |
| `sessions` | `id`; `user_id`; `created_at`; `last_used_at`; `revoked_at`; `revoked_reason`, with a CHECK on `sign_out` or `reuse`. A CHECK that the two are both null or both set. An index on `user_id`. |
| `refresh_tokens` | `sha256 bytea` primary key, with a CHECK of 32 bytes; `session_id`, indexed; `created_at`; `replaced_at`; `replaced_by`, which references `refresh_tokens`. |
| `consent_versions` | `id`; `kind`, with a CHECK on `data_processing`; `name`; `text`; `text_sha256`; `published_at`. Unique `(kind, name)`. |
| `user_consents` | `user_id`; `consent_version_id`; `accepted_at`. Primary key `(user_id, consent_version_id)`. |

  - `migrations/<ts>_publish_consent_draft_1.sql` publishes `draft-1` with a development text in Spanish. It computes `text_sha256` with `sha256(convert_to(text, 'UTF8'))`, so the hash cannot drift from the text (R11).
- **Proves:** `just db-check` applies both migrations to an empty database (CLAUDE.md, "Commands").
- **Commit:** `feat(BAR-15): create the identity tables and publish consent draft-1`.

## Task 9: The Postgres repositories

- **Files:** `crates/adapters/postgres/src/identity/`, one file per port, each with its row types and an explicit mapper in both directions. They follow `crates/adapters/postgres/src/ingest/runs.rs:1-40`.

| File | Implements | What it does |
| --- | --- | --- |
| `consent_repository.rs` | `ConsentCatalog` | Reads the version published last, on the read pool (`crates/adapters/postgres/src/pools.rs:74`). |
| `account_repository.rs` | `AccountStore` | `sign_up_or_in` is one transaction on the primary pool (`crates/adapters/postgres/src/pools.rs:69`): `INSERT … ON CONFLICT (email) DO NOTHING RETURNING id`, then a `SELECT` when nothing came back; the email identity; the acceptance, when the latest one is of another version. `newUser` is whether the insert took; then the session and its first refresh token (R23). `me` and `accept` read and write on the primary pool, since a write precedes them, and read `consent_current` in the same query (R24). |
| `session_repository.rs` | `SessionStore` | `rotate` is one transaction. It locks the session (`SELECT … FOR UPDATE`), reads the presented token and its successor, calls `identity::domain::rotation::decide`, and writes its outcome: the new token, `replaced_at` and `replaced_by`, `last_used_at`, or the revocation. A rotation that went through reads the account as `me` does, in the same transaction (R26). `end` revokes with `sign_out`, and changes nothing for an unknown token. |

  - Every failure maps through `DatabaseUnavailable` (`crates/adapters/postgres/src/unavailable.rs:43-56`) to `IdentityError::Unavailable`, with that as its source (R2).
  - `lib.rs` exports the three beside the others (`crates/adapters/postgres/src/lib.rs:30-40`).
  - The adapter takes `barras-identity`.
- **Tests:**
  - inline, the mappers round trip in both directions, with no database;
  - `crates/adapters/postgres/tests/int_identity.rs`, each test with its own `PostgresContainer::start()` and the migrations applied:
    - each repository method;
    - two concurrent first sign-ins of one address make one user and one `newUser: true`;
    - two concurrent refreshes of one token make one rotation and one grace rotation, or one refusal, as `decide` says;
    - reuse past the grace revokes the session;
    - idle and absolute ends, with a fixed clock;
  - the same file runs PR 1's use cases over these repositories, with the identity fakes for the other ports. So the tables are proven against the code that uses them before the migrations freeze at merge.
- **Then:** `just db-prepare`, and commit `.sqlx/`.
- **Commit:** `feat(BAR-15): store accounts, sessions and consents in postgres`.

## Task 10: Valkey: the challenges and the limits

- **Files:**
  - `crates/adapters/redis/src/rate_limiter.rs`: `RateKey::digest(&[u8; 32])`, written as lower-case hex, beside `peer` (`crates/adapters/redis/src/rate_limiter.rs:44-67`) (R13).
  - `crates/adapters/redis/src/identity/code_challenges.rs`: `ValkeyCodeChallenges`, which implements `CodeChallenges` at `barras:auth:code:{digest hex}`. It has two Lua scripts, loaded as `event_log.rs` loads its own (`crates/adapters/redis/src/event_log.rs:296-298`):

| Script | Steps |
| --- | --- |
| `STORE` | `DEL`, `HSET` of the code's digest, `attempts` 0 and the consent version, then `PEXPIRE`, in one step. A new code replaces the old one (§3.2). |
| `ATTEMPT` | When the key is missing: `none`. When the address's wrong guesses of the window reached their limit: `locked` with the time left of the window (R28). Otherwise `HINCRBY attempts 1`, before the compare. When the digest matches: read the consent, `DEL`, answer `signed` with the consent. When it does not: count a wrong guess in the window's key, which expires with the window; when the attempts reached the maximum, `DEL`. Answer `wrong` with the attempts left (R22). |

  - `crates/adapters/redis/src/identity/sign_in_limits.rs`: `ValkeySignInLimits`, which implements `SignInLimits` with four limiters made by `Valkey::rate_limiter` (`crates/adapters/redis/src/client.rs:77-86`). The scopes and the limits are those of §3.9. `Limited { retry_after }` becomes `IdentityError::RateLimited`.
  - Every `ValkeyError` becomes `SignInUnavailable`, with that error as its source (§3.10).
- **Tests:** `crates/adapters/redis/tests/int_identity.rs`, each test with its own `ValkeyContainer::start()`:
  - 10 concurrent wrong guesses make exactly 5 `wrong`, one of them with no attempt left, and 5 `none`, and then the right code gets `none`;
  - 2 concurrent right codes make one `signed` and one `none`;
  - a challenge stored for one second is `none` after it;
  - a second `store` resets the attempts;
  - with 8 wrong guesses counted in the window, 5 concurrent wrong guesses at a new code make 2 `wrong` and 3 `locked`, and the code keeps 3 attempts;
  - guesses with no live challenge count nothing;
  - with a window of a second, the wrong guesses of one window are not counted in the next;
  - each scope refuses past its limit, with a `retry_after`;
  - a key and a scope name fit `is_scope` (`crates/adapters/redis/src/rate_limiter.rs:134-140`).
- **Commit:** `feat(BAR-15): keep email code challenges and sign-in limits in valkey`.

## Task 11: The seed and the docs of PR 2

- **Files:**
  - `seeds/<ts>_demo_user.sql`. It inserts the demo user `demo@barras.test` with a fixed UUID v7, role `trader`, its `email` identity, and its acceptance of `draft-1`, which it finds by `kind` and `name` (R11).
  - `crates/adapters/postgres/tests/int_identity.rs` gains a test: after the migrations and `seed` (`crates/adapters/postgres/src/seed.rs:28`), `sign_up_or_in` of the demo address answers `newUser: false`.
  - `CLAUDE.md`:
    - the line that says `seeds/` does not exist goes;
    - the Valkey section gains the challenges and their key;
    - the layout's `seeds/` line stays.
  - `docs/schema/barras-schema.md`, where the migration's columns add to what it says.
  - The module's `README.md`: owned tables.
- **Proves:** `just check-structure` reads the seed's name. `just db-reset` signs the demo user in, which the gate's manual check repeats.
- **Commit:** `feat(BAR-15): seed the demo user`.

**PR 3: email (`feat/BAR-15-email-over-smtp`).**

## Task 12: A user agent per binary

- **Files:**
  - `crates/adapters/providers/src/client.rs`: `UserAgent::new(binary, version)`, which `ProviderClient::new` takes in place of the constant (`crates/adapters/providers/src/client.rs:23`, `:71-97`, `:91`). The test at `crates/adapters/providers/src/client.rs:388-393` is rewritten.
  - `crates/adapters/providers/src/sample.rs:41`.
  - `apps/ingest` passes `barras-ingest/<version>`.
- **Proves:** the providers' contract tests still pass, and the user-agent test names the given binary (R8).
- **Commit:** `refactor(BAR-15): let each binary name its user agent`.

## Task 13: Mailpit in compose and the testkit

- **Files:**
  - `compose.yaml`: a `mailpit` service on `127.0.0.1:1027` (SMTP) and `127.0.0.1:8027` (web UI and API), with its image pinned by digest as the others are, and a health check. The comment at `compose.yaml:1-4` names the exception (R1).
  - `justfile`: `db-up` and `db-down` start and stop `mailpit` too (`justfile:137`, `:141`).
  - `crates/testkit/src/mailpit.rs`: `MailpitContainer::start()`, from `compose_image("mailpit")` (`crates/testkit/src/compose.rs:11`) as `crates/testkit/src/valkey.rs:99` does. It gives `smtp_url()` and `api_url()`, on `127.0.0.1` alone. `start_tls(&certificate)` copies the certificate and its key in, as `crates/testkit/src/valkey.rs:86-135` does, and runs Mailpit with `--smtp-tls-cert`, `--smtp-tls-key` and `--smtp-require-starttls`, so a plaintext send is refused (A.C).
- **Tests:** the testkit's own test starts it and reaches both ports.
- **Commit:** `test(BAR-15): run mailpit locally and in tests`.

## Task 14: The SMTP mailer

- **Rests on:** A.C.
- **lettre:** `default-features = false`, with `smtp-transport`, `builder`, `tokio1`, `tokio1-rustls`, `ring` and `rustls-native-certs` (A.C). The last gives the system's roots by the path sqlx and redis-rs take, which reads `SSL_CERT_FILE` on macOS and Linux (A.C).
- **Files:** `crates/adapters/providers/src/smtp/`:
  - `url.rs`: `SmtpUrl::parse`, the rule of §3.3 (spec line 97):
    - `smtps://`: TLS from the start;
    - `smtp://` on a host that is not loopback: STARTTLS required;
    - `smtp://` on a loopback host, as `is_allowed_origin` decides for HTTP (`crates/adapters/providers/src/client.rs:234-245`): STARTTLS when offered, plaintext otherwise (R18);
    - no query and no fragment, an empty one of either included.
  - `settings.rs`: `SmtpSettings { connect_timeout, send_deadline, extra_root }`, 2 s, 10 s and none in the binary.
    - `extra_root` is a PEM certificate trusted beside the system's roots, as a database URL's `sslrootcert` is. lettre takes it through `TlsParameters::builder(host).certificate_store(CertificateStore::Default).add_root_certificate(Certificate::from_pem(…)?)` (`src/transport/smtp/client/tls.rs:621`, `:240`, `:251`, `:694` of lettre 0.11.26).
    - It is public API, not behind `testing`, so that `int_smtp` can hand in a `TestAuthority`'s root (task 15).
  - `message.rs`: builds the lettre message once (R17):
    - `From` with the display name "Barras";
    - our `Message-ID`, a UUID v7 at the sender's domain, through `MessageBuilder::message_id(Some(…))` (`src/message/mod.rs:359` of lettre 0.11.26);
    - a plain-text body.
  - `mailer.rs`: `SmtpMailer::send(&OutgoingEmail) -> Result<(), ProviderError>`.
    - Each attempt runs inside `tokio::time::timeout(send_deadline, …)`, since lettre bounds the connection alone (spec line 93).
    - The EHLO name is the sender's domain, through `hello_name(ClientId::Domain(…))` (`src/transport/smtp/async_transport.rs:381`).
    - Attempts go through `retrying` (`crates/adapters/providers/src/retry.rs:26-57`) with the mapping of R9.
    - `ProviderMetrics::of("smtp")` counts each attempt (`crates/adapters/providers/src/metrics.rs:55`, `:86`).
    - No error's sentence or source quotes an address, a reply's text or the message (`crates/adapters/providers/src/error.rs:11-41`).
- **Tests:** `src/tests/smtp.rs`, with no Docker, so `just test` runs them:
  - **a silent listener:** a `TcpListener` on `127.0.0.1` that accepts and never writes. `send` answers `PROVIDER_TIMEOUT` after three attempts, each about the 100 ms deadline, with zero jitter (R9);
  - a closed port answers `PROVIDER_UNAVAILABLE`;
  - **a scripted server**, a few lines of TCP that answer the SMTP greeting and replies from a list:
    - `451` at `MAIL` is tried three times;
    - `550` is tried once and answers `PROVIDER_REJECTED`;
    - the message the server receives carries our Message-ID and the EHLO name;
  - `SmtpUrl::parse`: each refused shape, by its problem, never quoting the URL;
  - each URL's mode: `smtps://` is `Wrapper`, `smtp://` elsewhere is `Required`, `smtp://` on `127.0.0.1`, `::1` or `localhost` is `Opportunistic` (R18);
  - a transport in `Required` mode, built by the crate's own constructor since the scripted server listens on `127.0.0.1`, against a server that offers no STARTTLS, is refused and sends nothing.
- **Commit:** `feat(BAR-15): send email over smtp`.

## Task 15: The mailer's contract test

- **Files:** `crates/adapters/providers/tests/int_smtp.rs`. It reads back through Mailpit's API with reqwest, which the providers adapter may take (`deny.toml:136`; R16).
- **Tests:**
  - a plaintext send to `MailpitContainer`: the message arrives with its sender, display name, subject, body and Message-ID;
  - a send over STARTTLS to `start_tls` with a `TestAuthority`'s certificate (§6), at `smtp://127.0.0.1:<port>`, which upgrades because Mailpit offers STARTTLS (R18);
  - a send to a server whose certificate names another host (`server_certificate_for`), or without the extra root, is refused, and Mailpit receives nothing: the upgrade never falls back to plaintext.
- **The test root:** an `int_` target cannot turn on the adapter's own `testing` feature (CLAUDE.md, "Test tiers"). `SmtpSettings::extra_root` is public API (task 14), so the STARTTLS tests hand it the `TestAuthority`'s root. A process test would set `SSL_CERT_FILE` instead, which `rustls-native-certs` reads (A.C).
- **Commit:** `test(BAR-15): check the mailer against mailpit`.

## Task 16: The bans, ADR-0040 and the docs of PR 3

- **Files:**
  - `deny.toml`:
    - `lettre` is banned with `barras-adapter-providers` as its wrapper;
    - 0BSD is allowed for `quoted_printable` alone, under `[[licenses.exceptions]]`, as `deny.toml:50-64` does for two others;
    - any crate lettre brings that `cargo deny check bans` names gets its own line;
    - `webpki-roots`, which lettre's other root feature would bring, stays out: it is under CDLA-Permissive-2.0, which `deny.toml` allows for `webpki-root-certs` alone (A.C).
  - `docs/adr/0040-<title>.md`, `Status: Proposed`. It records §3.3, R9, R10, R17 and the user agent of R8. Its row goes in the index.
  - One line in ADR-0012 and one in ADR-0035 (line 91) point to ADR-0040 (§8).
  - `CLAUDE.md`:
    - the `db-up` and `db-down` rows, and the `compose.yaml` line of the layout, gain Mailpit;
    - the ban list gains `lettre`;
    - the licence line gains 0BSD;
    - "Every outside system is a port" gains the second shape and the user agent per binary.
- **Note:** `barras-ingest` takes the providers adapter as a dev dependency alone (`apps/ingest/Cargo.toml:37`), so its release build compiles no lettre until its first real provider; `barras-api`'s does from Task 21. Measured in a release build: lettre about 2.6 s of compilation, and `nom`, which lettre alone brings, about 1.4 s, in parallel with the rest. ADR-0040 records it.
- **Commit:** `docs(BAR-15): propose adr-0040 for email over smtp`.

**PR 4: HTTP and wiring (`feat/BAR-15-sign-in-routes`).**

## Task 17: `Retry-After` from a module error

- **Files:** `crates/adapters/http/src/error.rs`:
  - `ApiError` gains `retry_after: Option<Duration>` (`crates/adapters/http/src/error.rs:27-35`);
  - `From<E: AppError>` copies `retry_after()` (`crates/adapters/http/src/error.rs:239-248`);
  - `into_response` writes the header in whole seconds, rounded up, at least 1 (`crates/adapters/http/src/error.rs:276-288`) (R7);
  - `rate_limited()` (`crates/adapters/http/src/error.rs:169-177`) keeps the layer's header as today.
- **Tests:** inline:
  - a module error with 1.2 s answers `Retry-After: 2`;
  - one with 0.1 s answers `1`;
  - one with `None` answers no header.
- **Commit:** `feat(BAR-15): answer retry-after from a module error`.

## Task 18: `Access::signed_in()` and the Bearer guard

- **Files:**
  - `crates/adapters/http/src/router.rs`:
    - `Access` gains a private flag and `signed_in()`, whose `x-permission` is `signed_in` (D3) (`crates/adapters/http/src/router.rs:17-43`);
    - for any access but `public()`, `route` adds `UNAUTHENTICATED` and `TOKEN_EXPIRED` to `x-error-codes`, inserts a 401 `ErrorEnvelope` response where the operation has none, and wraps the method router in the guard (`crates/adapters/http/src/router.rs:78-118`) (R6);
    - `ApiRouter` keeps whether any route needs the guard, through `with_state` (`crates/adapters/http/src/router.rs:149-151`).
  - `crates/adapters/http/src/auth.rs`, new:
    - `Authenticator { verifier: Arc<dyn AccessTokenVerifier>, clock: Arc<dyn Clock> }`, which a layer puts in every request's extensions;
    - the guard reads `Authorization: Bearer <token>`. A missing header, another scheme or an empty token is `UNAUTHENTICATED`. Otherwise it calls `verify(token, clock.now())` and leaves the `Principal` in the extensions;
    - the extractor `SignedIn(Principal)` takes the guard's `Principal`, or runs the same check when there is none.
    - The guard and the extractor never log the token (ADR-0015).
  - `crates/adapters/http/src/app.rs`: `HttpAppBuilder::authentication(verifier, clock)` beside its other fields (`crates/adapters/http/src/app.rs:77-86`). `build` records a problem when a route needs the guard and none was given.
- **Tests:** in `src/tests/`, since they need the kernel's `testing` feature for `FixedTokens` (`crates/kernel/src/auth.rs:76-112`):
  - a signed-in route answers 401 `UNAUTHENTICATED` with `WWW-Authenticate: Bearer` (`crates/adapters/http/src/error.rs:283-285`) to no header, to `Basic`, and to an unknown token;
  - it answers 401 `TOKEN_EXPIRED` to an expired one, and 200 to a good one;
  - its operation lists both codes and documents 401;
  - `metadata_problems` passes (`crates/adapters/http/src/openapi.rs:63-133`);
  - `TestClient`'s guard accepts each answer (`crates/adapters/http/src/testing/test_client.rs:229-255`). This is the case the 401 of `GET /me` rests on;
  - `build` without `authentication` refuses a signed-in route;
  - `public()` routes are unchanged.
- **Commit:** `feat(BAR-15): guard signed-in routes with a bearer token`.

## Task 19: The identity routes

- **Files:**
  - `crates/adapters/http/Cargo.toml`: `barras-identity` as a dependency, and again with `testing` as a dev-dependency, then `just hakari`.
  - `crates/adapters/http/src/identity/routes.rs`: the seven BAR-15 rows of §3.11, each added through `ApiRouter::route(routes!(…), access, codes)`, under the tag `identity`.
    - Each route lists its codes from §3.11, with `IDENTITY_UNAVAILABLE` (D2), and documents each status it can answer: 401, 409, 422, 429, 503.
    - The handlers take `ConnectInfo<SocketAddr>`, which the first layer has made the client's address (ADR-0036), and pass its IP to the use case.
  - `crates/adapters/http/src/identity/dto/`:
    - `request_code.rs`, `verify_code.rs`, `refresh.rs`, `sign_out.rs` and `accept_consent.rs` for the bodies;
    - `signed_in.rs`, `me.rs` and `consent.rs` for the answers.
    - Every DTO takes `#[serde(rename_all = "camelCase")]`.
    - The email takes a garde `custom` rule that calls `EmailAddress::parse`. Its message is `is not valid`, which never quotes the input (ADR-0029).
    - The code is six digits by a garde rule. The refresh token is checked by `RefreshToken::parse`.
    - Times are RFC 3339.
  - `crates/adapters/http/src/lib.rs`: `identity_routes(use cases)`, with the use cases as its state.
- **Tests:** in `src/tests/identity.rs`, through `TestClient`, over the use cases with identity's fakes (dev-dependency on `barras-identity` with `testing`):
  - each route's success shape, in camelCase;
  - each listed code at its status;
  - a 422 keyed `email` for a bad address;
  - a 429 with `Retry-After`;
  - a 503 for each unavailable code.
- **Commit:** `feat(BAR-15): serve the email code, session and me routes`.

## Task 20: The configuration

- **Files:**
  - `apps/api/Cargo.toml`: `barras-identity` and `barras-adapter-crypto`, and `barras-adapter-crypto` with `testing` as a dev-dependency (`apps/api/Cargo.toml:8-27`), then `just hakari`.
  - `apps/api/src/config.rs`: `API_ACCESS_TOKEN_KEYS`, `API_HMAC_KEY`, `API_SMTP_URL` and `API_EMAIL_FROM` join `VARIABLES` (`apps/api/src/config.rs:51-62`) and `from_env` (`apps/api/src/config.rs:64-89`).
    - Each has a value type, as `ValkeyUrlValue` has (`apps/api/src/config.rs:144-215`), which answers `None` on a bad value, so the problem names the variable alone (`crates/bootstrap/src/environment.rs:144-162`).
    - The first three are `Secret` (`crates/bootstrap/src/secret.rs:18`, `:44-46`).
    - `API_EMAIL_FROM` is an `EmailAddress`.
  - **The fingerprint check.** Unless `APP_ENV` is `local`, `from_env` refuses a key whose fingerprint (R27) is one of those compiled into `config.rs` for `.env.example`'s keys, naming the variable (spec line 117).
  - `.env.example` gains the four. Its key is made with `openssl genpkey -algorithm ed25519 -outform DER`, base64 of PKCS#8 v1 (R5), its HMAC key is 32 random bytes, `API_SMTP_URL=smtp://127.0.0.1:1027` (R1), and the sender of §5. Each value keeps to the file's rule, which standard base64 meets (spec §5).
- **Tests:**
  - inline: each value type, good and bad;
  - a test reads `.env.example` with the testkit's `env_file` and checks that the compiled fingerprints are its keys', so the two never drift;
  - `apps/api/tests/e2e_process.rs`:
    - under `staging`, `.env.example`'s key and its HMAC key are refused, each by its variable's name;
    - a malformed key and a malformed SMTP URL are refused, each by name;
  - **the process tests that run under `staging`** get `TestKeys` from the crypto adapter's `testing` feature and `API_SMTP_URL` at `closed_port()` (R12). These are `apps/api/tests/e2e_process.rs:261`, `:311` and `:349`, `apps/api/tests/e2e_realtime.rs:407` and `apps/api/tests/e2e_tls.rs:69`;
  - the `.env.example` checks pass unchanged (`apps/api/tests/e2e_openapi.rs:49-107`; `apps/ingest/tests/e2e_process.rs:436-466`): each new variable starts with `API_`.
- **Commit:** shared with tasks 21 and 22 (see "How the work runs").

## Task 21: The email queue

- **Files:**
  - `apps/api/Cargo.toml`: `barras-adapter-providers` (`apps/api/Cargo.toml:8-27`), then `just hakari`.
  - `apps/api/src/mail_queue.rs`: `QueuedCodeMailer`, which implements identity's `CodeMailer`.
    - It uses `tokio::sync::mpsc` with room for 1,024 messages. `reserve` is `try_reserve_owned`, which on a full queue answers `SignInUnavailable`; `fill` sends through the `OwnedPermit` it gave (R10).
    - One worker sends at most 4 at once through `SmtpMailer`.
    - A failure logs its code alone: never the address, never the code.
    - The worker is aborted at shutdown, and what is queued is lost (spec line 98).
- **Tests:** inline, with a fake sender behind a small trait of the app:
  - a full queue answers `SIGN_IN_UNAVAILABLE`;
  - the worker sends each message once;
  - a failure is logged and the next message still goes;
  - the worker ends on shutdown.
- **Commit:** shared with tasks 20 and 22.

## Task 22: The wiring

- **Files:**
  - `apps/api/src/identity.rs`, new: `IdentityPorts`, a struct of the ports.
    - `IdentityPorts::wire(pools, valkey, keys, hmac_key, mailer)` serves `run()` and the tests.
    - `IdentityPorts::offline()` gives stand-ins that answer unavailable (R15).
  - `apps/api/src/lib.rs`:
    - `Dependencies` gains `identity: IdentityPorts` (`apps/api/src/lib.rs:50-71`);
    - `offline()` fills it with the stand-ins and keeps `RefuseEveryToken` (`apps/api/src/lib.rs:73-87`);
    - `build_app` builds the use cases, adds `identity_routes` beside the others (`apps/api/src/lib.rs:128-140`), and hands the builder `authentication(verifier, clock)`;
    - `run()` builds `AccessTokens` from the configuration and wires it in place of `RefuseEveryToken` (`apps/api/src/lib.rs:180`), for the routes and for `Realtime::on` (`apps/api/src/realtime.rs:46-48`) alike;
    - `run()` spawns the mail worker and stops it with the server (`apps/api/src/lib.rs:219-260`).
- **Tests:** `apps/api/tests/e2e_identity.rs`, each test with its own `PostgresContainer` and `ValkeyContainer`, the migrations applied, `TestKeys`, and identity's fake `CodeMailer`, through `TestClient`:
  - the code flow, from `GET /consent` through code and verify to `GET /me`, with `newUser` true and then false;
  - the same answer, status and body, for an address with an account and one without;
  - `CONSENT_OUTDATED` after a newer version is published with `PostgresContainer::psql` (`crates/testkit/src/postgres.rs:203`);
  - a sixth code request answers 429 with `Retry-After`;
  - refresh, a second refresh of the old token within the grace, reuse past it, then `SESSION_ENDED`;
  - sign-out, then refresh answers `SESSION_ENDED`;
  - `POST /me/consent`;
  - while Valkey is stopped (`ValkeyContainer::stop`, `crates/testkit/src/valkey.rs:199`), code and verify answer 503 `SIGN_IN_UNAVAILABLE`, and refresh still answers 200 (§3.10);
  - `GET /me` without a token answers 401 `UNAUTHENTICATED`, which `TestClient` accepts (task 18);
  - `GET /me` with a token that `TestKeys::sign_claims` signed over a claim set without `sub`, or with `exp` as a string, answers 401 `UNAUTHENTICATED` (R5).
  - `apps/api/tests/e2e_realtime.rs` gains one test: a token issued by `AccessTokens` gets `ready` from the gateway, on a real socket.
- **Then:** `just openapi`, and commit `openapi.json`.
- **Commit:** `feat(BAR-15): wire email code sign-in into barras-api`.

## Task 23: `infra/staging`

- **Files:**
  - `infra/modules/secrets/main.tf`:
    - a `tls_private_key` with `algorithm = "ED25519"`. Its PKCS#8 PEM, without armour or line breaks, becomes the value `<kid>:<base64>` of the secret `access-token-keys`. ring reads its PKCS#8 v1 (R5). The attribute's name in the `hashicorp/tls` version the task pins is verified against that provider's documentation when the task starts;
    - a `random_bytes` of 32, whose `base64` becomes `hmac-key`. That the resource exists in random 3.9.1 is to verify;
    - `smtp-url`, from a new sensitive variable;
    - each beside the others (`infra/modules/secrets/main.tf:38-69`);
    - `required_providers` gains `hashicorp/tls` (`infra/modules/secrets/main.tf:4-13`).
    - The generated keys live in the state, as the database passwords already do (`infra/modules/secrets/main.tf:50-55`).
  - `infra/modules/secrets/variables.tf` and `infra/staging/variables.tf`: `smtp_url` (sensitive) and `email_from`.
  - `infra/staging/main.tf`:
    - `API_EMAIL_FROM` joins `environment`;
    - `API_ACCESS_TOKEN_KEYS`, `API_HMAC_KEY` and `API_SMTP_URL` join `secrets` (`infra/staging/main.tf:84-98`).
  - `infra/staging/iam.tf`: the three new ARNs join the execution policy (`infra/staging/iam.tf:52-59`).
  - `infra/staging/.terraform.lock.hcl`: `hashicorp/tls`, with hashes for the platforms the lock file already covers. Which platforms it covers is to verify.
  - `infra/README.md`: the owner sets `smtp_url` with Mailtrap's credentials before the apply.
- **Proves:** `just infra-check`.
- **Commit:** `feat(BAR-15): give staging the token keys and the mail server`.

## Task 24: The docs of PR 4

- **`CLAUDE.md`:**
  - the realtime line on `RefuseEveryToken` (`CLAUDE.md:424`);
  - the `Dependencies` line (`CLAUDE.md:442`);
  - the variables (`CLAUDE.md:460`);
  - the HTTP codes table and the `ApiRouter::route` rule: `signed_in()` adds two codes and a 401 (`CLAUDE.md:304`);
  - the authentication section: the guard and the extractor;
  - the ban line for apps (no direct `lettre` or `jsonwebtoken`).
- **The module's `README.md`:** its routes.
- **Glossary:** any term the routes add.
- **Proves:** `just openapi-check`.
- **Commit:** `docs(BAR-15): document email code sign-in`.

## Task 25: The gate (once per PR)

1. `just verify` green locally. `just test-int` green.
2. `just quality` with the PR's paths. Its figures are read against `ub-mode`'s targets, which are not gates.
3. Code review of the PR's diff, as a fresh read that has not seen this plan.
4. **A security audit.** For PRs 1, 2 and 4, an audit of the token checks, the code challenge, rotation and the logs: no token, code, address or body is ever logged.
5. **By hand, after PR 4:**
   - `just db-reset`, then `just dev`;
   - a code request for `demo@barras.test`;
   - the code read in Mailpit's UI at `127.0.0.1:8027`;
   - verify, then `GET /me` (§7).
6. The `pr` skill writes the description, and `cargo xtask check-pr` passes.
7. The card goes to `EN PRUEBA` when PR 4 opens.

## Merge Danger

- **PR 4 adds four required variables.** `API_ACCESS_TOKEN_KEYS`, `API_HMAC_KEY`, `API_SMTP_URL` and `API_EMAIL_FROM` are all required. `just dev` stops at start on every existing `.env` until its owner copies the four lines from `.env.example`. `just db-deploy` is not affected: `barras-api migrate` reads `API_DATABASE_URL` alone (`apps/api/src/database_commands.rs:30-31`, `apps/api/src/config.rs:99-109`).
- **The deploy of staging stops at start** until the owner applies `infra/` with `smtp_url` set. Apply first, then merge PR 4.
- **Mailpit must be running.** `just db-up` now starts it. A running stack started before PR 3 lacks it until `just db-up` runs again.
- **A new crate.** PR 1 adds `barras-adapter-crypto` and `barras-identity`, so every branch open at the time needs `just hakari` after rebasing.
- **New code in the release build.** PR 4's release build of `barras-api` gains reqwest, lettre and jsonwebtoken. PR 3's release build of `barras-ingest` gains lettre.

## Appendix A: Spike findings

Both spikes ran on 2026-12-13, on Rust 1.100.0 and macOS, in throwaway crates outside the workspace.

**A.C: lettre 0.11.26, against Mailpit 1.35.0.**
- Features: `default-features = false`, with `smtp-transport`, `builder`, `tokio1`, `tokio1-rustls`, `ring` and exactly one root feature. With none, the build fails (`src/lib.rs:263`). Nothing brings `aws-lc-rs`.
- The root features:
  - `rustls-native-certs` reads the system's store, and `SSL_CERT_FILE` in its place when it is set, on macOS and Linux: the path sqlx and redis-rs take. Chosen.
  - `rustls-platform-verifier` ignores `SSL_CERT_FILE` on macOS.
  - `webpki-roots` brings a crate under CDLA-Permissive-2.0, which `deny.toml` refuses.
- An explicit root works under every root feature, with no variable: `TlsParameters::builder(host).certificate_store(…).add_root_certificate(Certificate::from_pem(…)?).build()` (`src/transport/smtp/client/tls.rs:621`, `:240`, `:251`, `:331`, `:694`).
- `starttls_relay` (`src/transport/smtp/async_transport.rs:175`) requires STARTTLS. `timeout` (`:416`) bounds the TCP connection alone (`src/transport/smtp/client/async_net.rs:166-167`).
- A certificate refused, by an unknown issuer or another name, is a connection error: `is_tls()` is false, and it is not permanent.
- A plaintext client against a server that requires STARTTLS gets `530 5.7.0 Must issue a STARTTLS command first`, a permanent error.
- A client in the wrong TLS mode for its port hangs without end. Only an outer `tokio::time::timeout` ends it.
- Mailpit serves TLS with `--smtp-tls-cert` and `--smtp-tls-key`, plus `--smtp-require-starttls` for STARTTLS or `--smtp-require-tls` for TLS from the start. With both, it refuses to start.
- `cargo deny check advisories licenses`, with the workspace's `deny.toml`, found no advisory; its one advisory error is the workspace's ignore that this tree never meets (D4). `builder` brings `quoted_printable` 0.5.2, under 0BSD, the one licence refused, which needs the exception of task 16.
- With `Tls::Opportunistic`, lettre upgrades when the server offers STARTTLS and returns the upgrade's error when it fails (`src/executor.rs:159-165`).

**A.D: jsonwebtoken 12.0.0 with `rust_crypto`, Ed25519.**
- With no `use_pem` feature there are no PEM functions. Keys load from DER.
- `EncodingKey::from_ed_der` never fails at load. A bad private key fails at the first `encode` with `InvalidEddsaKey` (`src/crypto/rust_crypto/eddsa.rs:21`): truncated DER, random bytes, an RSA or a P-256 key, a raw seed, a public key. A PKCS#8 v1 key from `openssl genpkey` signs and verifies.
- `DecodingKey::from_ed_der` takes the raw 32-byte public key, and reads only its first 32 bytes. A key under 32 bytes panics at decode (`eddsa.rs:48`); one of another pair fails with `InvalidSignature`.
- A sign-and-verify round trip at start catches every bad private key and a pair that does not match.
- ring 0.17.14 reads three keys, and each signs with jsonwebtoken and verifies with ring's public key: one from `Ed25519KeyPair::generate_pkcs8` (PKCS#8 v2, 83 bytes); one built from the 16-byte v1 prefix and 32 random bytes (48 bytes); one from `openssl genpkey` (48 bytes). ring refuses a truncated key and a P-256 key at load.
- jsonwebtoken never checks `typ`. It checks, in order: `alg`, the signature, the claims as JSON, the required claims, then `exp`.
- A claim of the wrong type fails with a `Json` error whose text quotes the value.
- `cargo deny check advisories licenses`, with the workspace's `deny.toml`: no advisory, and every licence allowed; the one advisory error is the ignore of D4. The tree holds `rsa` 0.10.0 and `ed25519-dalek` 3.0.0, and no `ring`.
