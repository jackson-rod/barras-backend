# ADR-0039: Identity: the consent, the email code, the tokens, the sessions and the access

Status: Accepted
Date: 2026-12-13

## Context

- ADR-0038 decided that Barras owns identity without passwords, and left to the stage 1 spec the codes' length, lifetime, attempts and storage, the routes and the tables, and how long an idle session lives. The BAR-14 spec settled them; the BAR-15 plan refined them as the code was written (its R1 to R27).
- Colombia's Ley 1581 de 2012 asks prior, express and informed authorisation (arts. 3 and 9). Its decree 1377 de 2013 accepts authorisation given by unequivocal conduct (art. 7), and asks the controller to keep proof of it (art. 8).
- The app cannot know whether an address already has an account, and the server must not tell it: an answer that differs by account lets anyone test which addresses use Barras.
- jsonwebtoken dropped its ring backend in 10.0, and 9.3.1, the last on ring, has CVE-2026-25537, fixed in 10.3.0. By default it requires `exp` alone, and a spike saw it accept a token without `iss` or `aud` though their values were set. It checks `exp` against the system's clock, while the kernel's `AccessTokenVerifier::verify` takes the caller's `now`.
- `identity` is the first module with use cases of its own, so no pattern said yet how a use case writes several tables at once, what a domain type's constructor returns, or what a port that cannot fail answers.

## Decision

### The consent

- Every request that can create an account carries `consentVersion`, the version of the text the person accepted: `POST /api/v1/auth/email/code`, `POST /api/v1/auth/apple` and `POST /api/v1/auth/google`. Without it the answer is 422 `VALIDATION_FAILED`; with another version than the current one, 409 `CONSENT_OUTDATED`; the same whether the account exists. Passkey sign-in creates no account, and carries none.
- The app shows the consent once per device and version, and remembers the acceptance there. Accepting it is a tap on a button that says so.
- When the proof creates an account, the server records the acceptance with it: the user, the version and the time. When the account exists and its latest acceptance is of an older version, it records the new one.
- The text lives on the server, in `barras.consent_versions`: its kind, its name, its text, the SHA-256 of the text and its publication time. A migration publishes each version; the current one is the latest published. `GET /api/v1/consent` answers it to anyone. BAR-15 publishes a development text as `draft-1`; the legal review of the launch (L-01) replaces it, as a new version.
- A user whose latest acceptance is not the current version keeps their session: `Me` says `consentCurrent: false`, and `POST /api/v1/me/consent` records the new one. The server does not block; whether the app may go on without it is L-01's question.
- No sign-up step of its own: the proof routes create the account when none exists, and answer the same session as a sign-in, with `newUser: true`.

### The email code

- A code is 6 digits from the operating system's random source, drawn without modulo bias. It lives 10 minutes and allows 5 attempts; a new request for the same address replaces the one before it.
- Every request with a valid address and the current consent sends a code, whether an account exists or not, so the answer, its time and the email say nothing of the account.
- An address is kept in its canonical form: trimmed, lower case, at most 254 characters, visible ASCII alone, with no space and no control character, since it goes into an email's headers; one `@` between a non-empty local part and a domain that holds a dot. No dot or `+` is removed.
- The challenge lives in Valkey at `barras:auth:code:{digest}`, where the digest is the HMAC-SHA-256 of the canonical address under `API_HMAC_KEY`. It holds the HMAC of the address's digest and the code under the same key, the attempts made and the consent version, and expires with the code. No address and no code is stored in clear.
- A verify counts its attempt before it compares, in one step, so that concurrent guesses cannot pass five; the right code deletes the challenge, so a code signs in once.
- The same step counts an address's wrong guesses, at most 10 a day across its codes, at `barras:auth:wrong:{digest}:{day}`. Past them, a verify of a live code compares nothing, spends no attempt and answers 429 `RATE_LIMITED` until the day ends; a verify that finds no live code counts nothing. Like the limiter's windows, a day is counted on Valkey's clock from the Unix epoch: a UTC day, which ends at 19:00 in Bogotá.
- A wrong code with attempts left is 401 `CODE_INVALID`. No live challenge, because it expired, was used or ran out of attempts, is 401 `CODE_EXPIRED`, a wrong fifth guess included, and the app offers a new code. A challenge whose consent version is no longer the current one is 409 `CONSENT_OUTDATED`.
- The email is Spanish, from `API_EMAIL_FROM` with the display name "Barras"; the domain's `CodeEmail` writes it. Its subject is "Tu código para entrar a Barras". The code is in its text alone, never in the subject, which a locked phone shows:

  ```text
  Hola:

  Tu código para entrar a Barras es:

  <code>

  Vence en 10 minutos. No lo compartas con nadie: Barras nunca te lo pedirá.

  Si no lo pediste, ignora este correo.
  ```

