# BAR-14: Sign up and sign in

Date: 2026-12-13. Status: approved by the owner on 2026-12-13, with every recommendation of §9.

Ticket: BAR-14 (A-01), <https://trello.com/c/98WPJXgV>. The spec of stage 1 of the [work plan](../backlog/work-plan.md), Sign up and sign in. It governs the contract of BAR-15 (A-02), BAR-16 (A-03), BAR-17 (A-04) and BAR-95 (A-06); BAR-18 (A-05), the app's screens, follows it. Design: [foundation design](2026-11-15-barras-foundation-design.md) §6.2 and §8; ADR-0005, ADR-0006, ADR-0010, ADR-0012, ADR-0016, ADR-0029, ADR-0032, ADR-0033, ADR-0035, ADR-0038.

**Call** marks a decision of this spec that the owner did not confirm one by one: approving the spec accepted them.

## 1. Intent

ADR-0038 decided how a person gets in: no passwords; the consent first; then Apple, Google or a code sent to their email; then a passkey, which daily sign-in uses first. It left these to this spec and BAR-95 ([ADR-0038](../adr/0038-sign-in-without-passwords.md) line 29):

- the codes' length, lifetime, attempts and storage;
- the routes and tables;
- the WebAuthn library and its licence;
- the idle lifetime of a session;
- what serves the association files.

This spec settles them, and the rest a working sign-in needs: the access token's format and keys, the refresh token's rotation, how an email leaves the server, the rate limits, and the authorisation of each route. It also ends the placeholder of BAR-5: the binary wires `RefuseEveryToken` (`apps/api/src/lib.rs:180`), so every token is refused today (BAR-5 spec §3.3).

After this stage:

- A person accepts the consent, then signs up with an email code, Apple or Google, and is signed in. Nothing about them is kept or used before that acceptance.
- They sign in again with a passkey, Apple, Google or the email code. The email code and a new passkey recover an account.
- The app holds a 15-minute access token and a refresh token that rotates on every use.
- Every route declares who may call it, and the server checks it without reading the database.
- The realtime gateway accepts real tokens.

## 2. Scope

In scope, by ticket:

- **BAR-15 (A-02):**
  - the `identity` module, the first module crate, and `just new-module`, which creates the next ones;
  - users, roles, the consent and its records;
  - sign-up and sign-in with an email code;
  - the access token, the refresh token, sessions, refresh and sign-out;
  - `GET /api/v1/me`;
  - the email adapter, and Mailpit for local development;
  - `seeds/`, with the demo user.
- **BAR-17 (A-04):** the permission catalog, the guard of each route, and the entitlements in the token.
- **BAR-16 (A-03):** sign-in with Apple and Google, and account linking.
- **BAR-95 (A-06):** passkeys (register, sign in, recover), and the domain's two association files.

Out of scope:

- The app's screens and how it keeps its tokens (BAR-18).
- Account deletion with its 30-day grace, the list of a user's sessions and passkeys, and a change of email (the Perfil stage).
- Plans, subscriptions and Pro (the billing stage). Until then every user is on Lite (ADR-0010).
- The risk a user's answers imply (BAR-60).
- The final text of the consent, which the legal review (L-01) writes.
- The domain and its DNS (BAR-13), and the sending domain's records, which real email delivery needs.
- App Review (stage 9).

## 3. Decisions

### 3.1 The consent comes before any address is used (**Call**; ADR-0038)

ADR-0038 line 19 asks the consent "before any of their personal data is kept or used, the address an email code is sent to included". Ley 1581 de 2012 asks prior, express and informed authorisation (arts. 3 and 9). Its decree 1377 de 2013 accepts authorisation given by unequivocal conduct (art. 7), and asks the controller to keep proof of it (art. 8).

The app cannot know whether an address already has an account, and the server must not tell it (§3.2). So the consent comes before every request that can create an account, sign-in included:

- `POST /api/v1/auth/email/code`, `POST /api/v1/auth/apple` and `POST /api/v1/auth/google` each carry `consentVersion`, the version of the text the person accepted.
- The server refuses a request without it (422 `VALIDATION_FAILED`), or with a version other than the current one (409 `CONSENT_OUTDATED`). The answer is the same whether the account exists.
- The app shows the consent once per device and version, and remembers the acceptance there (owner question 1). Accepting it is a tap on a button that says so; BAR-18 designs the screen and L-01 reviews it.
- Passkey sign-in never creates an account, so it carries no consent.
- When the proof creates an account, the server records the acceptance with it: the user, the version and the time. When the account exists and its latest acceptance is of an older version, it records the new one.

The text lives on the server, so that L-01 can change it without a release of the app:

- `barras.consent_versions` holds each version: its kind (`data_processing`), its name, its text, the SHA-256 of the text and its publication time. A migration publishes each version; a new text is a new migration. The current version is the latest published.
- `GET /api/v1/consent` answers the current one, `{ version, text, publishedAt }`, to anyone.
- BAR-15 publishes a development text as version `draft-1`. L-01's text replaces it before launch, as a new version.

A user whose latest acceptance is not the current version keeps their session. `Me` says so with `consentCurrent: false`, and `POST /api/v1/me/consent { consentVersion }` records the new acceptance. Whether the app may go on without it is L-01's question; the server does not block.

With every account-creating request carrying the consent, no sign-up step of its own is needed: the proof routes create the account when none exists, and answer the same session as a sign-in, with `newUser: true`.

### 3.2 The email code (**Call**)

- A code is 6 digits, from the operating system's random source. It lives 10 minutes and allows 5 attempts. A new request for the same address replaces the code before it.
- Every request with a valid address and the current consent sends a code, whether an account exists or not. So the answer, its time and the email say nothing of the account. `POST /api/v1/auth/email/verify` with the right code signs in, or creates the account when there is none.
- The address is kept in its canonical form: trimmed, all of it lower case, at most 254 characters, visible ASCII alone (no space, and no control character such as a line break), one `@` between a non-empty local part and a domain that holds a dot. No dot or `+` is removed. Any other address is refused with 422 `VALIDATION_FAILED`.
- The challenge lives in Valkey, at `barras:auth:code:{digest}`, where the digest is the HMAC-SHA-256 of the canonical address under `API_HMAC_KEY`. It holds the HMAC of the code, the attempts made and the consent version the request carried, and expires with the code. No address and no code is stored in clear.
- A verify counts its attempt before it compares, in one step, so that concurrent guesses cannot pass five. The right code deletes the challenge in a step that only one request can win, so a code signs in once.
- An address may make 10 wrong guesses a day, across its codes, counted in the same step. Past them, a verify answers 429 `RATE_LIMITED`: it compares nothing and spends no attempt (§3.9).
- A wrong code answers 401 `CODE_INVALID`. No live challenge, because it expired, was used or ran out of attempts, answers 401 `CODE_EXPIRED`, and the app offers a new code.
- The challenge's consent version must still be the current one at verify; otherwise 409 `CONSENT_OUTDATED`, and the app shows the new text and asks for a new code.

### 3.3 Sending the email: SMTP from the providers adapter (**Call**; ADR-0040)

- One adapter sends every email over SMTP, with lettre. Mailpit receives it locally, Mailtrap now, and Amazon SES later, each by its URL alone. Both services take SMTP, and the HTTP template stays as ADR-0035 wrote it, every request a GET.
- The adapter lives in `barras-adapter-providers`, where ADR-0012 puts every outbound adapter (line 14). It is the template's second shape, which ADR-0040 records:
  - a connect timeout of 2 seconds, and a deadline of 10 seconds on each send, which the adapter sets around it: lettre's async transport bounds the connection alone, and a server that goes silent after it would hold the send forever (spike of 2026-12-13);
  - at most three attempts, each retry after a wait of full jitter from 250 ms and doubling, as ADR-0035's template. A connection failure, a timeout or a 4xx reply is tried again; a 5xx reply is not;
  - a `ProviderError` with the template's codes, whose sentence quotes no address, no reply and no message;
  - `cargo deny` bans `lettre` to that crate.
- `API_SMTP_URL` is a `Secret`. It is `smtps://` for TLS from the connection's start, or `smtp://` for STARTTLS, which the adapter requires, and refuses a server that does not offer. lettre builds the two as `relay` (TLS from the start, port 465 by default) and `starttls_relay` (STARTTLS required, port 587 by default), and the second fails rather than send in plaintext when the upgrade fails. Only an `smtp://` URL on a loopback host, as Mailpit's, may go in plaintext, as ADR-0035 allows `http` on loopback: it upgrades with STARTTLS when the server offers it, and goes in plaintext when it does not (BAR-15 plan, R18). SES offers STARTTLS on 587 and TLS on 465; Mailtrap offers STARTTLS on 587. A query string or a fragment is refused, as for `API_VALKEY_URL`.
- The send stays off the request's path. A code request puts the message in a bounded queue of `barras-api`, and a worker sends it. A full queue answers 503 `SIGN_IN_UNAVAILABLE`. A message still queued when the process ends is lost: the person asks for a new code.
- The email says the code and its lifetime, from `API_EMAIL_FROM` with the display name "Barras". Its text is Spanish, as the consent's (owner question 5). The code is in the body alone, never in the subject, which a locked phone shows.
- `barras-api` takes `barras-adapter-providers` for the first time. The release build of `barras-api` gains reqwest and lettre, and `just hakari` regenerates the generated crate.
- ADR-0035 names one user agent, `barras-ingest/<version>` (line 91). Each binary passes its own: `barras-api/<version>` for the key sets of BAR-16. ADR-0040 records it, and ADR-0035 gets a line that points there.
- The contract test of the mailer runs against a Mailpit container of the testkit, and reads the message back through Mailpit's API with reqwest, which the providers adapter may take. It is an `int_` test. Staging sends to Mailtrap's testing inbox until the sending domain has its DNS records.

### 3.4 The access token (**Call**; ADR-0038 sets its 15 minutes)