- The consent's text is Spanish too. The development text of `draft-1` is in the migration that publishes it; L-01 writes the text that replaces it.
- How the email is sent, over SMTP, is ADR-0040's.

### The access token

- A JWT signed with Ed25519 (`EdDSA`), header `typ: at+jwt` and the signing key's `kid`. Its claims: `sub` (the user id), `sid` (the session id), `role` (the kernel's role code, `trader`), `plan` (the kernel's plan code, `LITE` or `PRO`), `plan_exp` when the plan expires, `auth_time` (the time its session started, which every refresh keeps; BAR-95 plan, Q2), `iat`, `exp`, `iss` (`barras-api`) and `aud` (`barras-app`). Issuer and audience name no domain.
- It lives 15 minutes. The app treats it, and the refresh token, as opaque: it reads the user, the plan and the expiry from the answers, never from a token.
- `API_ACCESS_TOKEN_KEYS` is a `Secret` list, separated by commas, of `<kid>:<standard base64 of the PKCS#8 DER of an Ed25519 key>`, v1 or v2, each `kid` 1 to 64 characters of `A-Z a-z 0-9 . _ -`. The first key signs; every key verifies. A rotation takes three deploys: add the new key second; move it first; after 15 minutes, remove the old one.
- A key is read by ring, which gives its public key; each key must sign a probe token that its public key verifies, or the binary refuses to boot, naming the variable.
- A key's fingerprint is the SHA-256 of its public key, so the same key in v1 or v2 has one fingerprint. `.env.example` carries a working key and HMAC key in a public repository, so outside `APP_ENV=local` the binary refuses both, known by fingerprints compiled in.
- jsonwebtoken 12 with its `rust_crypto` backend and no default feature. The verifier:
  - checks the header itself: `alg` is `EdDSA`, `typ` is `at+jwt`, and `kid` names a loaded key;
  - requires `exp`, `iss`, `aud` and `sub`, and the issuer and the audience as single strings;
  - turns jsonwebtoken's time checks off, with a leeway of 0, and compares `exp` with the caller's `now`: `now >= exp` is `AuthError::Expired`;
  - answers every other failure `AuthError::Invalid`, never a message of jsonwebtoken's, which can quote the value it refused.
- A new adapter, `crates/adapters/crypto` (`barras-adapter-crypto`), owns the tokens and the secrets: it issues access tokens for identity's `AccessTokenIssuer`, verifies them as the kernel's `AccessTokenVerifier`, for the HTTP routes and the realtime gateway alike, draws codes and refresh tokens for `SecretSource`, and computes the digests of `Digester`. BAR-16 adds the ID tokens' checks, and BAR-95 the passkeys'.
- `cargo deny` bans `jsonwebtoken` outside that crate, and `ring` outside it and rustls's and rcgen's crates; BAR-95 adds its WebAuthn library, webauthn-rs (ADR-0041).

### Sessions and refresh tokens

- A session starts at each sign-in or sign-up, so each device holds its own. It ends after 30 days without a refresh, 90 days after it started, at sign-out, or when its refresh token is reused; an end is reached at its very instant.
- A refresh token is 32 bytes from the system's random source, sent as base64url without padding. The server keeps only its SHA-256, in `barras.refresh_tokens`, with its session, its time and the token that replaced it.
- `POST /api/v1/auth/refresh` rotates it: the old token is marked replaced, a new one and a new access token come back, and the session's last use moves.
- Reuse of a replaced token revokes its session. One grace, once: a token presented again within 30 seconds of its rotation, while its successor has never been presented, rotates once more and retires that successor, so that an answer lost on a weak network does not end the session, and a thief who presents the old token first never holds a live token beside the person's app.
- Any refresh that fails, for an unknown, expired, revoked or reused token, answers 401 `SESSION_ENDED`, which tells nobody which. `POST /api/v1/auth/sign-out` revokes the token's session and always answers 200 with `data: null`.
- An access token stays valid until its expiry, at most 15 minutes after sign-out, and so does an open websocket that it authenticated: no request reads the session to authorise (ADR-0010).
- Ended sessions are not pruned in this stage.

### Apple and Google (BAR-16)

- `POST /api/v1/auth/nonce` gives a nonce of one use, kept in Valkey for 10 minutes.
- `POST /api/v1/auth/apple` and `POST /api/v1/auth/google` take `{ idToken, nonce, consentVersion }`, and answer the session above.
- The ID token is checked for its signature against the provider's key set, its issuer, its audience (`API_APPLE_AUDIENCES`, `API_GOOGLE_AUDIENCES`), its expiry and the nonce, which the check consumes; the crypto adapter compares the nonce itself, since jsonwebtoken has no such check. Any failure answers 401 `ID_TOKEN_INVALID`.
- `barras-api` fetches each key set at start, every 6 hours, and at most once a minute when a token names a key it does not hold, never on a request's path (ADR-0040). A token that arrives before its key set has loaded answers 503 `SIGN_IN_UNAVAILABLE`.
- Linking: the provider's subject finds its user first, whatever the token says of the email; without one, an email the provider vouches for finds the user with that address and links the identity to it; without one either, a user is created with the consent. A token whose subject is unknown and whose email the provider does not vouch for answers 403 `EMAIL_NOT_VERIFIED`. Apple's private relay address is another address, so it makes another user.
- Apple vouches for an email it says is verified. Google, in its own words, is authoritative for an address only when it ends in `@gmail.com`, or when `email_verified` is true and the token carries `hd`, a Google Workspace account; for any other, `email_verified` says only that the address was proven when the account was made, and it may have changed hands since. Barras takes Google's word in those two cases alone, and in both requires `email_verified` to be true (BAR-16 plan Q1).

### Authorisation (BAR-17)

- The kernel holds the catalog: a `Permission` enum, named `<resource>:<action>`, and what each role grants, in code. Each stage adds the permissions of its routes. A migration writes `barras.permissions` and `barras.role_permissions` from it, and an `int_` test fails when the tables and the code differ.
- The guard reads the token alone: the role grants the permission, and the entitlements allow the feature (ADR-0010).
- `ApiRouter::route` adds to a route's document the codes its access brings: `UNAUTHENTICATED` and `TOKEN_EXPIRED` at 401 for any access but `public()`; `PERMISSION_DENIED` at 403 when it names a permission, and `PLAN_REQUIRED` at 403 when it names a feature. For any access but `public()`, the router verifies the Bearer token before the handler runs, so no route can declare an access its handler never checks.
- BAR-15 adds `Access::signed_in()`, whose `x-permission` is `signed_in`, for `GET /api/v1/me` and `POST /api/v1/me/consent`; BAR-17 replaces it with `account:read` and `account:write`.

### Rate limits, and Valkey down

- Each limit is a scope of the Valkey `RateLimiter`; a refusal answers 429 `RATE_LIMITED` with `Retry-After`, which a module error now carries through the kernel's `AppError::retry_after`:

| Scope | Key | Limit |
| --- | --- | --- |
| `code_email_hour` | the address's digest | 5 an hour |
| `code_email_day` | the address's digest | 10 a day |
| `code_peer` | the client's address | 60 an hour |
| `verify_peer` | the client's address | 120 an hour |
| `sign_in_peer` | the client's address | 60 a minute, for the nonce, Apple, Google and the two passkey options routes |

- One limit is not a scope: an address's wrong guesses (above). The limiter counts every call, and a guess is known to be wrong only after its compare, so a scope before the compare would count verifies that test nothing, and a stranger with made-up codes could stop an address's verifies without asking for a code. Its days are counted from the Unix epoch on Valkey's clock, as the scopes' windows are.
- Refresh and sign-out take no limit: a refresh token has 256 bits, and a limit by address would also hit the many phones behind one carrier's address.
- The codes, the nonces, the ceremonies and the limits live in Valkey, so every route that signs in or up answers 503 `SIGN_IN_UNAVAILABLE` while it cannot be reached. Refresh, sign-out and every signed-in route need Postgres alone, and keep working. The `valkey` probe stays optional (ADR-0033).

### The routes, the codes and the tables

- The routes are those of the BAR-14 spec §3.11, each answering the envelope (ADR-0005). `SignedIn` is `{ accessToken, accessTokenExpiresAt, refreshToken, newUser, user }`, where `user` is a `Me`: `{ id, email, role, plan, planExpiresAt, consentVersion, consentCurrent, createdAt }`.
- The identity codes:

| `error.code` | Status | When |
| --- | --- | --- |
| `CONSENT_OUTDATED` | 409 | The consent version sent, or the one a code was asked with, is not the current one |
| `CODE_INVALID` | 401 | A wrong email code, with attempts left |
| `CODE_EXPIRED` | 401 | No live code for the address: expired, used, or out of attempts |
| `SESSION_ENDED` | 401 | A refresh token that is unknown, expired, revoked or reused |
| `ID_TOKEN_INVALID` | 401 | An Apple or Google ID token that fails a check, its nonce included |
| `EMAIL_NOT_VERIFIED` | 403 | The provider does not say the email is verified |
| `PASSKEY_INVALID` | 401 | A passkey answer that fails, or a ceremony that expired or was used |
| `PASSKEY_ALREADY_REGISTERED` | 409 | The credential is registered already |
| `PASSKEY_LIMIT_REACHED` | 409 | The user holds 5 passkeys already, the most one may hold (BAR-95 plan Q1) |
| `RECENT_SIGN_IN_REQUIRED` | 403 | A passkey's registration from a session that started more than 10 minutes ago: the person signs in again first (BAR-95 plan Q2) |
| `RATE_LIMITED` | 429 | A limit above; `Retry-After` says when to try again |
| `SIGN_IN_UNAVAILABLE` | 503 | Valkey cannot be reached, the email queue is full, or the key set has not loaded |
| `IDENTITY_UNAVAILABLE` | 503 | Postgres cannot be reached, or a token could not be signed; any identity route can answer it |
| `PERMISSION_DENIED` | 403 | The role does not grant the route's permission (BAR-17) |
| `PLAN_REQUIRED` | 403 | The plan does not allow the route's feature (BAR-17) |

- The app acts on `error.code`, never on the status alone: it refreshes on `TOKEN_EXPIRED` and on nothing else, so a 401 of a public route, as `SESSION_ENDED`, never starts a refresh.
- The tables, all in `barras` and written by migrations: `roles`, `users`, `user_identities`, `sessions`, `refresh_tokens`, `consent_versions` and `user_consents` in BAR-15; `permissions` and `role_permissions` in BAR-17; `passkeys` in BAR-95. They replace the design's `email_challenges`, since the codes live in Valkey.
- The tickets go in this order: BAR-15, the base; BAR-17, so that stage 2's routes declare their permissions from the start; BAR-16, which needs the Apple and Google client ids; BAR-95, which needs the domain and its own spike.

### Patterns for every module

- **An atomic step is one port method.** A step that must happen whole or not at all, such as a sign-in's account and session, a rotation or a sign-out, is one method of a port, which the Postgres adapter runs in one transaction. The decision stays a pure function of the domain, such as `rotation::decide`, which the adapter calls inside the transaction, after locking the rows it reads, and which the fakes of the use case tests call too.
- **A domain constructor's error is its own.** A domain type's constructor returns a small error of its own, such as `EmailAddressError` or `NotACode`, with no code and no kind, whose message names the rule broken and never the input. The DTO's validation turns it into a field of 422 `VALIDATION_FAILED`, and the module error keeps the failures of the use cases.
- **A port that cannot fail answers a plain value**, as the kernel's `Clock::now` does: identity's `Digester`, whose HMAC and SHA-256 cannot fail. ADR-0006's `Result<T, <Module>Error>` binds every use case and every port that can fail.
- **Reads come before the step that spends.** A use case reads what can fail, and draws its secrets, before the step that spends a code or a token, so that an outage spends nothing. When the read cannot come first, as a refresh's account, which only the presented token names, the step reads it itself, in its transaction: after the spend, only signing is left.

## Consequences

- Gain: no answer, timing or email tells whether an address has an account. No address, code or refresh token is stored in clear, and a leaked table of digests is useless without `API_HMAC_KEY`.
- Gain: an outage of Valkey stops new sign-ins alone; a signed-in user notices nothing. An outage of Postgres during a refresh spends no token, so it signs nobody out.
- Gain: a key rotation never signs anybody out, and a stolen refresh token and the real app cannot both go on.
- Cost: every sign-up or sign-in by email sends an email, and the email provider is on the path to signing in (ADR-0038).
- Cost: a signed-out device keeps its access token for up to 15 minutes, and its websocket with it.
- Cost: a sign-in's account and session can only be written after the code is found right, and no transaction spans Valkey, which spends the code, and Postgres, which writes them. Postgres failing between the two spends a right code: the person asks for a new one.
- Cost: ten wrong guesses stop an address's verifies until the UTC day ends, at 19:00 in Bogotá, and five spend its live code. A stranger who knows the address can do either, but only against a code someone asked for, each of which emails the person.
- Cost: a key rotation takes three deploys, and every deployed environment must carry keys of its own.
- A new consent text is a new migration; a new email text, a release of `barras-api`.
- The first three patterns bind every later module, and the fourth every step that spends. A module that needs another pattern proposes an ADR.
- ADR-0006 keeps its Decision; it gets a pointer to this record. ADR-0040 records the email adapter and the fetch of the key sets; ADR-0041, the passkeys.