- A JWT signed with Ed25519 (`EdDSA`), header `typ: at+jwt` and the signing key's `kid`. Its claims: `sub` (the user id), `sid` (the session id), `role`, `plan`, `plan_exp` when the plan expires, `auth_time` (the time its session started, which every refresh keeps; BAR-95 plan, Q2), `iat`, `exp`, and `iss` and `aud`, constants in code that name no domain.
- It lives 15 minutes. The app treats it, and the refresh token, as opaque: it reads the user, the plan and the expiry from the answers, never from a token.
- `API_ACCESS_TOKEN_KEYS` is a `Secret` list, separated by commas, of `<kid>:<base64 of the PKCS#8 DER of an Ed25519 key>`. The first key signs; every key verifies. A rotation takes three deploys: add the new key second; move it first; after 15 minutes, remove the old one.
- jsonwebtoken 12 with its `rust_crypto` backend and no default feature. jsonwebtoken dropped its ring backend in 10.0, and 9.3.1, the last on ring, has CVE-2026-25537, fixed in 10.3.0. The probe of 2026-12-13 built it clean, and ran EdDSA and ES256 round trips from DER keys. The spike of the same day verified RS256 from a key's `n` and `e`, as Apple's and Google's key sets give them, and refused a wrong audience, a wrong issuer, an expired token, a changed payload, another key, `HS256` and `none`.
- Every check names its required claims, `exp`, `iss`, `aud` and `sub`: by default jsonwebtoken requires `exp` alone, and the spike saw it accept a token without `iss` or `aud` though their values were set. jsonwebtoken has no nonce check; the crypto adapter compares the nonce itself.
- A new adapter, `crates/adapters/crypto` (`barras-adapter-crypto`), owns the tokens:
  - it issues access tokens for the identity module's `AccessTokenIssuer`;
  - it verifies them as the kernel's `AccessTokenVerifier` (`crates/kernel/src/auth.rs:59-63`), which `apps/api` wires in place of `RefuseEveryToken`, for the HTTP routes and the gateway alike;
  - it verifies the ID tokens of BAR-16 against key sets it is handed, and the passkeys of BAR-95;
  - it draws codes and tokens from ring's system random, and computes HMAC-SHA-256 and SHA-256 with ring, which the release build already compiles through rustls.
- `cargo deny` bans `jsonwebtoken` to that crate, and the WebAuthn library of BAR-95 with it.
- `.env.example` must carry a key that works, in a public repository. So the binary refuses, unless `APP_ENV` is `local`, the key of `.env.example` and its `API_HMAC_KEY`, known by fingerprints compiled in, and names the variable.

### 3.5 Sessions and refresh tokens (**Call**; the idle lifetime is the owner's decision)

- A session starts at each sign-in or sign-up, so each device holds its own. It ends after 30 days without a refresh, 90 days after it started (owner question 2), at sign-out, or when its refresh token is reused.
- A refresh token is 32 bytes from the system's random source, sent as base64url. The server keeps only its SHA-256, in `barras.refresh_tokens`, with its session, its time and the token that replaced it.
- `POST /api/v1/auth/refresh { refreshToken }` rotates it: the old token is marked replaced, a new one and a new access token come back, and the session's last use moves.
- Reuse of a replaced token revokes its session, so that a stolen token and the real app cannot both go on. One grace: a token presented again within 30 seconds of its rotation, while its successor has never been presented, rotates once more, so that an answer lost on a weak network does not end the session.
- Any refresh that fails, for an unknown, expired, revoked or reused token, answers 401 `SESSION_ENDED`, so that the answer tells no attacker which.
- `POST /api/v1/auth/sign-out { refreshToken }` revokes the token's session and always answers 200 with `data: null`, so that it tells nothing either.
- An access token stays valid until its expiry, at most 15 minutes after sign-out, and so does an open websocket that it authenticated. No request reads the session to authorise (ADR-0010).

### 3.6 Apple and Google, BAR-16 (**Call**; ADR-0038 sets the checks)

- `POST /api/v1/auth/nonce` gives a nonce, single use, kept in Valkey for 10 minutes. The app hands the provider the form of it that the provider's SDK asks for, which BAR-16's plan fixes for each.
- `POST /api/v1/auth/apple` and `POST /api/v1/auth/google` take `{ idToken, nonce, consentVersion }`, and answer the session of §3.5.
- The ID token is checked for its signature against the provider's key set, its issuer, its audience (`API_APPLE_AUDIENCES`, `API_GOOGLE_AUDIENCES`), its expiry and the nonce, which the check consumes (ADR-0038). Any failure answers 401 `ID_TOKEN_INVALID`.
- `barras-api` fetches each key set through the providers adapter, at start and every 6 hours, and at most once a minute when a token names a key it does not hold. The fetch never runs on a request's path. A token that arrives before the key set has loaded answers 503 `SIGN_IN_UNAVAILABLE`.
- The providers adapter fetches the key sets; the crypto adapter verifies; `apps/api` bridges the two, as it bridges the realtime gateway to Valkey.
- Linking: the provider's subject finds its user first, whatever the token says of the email. Without one, an email the provider vouches for finds the user with that address and links the identity to it; without one either, a user is created with the consent. A token whose subject is unknown and whose email the provider does not vouch for answers 403 `EMAIL_NOT_VERIFIED` (BAR-16 plan R5).
- The provider must call the email verified. Apple's word is taken; Google's counts only for an address that ends in `@gmail.com` or on a token that carries `hd`, a Workspace account: for any other, `email_verified` says only that the address was proven when the account was made (BAR-16 plan Q1).
- Apple's private relay address is a different address, so it makes a different user. The app says so on the screen (BAR-18).

### 3.7 Authorisation, BAR-17 (**Call**)

- The kernel holds the catalog, beside `Role` (`crates/kernel/src/auth.rs:16`) and `Feature` (`crates/kernel/src/entitlements.rs:32`): a `Permission` enum, named `<resource>:<action>`, and what each role grants, in code. Each stage adds the permissions of its routes.
- `Access` (`crates/adapters/http/src/router.rs:17-24`) takes a `Permission` in place of its `&'static str`, in BAR-17. BAR-15 adds `Access::signed_in()`, for `GET /api/v1/me`, with the Bearer extractor that checks the token.
- The guard reads the token alone: the role grants the permission, and the entitlements allow the feature (`crates/kernel/src/entitlements.rs:86`). No request reads the database to authorise (ADR-0010).
- `SignedIn` hands a handler the principal the guard verified, and answers 500 on a route that is not signed in, without reading the token: a handler that takes the user sits behind the guard (BAR-17 plan R10).
- `ApiRouter::route` adds the codes that access brings to the route's document: from BAR-15, `UNAUTHENTICATED` and `TOKEN_EXPIRED` at 401 for any access but `public()`; from BAR-17, `PERMISSION_DENIED` at 403 when it names a permission, and `PLAN_REQUIRED` at 403 when it names a feature.
- A migration writes `barras.permissions` and `barras.role_permissions` from the catalog; an `int_` test fails when the tables and the code differ (ADR-0030: never a seed).

### 3.8 Passkeys, BAR-95 (**Call**; ADR-0041)

- Routes:
  - `POST /api/v1/auth/passkeys/registration/options` and `POST /api/v1/auth/passkeys/registration`, for a signed-in user;
  - `POST /api/v1/auth/passkeys/sign-in/options` and `POST /api/v1/auth/passkeys/sign-in`, public. Sign-in uses discoverable credentials, so the person types nothing.
- The options answer a ceremony id and WebAuthn's options. The state of the ceremony is kept in Valkey under that id for 5 minutes and taken once, success or failure.
- `barras.passkeys` keeps each passkey: its user, the credential id, the public key and the counter in the library's record, and its times. Never a biometric (ADR-0038).
- Recovery is the email code, then a new passkey.
- The library: webauthn-rs 0.6.3, with no OpenSSL in its tree. It needs the MPL-2.0 exception for five crates, not four: webauthn-rs, webauthn-rs-core, webauthn-rs-proto, webauthn-attestation-ca and crypto-glue, which comes from another repository of the same author (owner question 3). It also brings second majors of base64 (0.21), nom, rand_chacha, sha1, synstructure, and thiserror with thiserror-impl (1.0), none with an advisory and none bringing OpenSSL (BAR-95 plan R10). Of the others, webauthn_rp carries three advisories with no fix in the majors it takes; passkey-auth is clean, but its first release was 2026-05-13, and three of its versions came out in three days of November. BAR-95's spike checks the tree again before its plan.
- The relying party is the root domain of the app (ADR-0038), which `API_PASSKEY_RP_ID` names; `API_PASSKEY_ORIGINS` lists the `https://` origins the apps send, and the Android origins come from `API_ANDROID_APPS` (BAR-95 plan R7).
- The association files, `/.well-known/apple-app-site-association` and `/.well-known/assetlinks.json`, are served by `barras-api` through a door of its own, outside `/api/v1`, built in code from `API_APPLE_APP_IDS` and `API_ANDROID_APPS`. A JSON value cannot sit in `.env`, whose rule allows no brace or quote. The root domain must route `/.well-known/` to the API, or proxy it there, and the API answers 200 itself: never a redirect, which Apple's fetch and Android's verifier both refuse (owner question 6; BAR-95 plan R9).

### 3.9 Rate limits (**Call**)

Each limit is a scope of the Valkey `RateLimiter` (`crates/adapters/redis/src/rate_limiter.rs:89`). A refusal answers 429 `RATE_LIMITED` with `Retry-After` from the limiter (`RateDecision::Limited`, `rate_limiter.rs:76-82`).

| Scope | Key | Limit |
| --- | --- | --- |
| `code_email_hour` | the address's digest | 5 an hour |
| `code_email_day` | the address's digest | 10 a day |
| `code_peer` | the client's address | 60 an hour |
| `verify_peer` | the client's address | 120 an hour |
| `sign_in_peer` | the client's address | 60 a minute, for the nonce, Apple, Google and the two passkey options routes |

- One limit is not a scope: an address's wrong guesses, 10 a day across its codes (§3.2). The limiter counts every call (`rate_limiter.rs:26-33`), and a verify is known to be wrong only after its compare, so the challenge's own step counts them. A verify that finds no live code counts nothing: nobody stops an address's verifies without a code asked for, and each code asked for emails the person. Its days are counted from the Unix epoch on Valkey's clock, as the scopes' windows are, and its `Retry-After` is the time left of the day.
- `RateKey` has one constructor today, `RateKey::peer` (`rate_limiter.rs:53`); BAR-15 adds one for a digest.
- The kernel's `AppError` (`crates/kernel/src/error.rs:25-31`) gains `retry_after()`, `None` unless an error says otherwise, so that a module's 429 carries `Retry-After` as the adapter's own does (`crates/adapters/http/src/error.rs:169-176`).
- Refresh and sign-out take no limit: a refresh token has 256 bits, and a limit by address would also hit the many phones behind one carrier's address.

### 3.10 When Valkey is down (**Call**)

- The codes, the nonces, the ceremonies and the limits live in Valkey, so every route that signs in or signs up answers 503 `SIGN_IN_UNAVAILABLE` while it cannot be reached.
- Refresh, sign-out and every signed-in route need Postgres alone, and keep working. A signed-in user notices nothing.
- The `valkey` probe stays optional: readiness says `degraded`, and the HTTP API serves (ADR-0033).

### 3.11 The routes

Every route is under `/api/v1`, but the two association files. Every body is a JSON object; the answers use the envelope (ADR-0005). `SignedIn` is `{ accessToken, accessTokenExpiresAt, refreshToken, newUser, user }`, where `user` is a `Me`: `{ id, email, role, plan, planExpiresAt, consentVersion, consentCurrent, createdAt }`.

| Ticket | Route | Access | Answer | Its own codes |
| --- | --- | --- | --- | --- |
| BAR-15 | `GET /consent` | public | `{ version, text, publishedAt }` | none |
| BAR-15 | `POST /auth/email/code` | public | `data: null` | `VALIDATION_FAILED`, `CONSENT_OUTDATED`, `RATE_LIMITED`, `SIGN_IN_UNAVAILABLE` |
| BAR-15 | `POST /auth/email/verify` | public | `SignedIn` | `VALIDATION_FAILED`, `CODE_INVALID`, `CODE_EXPIRED`, `CONSENT_OUTDATED`, `RATE_LIMITED`, `SIGN_IN_UNAVAILABLE` |
| BAR-15 | `POST /auth/refresh` | public | `SignedIn` | `VALIDATION_FAILED`, `SESSION_ENDED` |
| BAR-15 | `POST /auth/sign-out` | public | `data: null` | `VALIDATION_FAILED` |
| BAR-15 | `GET /me` | signed in | `Me` | the access codes |
| BAR-15 | `POST /me/consent` | signed in | `Me` | `VALIDATION_FAILED`, `CONSENT_OUTDATED`, the access codes |
| BAR-16 | `POST /auth/nonce` | public | `{ nonce, expiresAt }` | `RATE_LIMITED`, `SIGN_IN_UNAVAILABLE`, `IDENTITY_UNAVAILABLE` |
| BAR-16 | `POST /auth/apple`, `POST /auth/google` | public | `SignedIn` | `VALIDATION_FAILED`, `ID_TOKEN_INVALID`, `EMAIL_NOT_VERIFIED`, `CONSENT_OUTDATED`, `RATE_LIMITED`, `SIGN_IN_UNAVAILABLE`, `IDENTITY_UNAVAILABLE` |
| BAR-95 | `POST /auth/passkeys/registration/options` | signed in | `{ ceremonyId, options }` | `RECENT_SIGN_IN_REQUIRED`, `PASSKEY_LIMIT_REACHED`, `RATE_LIMITED`, `SIGN_IN_UNAVAILABLE`, `IDENTITY_UNAVAILABLE`, the access codes |
| BAR-95 | `POST /auth/passkeys/registration` | signed in | `{ id, createdAt }` | `VALIDATION_FAILED`, `RECENT_SIGN_IN_REQUIRED`, `PASSKEY_INVALID`, `PASSKEY_ALREADY_REGISTERED`, `PASSKEY_LIMIT_REACHED`, `SIGN_IN_UNAVAILABLE`, `IDENTITY_UNAVAILABLE`, the access codes |
| BAR-95 | `POST /auth/passkeys/sign-in/options` | public | `{ ceremonyId, options }` | `RATE_LIMITED`, `SIGN_IN_UNAVAILABLE`, `IDENTITY_UNAVAILABLE` |
| BAR-95 | `POST /auth/passkeys/sign-in` | public | `SignedIn` | `VALIDATION_FAILED`, `PASSKEY_INVALID`, `SIGN_IN_UNAVAILABLE`, `IDENTITY_UNAVAILABLE` |
| BAR-95 | `GET /.well-known/apple-app-site-association`, `GET /.well-known/assetlinks.json` | public, outside `/api/v1` | the file, no envelope | none |

"The access codes" are those `ApiRouter::route` adds from the route's access (§3.7). BAR-17 gives `GET /me` and `POST /me/consent` the permissions `account:read` and `account:write`, in place of `Access::signed_in()`, which it removes: every access but `public()` names a permission, so each route marked signed in here, BAR-95's included, names one when its stage builds it (BAR-17 plan, R2).

### 3.12 The identity error codes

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
| `RATE_LIMITED` | 429 | A limit of §3.9; `Retry-After` says when to try again |
| `SIGN_IN_UNAVAILABLE` | 503 | Valkey cannot be reached, the email queue is full, or the key set has not loaded |
| `IDENTITY_UNAVAILABLE` | 503 | Postgres cannot be reached; any identity route can answer it (BAR-15 plan, R2) |
| `PERMISSION_DENIED` | 403 | The role does not grant the route's permission (BAR-17) |
| `PLAN_REQUIRED` | 403 | The plan does not allow the route's feature (BAR-17) |

`UNAUTHENTICATED` and `TOKEN_EXPIRED` are the kernel's (`crates/kernel/src/auth.rs:34-42`). The app acts on `error.code`, never on the status alone: it refreshes on `TOKEN_EXPIRED` and on nothing else, so a 401 of a public route, as `SESSION_ENDED`, never starts a refresh. A 401 carries `WWW-Authenticate: Bearer` (`crates/adapters/http/src/error.rs:284`).

### 3.13 The tables

All in the schema `barras`, written by migrations (ADR-0007). They replace the design's `email_challenges` (design §8), since the codes live in Valkey.

- BAR-15:
  - `roles`, with the row `trader`, which `users` refers to;
  - `users`: id, canonical email (unique), role, created at;
  - `user_identities`: provider (`email`, `apple` or `google`), the provider's subject, the user, the email the provider gave, created at; unique by provider and subject;
  - `sessions`: id, user, created at, last used at, revoked at and why;
  - `refresh_tokens`: the token's SHA-256, its session, created at, replaced at, and the token that replaced it;
  - `consent_versions` and `user_consents` (§3.1).
- BAR-17: `permissions` and `role_permissions`.
- BAR-95: `passkeys`.

Ended sessions are not pruned in this stage (section 11).

### 3.14 The order of the tickets (**Call**)

BAR-15, then BAR-17, then BAR-16, then BAR-95:

- BAR-15 is the base of the other three.
- BAR-17 comes next, so that stage 2's routes declare their permissions from the start.
- BAR-16 needs the owner's Apple Developer Program membership and the Google client ids.
- BAR-95 needs the domain (BAR-13) and its own spike.

BAR-15 builds `just new-module <name>`, which creates a module crate that passes `check-structure` and `check-arch`: its folder, `README.md`, `Cargo.toml`, `src/lib.rs`, `src/domain/errors.rs`, a port and a use case, each with its test, and its lines in the root `Cargo.toml`.

## 4. Changes by crate

| Crate | Ticket | Change |
| --- | --- | --- |
| `crates/kernel` | 15, 17 | `AppError::retry_after()` (15); `Permission` and what each role grants (17) |
| `crates/modules/identity` | 15, 16, 17, 95 | New. The domain (email, code, consent, session, refresh token), the ports and the use cases of each ticket; its `README.md` |
| `crates/adapters/postgres` | 15, 16, 17, 95 | The identity repositories and mappers; the migrations of §3.13 |
| `crates/adapters/redis` | 15, 16, 95 | The code's challenge, with its Lua script; the nonces, one command each and no script (BAR-16 plan R2); the passkeys' ceremonies, stored with `SET NX PX` and taken with `GETDEL`, one command each and no script (BAR-95 plan R1); `RateKey` for a digest |
| `crates/adapters/crypto` | 15, 16, 95 | New. Access tokens, random values, HMAC and SHA-256 (15); ID tokens (16); passkeys (95) |
| `crates/adapters/providers` | 15, 16 | The SMTP mailer and a user agent per binary (15); the key sets of Apple and Google (16) |
| `crates/adapters/http` | 15, 17, 95 | The Bearer extractor, `Access::signed_in()` and its 401 codes, `Retry-After` from `retry_after()`, the identity routes and DTOs (15); the guard of permissions and features, and its 403 codes (17); the door of the association files (95) |
| `apps/api` | 15, 16, 95 | The wiring, the real verifier in place of `RefuseEveryToken`, the email queue and its worker (15); the key sets' refresh (16); the association files (95) |
| `crates/testkit` | 15 | `MailpitContainer`, from the image of `compose.yaml` |
| `deny.toml` | 15, 95 | Bans on `jsonwebtoken`, `lettre` and the WebAuthn library; the licence exceptions the owner approves |
| `compose.yaml`, `justfile` | 15 | Mailpit; `just new-module` |
| `seeds/` | 15 | New. The demo user `demo@barras.test`, with the consent `draft-1` |
| `infra/staging` | 15, 16, 95 | The new variables and secrets of section 5 |

## 5. Configuration

Every variable is required, has no default in code, and is listed in `.env.example` with a value that works locally (ADR-0016). Each reaches `infra/staging` in its ticket's pull request, or the deploy's tasks stop at start.

| Variable | Ticket | Secret | What it holds |
| --- | --- | --- | --- |
| `API_ACCESS_TOKEN_KEYS` | 15 | yes | The signing keys of §3.4 |
| `API_HMAC_KEY` | 15 | yes | 32 bytes, in base64: the key of the codes' and addresses' HMACs |
| `API_SMTP_URL` | 15 | yes | The mail server of §3.3; locally Mailpit, `smtp://127.0.0.1:1027` (BAR-15 plan, R1) |
| `API_EMAIL_FROM` | 15 | no | The sender's address; locally `no-reply@barras.test` |
| `API_APPLE_AUDIENCES` | 16 | no | The app's identifiers that Apple's tokens name |
| `API_GOOGLE_AUDIENCES` | 16 | no | The client ids that Google's tokens name |
| `API_APPLE_KEYS_URL` | 16 | no | Where Apple publishes its key set, `https://appleid.apple.com/auth/keys` (BAR-16 plan, R3) |
| `API_GOOGLE_KEYS_URL` | 16 | no | Where Google publishes its key set, `https://www.googleapis.com/oauth2/v3/certs` (BAR-16 plan, R3) |
| `API_PASSKEY_RP_ID` | 95 | no | The relying party: the root domain |
| `API_PASSKEY_ORIGINS` | 95 | no | The origins the apps send |
| `API_APPLE_APP_IDS` | 95 | no | The team and bundle ids of Apple's association file |
| `API_ANDROID_APPS` | 95 | no | Each Android package with its certificate's SHA-256, for `assetlinks.json` |

- Every value follows the rule of `.env.example`: standard base64 uses `+`, `/` and `=`, which it allows.
- In staging, OpenTofu generates the signing key and the HMAC key into Secrets Manager. The owner sets the SMTP URL with Mailtrap's credentials when applying. The tasks' traffic out is open already (`infra/modules/network/main.tf:177-188`), so `barras-api` reaches the mail server and the key sets.

## 6. Tests

By layer (ADR-0017):

- **Domain.** The canonical address, the code's shape, the consent's versions, the session's lifetimes, the rotation and its grace.
- **Use cases, with fake ports.** Sign-up and sign-in by code, by Apple, by Google and by passkey; linking; the consent checks; refresh, reuse and grace; sign-out.
- **Mappers.** A round trip in both directions for each table.
- **`int_` tests:**
  - the repositories against a Postgres container;
  - the challenges and their scripts against a Valkey container: five concurrent wrong guesses, two concurrent right codes, expiry;
  - the mailer against Mailpit, over plaintext and STARTTLS with a `TestAuthority` certificate;
  - the catalog's tables against the code (BAR-17).
- **Contract tests** of the key sets of Apple and Google against `RecordedSource` (BAR-16).
- **`e2e_` tests**, with a fake mailer that `Dependencies` hands in:
  - the code flow from request to `GET /me`;
  - the same answer for an address with an account and one without;
  - `CONSENT_OUTDATED`;
  - 429 with `Retry-After`;
  - refresh, reuse and `SESSION_ENDED`;
  - 503 while Valkey is down, while refresh still works;
  - the guard's 401. No request to `barras-api` can reach its 403s, since its one role grants every permission and no route names a feature: `PLAN_REQUIRED` is proven through the HTTP adapter's app, on a fixture route, in `crates/adapters/http/src/tests/signed_in.rs`, and `PERMISSION_DENIED` in the kernel's decision, in `crates/kernel/src/access.rs` (BAR-17 plan, R4);
  - the gateway accepting a real token.
- **Process tests:** the binary refuses the keys of `.env.example` unless `APP_ENV` is `local`, and refuses a malformed key or SMTP URL by the variable's name.
- **Errors.** Every error is asserted by its `code`. `TestClient`'s guard holds every route to its documented codes (ADR-0028).

## 7. Done when

- **BAR-15:**
  - A person signs up and signs in with an email code, locally through Mailpit.
  - `infra/staging` carries the new variables and secrets, and `just infra-check` passes. Sending through Mailtrap is checked when staging comes up, at the end of BAR-12's part B.
  - The demo user signs in after `just db-reset`.
  - `GET /api/v1/me` answers the user.
  - The gateway accepts real tokens.
  - `just new-module` creates a module that passes the checks.
  - `just verify` is green.
- **BAR-17:** Every route declares its access, the guard holds it, and the catalog's tables match the code.
- **BAR-16:** Tests sign in with ID tokens signed by a test key set, served as the provider's; every check of §3.6 refuses its bad token; an existing address links; the contract tests pass against recorded key sets of Apple and Google. A real device signs in with BAR-18.
- **BAR-95:** Tests register a passkey and sign in with it through a test authenticator, and recover with the email code; both association files answer from configuration. A real iPhone and a real Android phone do it with BAR-18, once BAR-13's domain serves the files.
- **Each ticket:**
  - its ADR is written;
  - `openapi.json`, `docs/schema/barras-schema.md`, the glossary, the identity module's `README.md` and `CLAUDE.md` are current;
  - its card moves.

## 8. Decisions to record

- **ADR-0039, Identity: the consent, the email code, the tokens, the sessions and the access** (BAR-15). It records the stage's decisions but the email adapter and the passkeys, BAR-16's and BAR-17's included, so that those tickets follow it: §3.1, §3.2, §3.4 to §3.7 and §3.9 to §3.14. It also records the Spanish text of the email and the consent.
- **ADR-0040, Email over SMTP, and the providers adapter in `barras-api`** (BAR-15): §3.3, and the fetch of the key sets of §3.6. ADR-0012 and ADR-0035 keep their Decisions; each gets a line that points here, as ADR-0030 and ADR-0032 point to ADR-0036.
- **ADR-0041, Passkeys** (BAR-95): §3.8, the library and its licence exceptions, as its spike leaves them.
- `deny.toml`: the bans and the exceptions the owner approves, each with its reason.
- `CLAUDE.md`: the identity rules, the variables, the new adapter, `just new-module`, Mailpit.
- In this pull request:
  - `docs/schema/barras-schema.md` drops `email_challenges` and adds the tables of §3.13;
  - `docs/glossary.md` adds session, refresh token, ID token, nonce and account linking.

## 9. Questions for the owner

The owner answered on 2026-12-13: each recommendation below is accepted.

1. **The consent before every way in that can create an account.** The app shows the consent before the email code, Apple and Google, sign-in included, once per device and version (§3.1). Recommended: yes. It is what ADR-0038 asks, and it never tells whether an address has an account.
2. **The lifetimes of a session.** Recommended: it ends after 30 days without use, as your list says, and in any case 90 days after it started. A passkey makes signing in again one tap; the other choices for the second are 180 days, or none.
3. **The MPL-2.0 exception for crypto-glue**, the fifth crate of webauthn-rs, from another repository of the same author (§3.8). Recommended: yes, for the five crates alone, recorded in ADR-0041.
4. **0BSD for quoted_printable alone**, which lettre's message builder brings. 0BSD is more permissive than MIT. Recommended: yes, so that the message's headers and encoding come from a library. The other choice, writing each message by hand and sending it with lettre's `send_raw`, also worked in the spike, with no exception and five crates fewer.
5. **Spanish text in this repository**: the email's and the consent's, the only texts the backend shows a person. Recommended: yes, as an exception that ADR-0039 records to the rule that everything here is in English (ADR-0018).
6. **The domain of the passkeys.** The relying party is the root domain, and the API lives on a subdomain. Recommended: `barras-api` serves the two association files, and the root domain routes `/.well-known/` to it, or proxies it there; a website, if one comes, proxies that path. Never a redirect: Apple fetches the files with no redirect, and Android's verifier refuses a 301 or a 302 (BAR-95 plan R9). This can wait for BAR-95, as long as BAR-13 keeps it in mind.

## 10. Left to the plan

- Each use case's input and output, and the ports' exact signatures.
- The JSON shapes of WebAuthn's options and answers, and how the DTOs carry them.
- The form of the nonce each provider's SDK takes.
- The Lua scripts; the queue's size; the email's wording.
- The exact claims' types, and the token's constant issuer and audience.
- How OpenTofu generates the keys, and the providers its lock file gains.
- How the mailer's STARTTLS test hands the test authority's root to the client.
- The message's own `Message-ID` and the `EHLO` name, which lettre leaves to the caller without its `hostname` feature; the leeway of each token check, 60 seconds by default.
- Whether `ring` is banned to its present parents and the crypto adapter.

## 11. Risks

- **A stranger can delay someone's email code.** Requests replace the code, and the address allows 10 a day, so someone who knows an address can spend its day. Five wrong guesses spend a live code too, and ten in a day stop the address's verifies until the next day, a UTC day, which starts at 19:00 in Bogotá (§3.2). The person still signs in with a passkey, Apple or Google. The limit by client address slows one sender, and every guess that counts needs a live code, which someone asked for and the person was emailed.
- **The answer to a wrong guess tells whether a code is live.** `CODE_INVALID` says the address has one, `CODE_EXPIRED` that it has none, so a stranger learns that someone asked for a code in the last 10 minutes. Nothing tells whether an account exists.
- **Many phones behind one carrier's address** share the limits by address. The limits are generous for that reason; the logs will say whether they bite.
- **Valkey becomes part of signing in** (§3.10). A signed-in user does not notice it.
- **A code queued in memory is lost** when the process ends; the person asks again.
- **Linking trusts the provider's verified email.** A provider that verified an address wrongly would link the wrong person.
- **The domain must be kept** for as long as its passkeys are in use (ADR-0038).
- **The consent's text `draft-1` must not reach production**: L-01's text replaces it before launch.
- **Sessions grow**: ended ones are kept until a ticket prunes them.

## Sources

- [ADR-0038](../adr/0038-sign-in-without-passwords.md), [ADR-0010](../adr/0010-authorisation-and-entitlements.md), [ADR-0012](../adr/0012-outside-systems-are-ports.md), [ADR-0035](../adr/0035-the-ingest-foundation.md).
- Ley 1581 de 2012, arts. 3 and 9; Decreto 1377 de 2013, arts. 7 and 8.
- RFC 9068, the JWT profile of access tokens; RFC 8037, EdDSA in JOSE.
- Amazon SES, "Connecting to an Amazon SES SMTP endpoint": <https://docs.aws.amazon.com/ses/latest/dg/smtp-connect.html>.
- Mailtrap, "Fake SMTP server": <https://mailtrap.io/fake-smtp-server.md>.
- The dependency probe of 2026-12-13, in a throwaway project on Rust 1.100.0: webauthn-rs 0.6.3, webauthn_rp 0.3.0, passkey-auth 0.3.2, jsonwebtoken 12.0.0 and 9.3.1, lettre 0.11.26, with cargo-deny 0.20.2.
- The spike of 2026-12-13, in throwaway projects on Rust 1.100.0: lettre 0.11.26 sent to Mailpit 1.35.0 with and without its `builder` feature, and the message was read back through Mailpit's API, accents intact; jsonwebtoken 12.0.0 with `rust_crypto` verified RS256 from `n` and `e`.
