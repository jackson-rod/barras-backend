# identity

The module `barras-identity`: who a person is to Barras. The consent to the processing of their
personal data, the email code or the Apple or Google ID token that signs them up or in, their
sessions and refresh tokens, and the access tokens that carry their role and plan (ADR-0038,
ADR-0039; BAR-16). A signed-in person registers up to 5 passkeys, each within 10 minutes of a
sign-in, and signs in with any of them, a ceremony of 5 minutes each time (BAR-95). They see their
sessions and their passkeys, close a session and remove a passkey (ADR-0047), and see the consents
they gave (BAR-97 spec §3.8).

## Routes

The HTTP adapter serves them, in `crates/adapters/http/src/identity/`, as the BAR-14 spec §3.11,
the BAR-16 plan (R4), the BAR-95 plan (R3, R5) and the BAR-97 spec §3.19 list them; `openapi.json`
holds their bodies and answers. Each handler calls one use case. A
signed-in route names a permission of the kernel's catalog, its `x-permission`, and sits behind
the bearer guard, which answers before the handler runs: 401 `UNAUTHENTICATED` or
`TOKEN_EXPIRED` unless the token is accepted, then 403 `PERMISSION_DENIED` unless the token's role
grants the permission. Its use case takes the user of the accepted token. No route here needs a
plan feature.

| Route | Access | Use case | Error codes |
| --- | --- | --- | --- |
| `GET /api/v1/consent` | public | `GetConsent` | `IDENTITY_UNAVAILABLE` |
| `POST /api/v1/auth/email/code` | public | `RequestEmailCode` | `CONSENT_OUTDATED`, `IDENTITY_UNAVAILABLE`, `RATE_LIMITED`, `SIGN_IN_UNAVAILABLE`, `VALIDATION_FAILED` |
| `POST /api/v1/auth/email/verify` | public | `VerifyEmailCode` | `CODE_EXPIRED`, `CODE_INVALID`, `CONSENT_OUTDATED`, `IDENTITY_UNAVAILABLE`, `RATE_LIMITED`, `SIGN_IN_UNAVAILABLE`, `VALIDATION_FAILED` |
| `POST /api/v1/auth/nonce` | public | `IssueNonce` | `IDENTITY_UNAVAILABLE`, `RATE_LIMITED`, `SIGN_IN_UNAVAILABLE` |
| `POST /api/v1/auth/apple` | public | `SignInWithProvider` | `CONSENT_OUTDATED`, `EMAIL_NOT_VERIFIED`, `IDENTITY_UNAVAILABLE`, `ID_TOKEN_INVALID`, `RATE_LIMITED`, `SIGN_IN_UNAVAILABLE`, `VALIDATION_FAILED` |
| `POST /api/v1/auth/google` | public | `SignInWithProvider` | `CONSENT_OUTDATED`, `EMAIL_NOT_VERIFIED`, `IDENTITY_UNAVAILABLE`, `ID_TOKEN_INVALID`, `RATE_LIMITED`, `SIGN_IN_UNAVAILABLE`, `VALIDATION_FAILED` |
| `POST /api/v1/auth/refresh` | public | `RefreshSession` | `IDENTITY_UNAVAILABLE`, `SESSION_ENDED`, `VALIDATION_FAILED` |
| `POST /api/v1/auth/sign-out` | public | `SignOut` | `IDENTITY_UNAVAILABLE`, `VALIDATION_FAILED` |
| `GET /api/v1/me` | `account:read` | `GetMe` | `IDENTITY_UNAVAILABLE`, `PERMISSION_DENIED`, `SESSION_ENDED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED` |
| `POST /api/v1/me/consent` | `account:write` | `AcceptConsent` | `CONSENT_OUTDATED`, `IDENTITY_UNAVAILABLE`, `PERMISSION_DENIED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED`, `VALIDATION_FAILED` |
| `GET /api/v1/me/consents` | `account:read` | `ListConsents` | `IDENTITY_UNAVAILABLE`, `PERMISSION_DENIED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED` |
| `GET /api/v1/me/sessions` | `account:read` | `ListSessions` | `IDENTITY_UNAVAILABLE`, `PERMISSION_DENIED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED` |
| `DELETE /api/v1/me/sessions/{sessionId}` | `account:write` | `CloseSession` | `IDENTITY_UNAVAILABLE`, `PERMISSION_DENIED`, `SESSION_ENDED`, `SESSION_NOT_FOUND`, `TOKEN_EXPIRED`, `UNAUTHENTICATED` |
| `POST /api/v1/me/sessions/end-others` | `account:write` | `CloseOtherSessions` | `IDENTITY_UNAVAILABLE`, `PERMISSION_DENIED`, `SESSION_ENDED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED` |
| `GET /api/v1/me/passkeys` | `account:read` | `ListPasskeys` | `IDENTITY_UNAVAILABLE`, `PERMISSION_DENIED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED` |
| `DELETE /api/v1/me/passkeys/{passkeyId}` | `account:write` | `RemovePasskey` | `IDENTITY_UNAVAILABLE`, `PASSKEY_NOT_FOUND`, `PERMISSION_DENIED`, `RECENT_SIGN_IN_REQUIRED`, `SESSION_ENDED`, `TOKEN_EXPIRED`, `UNAUTHENTICATED` |
| `POST /api/v1/auth/passkeys/registration/options` | `account:write` | `StartPasskeyRegistration` | `IDENTITY_UNAVAILABLE`, `PASSKEY_LIMIT_REACHED`, `PERMISSION_DENIED`, `RATE_LIMITED`, `RECENT_SIGN_IN_REQUIRED`, `SIGN_IN_UNAVAILABLE`, `TOKEN_EXPIRED`, `UNAUTHENTICATED` |
| `POST /api/v1/auth/passkeys/registration` | `account:write` | `RegisterPasskey` | `IDENTITY_UNAVAILABLE`, `PASSKEY_ALREADY_REGISTERED`, `PASSKEY_INVALID`, `PASSKEY_LIMIT_REACHED`, `PERMISSION_DENIED`, `RECENT_SIGN_IN_REQUIRED`, `SESSION_ENDED`, `SIGN_IN_UNAVAILABLE`, `TOKEN_EXPIRED`, `UNAUTHENTICATED`, `VALIDATION_FAILED` |
| `POST /api/v1/auth/passkeys/sign-in/options` | public | `StartPasskeySignIn` | `IDENTITY_UNAVAILABLE`, `RATE_LIMITED`, `SIGN_IN_UNAVAILABLE` |
| `POST /api/v1/auth/passkeys/sign-in` | public | `SignInWithPasskey` | `IDENTITY_UNAVAILABLE`, `PASSKEY_INVALID`, `SIGN_IN_UNAVAILABLE`, `VALIDATION_FAILED` |

A ceremony's start answers `{ ceremonyId, options }`, its options the `publicKey` member of
WebAuthn's, as an object. Its answer comes back as the platform's JSON, every binary value in
base64url without padding; the HTTP adapter decodes each into identity's types before the use
case runs, so a body that breaks a rule is `VALIDATION_FAILED` and spends no ceremony, and a
member it does not read is accepted (BAR-95 plan R5). Registration's two routes and the one that
removes a passkey document their own 403, which names `RECENT_SIGN_IN_REQUIRED` and the guard's
`PERMISSION_DENIED`.

The body of every sign-in, by email code, Apple, Google or passkey, and the one that ends a passkey's
registration take `deviceName`, the phone's model, 1 to 64 characters once trimmed: `null` or leaving
it out gives the session or the passkey no name, and a name that breaks the rule is a field of
`VALIDATION_FAILED` (BAR-97 spec §3.5, §3.6).

The two routes that close sessions, the one that ends a passkey's registration and the one that
removes a passkey check that the session of the access token is still live, which the guard does
not: one that has ended answers 401 `SESSION_ENDED`, so they document their own 401, which names it
and the guard's two codes. The lists of sessions, passkeys and consents do not check it, so the
access token of a closed session still reads them until it expires, within 15 minutes (ADR-0047).

An access token may outlive its account by up to 15 minutes. `GET /api/v1/me` and those four
writes then answer 401 `SESSION_ENDED`, which sends the app to sign in again. Refreshing, accepting
a consent and saving the name answer such a person as an outage, and the lists answer them an empty
one (BAR-97 spec §3.20; BAR-28 plan R4).

`barras-api` wires the ports in `apps/api/src/identity.rs`: Postgres, Valkey, the crypto adapter,
its `IdTokens` among them, which `apps/api/src/key_sets.rs` loads with Apple's and Google's key
sets, and its `Passkeys`, on the relying party of the configuration, the email queue of
`apps/api/src/mail_queue.rs`, which one worker drains through the mail server, and the trail of the
deletions, which `apps/api/src/deletion_trail.rs` writes to the logs.

## Use cases

- `AcceptConsent`: records the user's acceptance of the current version alone; an older one is
  `ConsentOutdated`, so that the app shows the text it does not have.
- `CloseOtherSessions`: closes every live session of the person but the one that asks, those the list
  leaves out included, and answers how many. An asker whose session has ended is `SessionEnded`
  (BAR-97 spec §3.6).
- `CloseSession`: closes one live session of the person, the one that asks included. An asker whose
  session has ended is `SessionEnded`, whatever it names; then an id that is not a live session of
  theirs is `SessionNotFound`, which says nothing of whether another person holds it.
- `GetConsent`: the version published last.
- `GetMe`: the account an access token names, in one query, `consentCurrent` included, with
  `name` and `phone`, each `null` until given (BAR-96 spec §3.4). A person who is gone is
  `SessionEnded`; a row without an accepted consent is damaged, so an outage (BAR-28 plan R4).
- `IssueNonce`: after the client's limit, draws a nonce and keeps its digest for 10 minutes, for
  a sign-in with Apple or Google to spend once, and answers the nonce with its expiry.
- `ListConsents`: the versions of the consent the person accepted, the last accepted first, each with
  the text of its own version and whether it is the one a person must accept today, as
  `consentCurrent` of `GetMe` reads it. No route withdraws a consent (BAR-97 spec §3.8).
- `ListPasskeys`: the person's passkeys, the oldest first, each with its device's name, its creation
  and its last use, none until a sign-in with it.
- `ListSessions`: the person's live sessions, the last used first, at most 50, each with its
  device's name, its start, its last use and whether it is the one that asks.
- `RefreshSession`: rotates the refresh token as `rotation::decide` says, and answers a new access
  token with the account read in the rotation's own step. The token carries the session's start,
  never the refresh's time, so a refresh makes no sign-in recent. Any end of the session is
  `SessionEnded`, which says nothing of why. A token replaced before, whose presentation ended the
  session, is reported to `SecurityEvents` by the session's id, once (ADR-0046).
- `RegisterPasskey`: finishes a registration. A sign-in older than 10 minutes is
  `RecentSignInRequired` before any port. It holds its email's place in the queue next, so a full
  queue spends nothing. Then the ceremony is spent whatever follows, so an answer is checked once:
  none, a sign-in's or another user's is `PasskeyInvalid`. A credential held already, by anyone, is
  `PasskeyAlreadyRegistered` before the library reads the answer; one the library refuses is
  `PasskeyInvalid`. The store holds the passkey, with its device's name, in one step that first
  refuses a session that has ended, `SessionEnded`, then a sixth passkey and again a credential
  held already, which another registration can reach meanwhile. Once the passkey is stored, an email
  to the person says when it was added and how to remove it, never its device's name (BAR-95 plan
  R2, R4; BAR-97 spec §3.5; BAR-28 plan R1, R2).
- `RemovePasskey`: deletes one passkey of the person. A sign-in older than 10 minutes is
  `RecentSignInRequired` before any port; then a session that has ended is `SessionEnded`, whatever
  it names, and an id that is not a passkey of theirs is `PasskeyNotFound`, which says nothing of
  whether another person holds it. The only passkey may go, and no session ends with it. The trail
  is told once the store has deleted it, never when the store failed (BAR-97 spec §3.5, §3.11;
  BAR-28 plan R1).
- `RequestEmailCode`: stores a new code for the address, which replaces any before it, and queues
  its email. It holds the email's place in the queue first, so a full queue spends nothing: the code
  before still works, and the request is not counted. It never reads the accounts, so its answer
  says nothing of whether the address has one.
- `SetAccountDetails`: keeps the name a person gives in onboarding's first step and, if they give
  one, their phone number, in one step; a call without the phone number clears the one kept, and a
  user without an account is `Unavailable` (BAR-96 spec §3.4).
- `SignInWithPasskey`: finishes a sign-in. It draws the refresh token first, so a failure to draw
  spends no ceremony; then spends the ceremony, which must be a sign-in's. A credential no one
  holds, a user handle that is not its holder's, or an answer the library refuses against the
  stored record is `PasskeyInvalid` and starts no session. So is one refused for its counter alone,
  which is reported to `SecurityEvents` by the passkey's id (ADR-0046). One step stores the record
  the library changed, if any, and starts the session; it records no consent, so it answers
  `newUser` false and `consentCurrent` as the account stands (BAR-95 plan R2, R6).
- `SignInWithProvider`: signs a person up or in with an Apple or Google ID token and the nonce
  `IssueNonce` drew, under the same limit on the client and the current consent as an email code.
  The token's subject finds its user; an unknown subject links the user who holds the address
  the provider vouches for, or creates one, as `linking::decide` says, and without such an address
  is `EmailNotVerified`. The provider must call the address verified: Apple's word is taken, and
  Google's only for a `gmail.com` address or on a token that names a Workspace domain (`hd`), since
  any other address may have changed hands since Google verified it (BAR-16 plan R5, Q1). Every check
  that can fail comes before the nonce is spent, so an outage, a key set not loaded yet or a
  refused token spends none; the sign-in's write comes after it, so `EmailNotVerified` or Postgres
  failing there spends the nonce, and the app asks for a new one.
- `SignOut`: revokes the session of the token given; an unknown token is no error.
- `StartPasskeyRegistration`: the options of a new passkey. A sign-in older than 10 minutes is
  `RecentSignInRequired` before any port; then the client's limit, and a user who holds 5 passkeys
  is `PasskeyLimitReached`. The library names the user by their email and excludes the passkeys
  they hold, and the ceremony, bound to the user, is kept for 5 minutes.
- `StartPasskeySignIn`: the options of a sign-in, after the client's limit; they name no user,
  whom the passkey that answers names. The ceremony is kept for 5 minutes.
- `VerifyEmailCode`: spends one attempt of the address's code. A right code creates the account on
  the first sign-in, starts a session and answers its tokens. Every read that can fail comes
  before the attempt, so an outage spends none. The sign-in's write comes after it: Postgres
  failing there spends the right code, and the person asks for a new one. Past its 10 wrong
  guesses of the day, a UTC day, which ends at 19:00 in Bogotá, an address's verify answers
  `RATE_LIMITED`: it spends no attempt and counts no wrong guess.

## Ports

| Port | Methods | What it is | Implemented by |
| --- | --- | --- | --- |
| `AccessTokenIssuer` | `issue` | Signs an access token for 15 minutes, carrying the time its session started | the crypto adapter |
| `AccountStore` | `sign_up_or_in`, `sign_in_with_provider`, `me`, `set_details`, `accept`, `consents` | The accounts and the identities they sign in with; `sign_up_or_in` creates the account when none exists and starts its session, in one step; `sign_in_with_provider` finds, links or creates the user of a provider's identity as `linking::decide` says and starts its session, in one step; `set_details` sets the name and the phone number together, in one statement; `consents` lists the versions a person accepted, in one query from the primary, which marks the current one as `me` does, through the same SQL (BAR-28 plan S4, S11); `me` answers a user who is gone `SessionEnded`, by a second query that only a read that found no account pays, while `set_details` and `accept` answer a missing account as `Unavailable` (BAR-28 plan R4) | the Postgres adapter, `AccountRepository` |
| `CeremonyStore` | `store`, `take` | A passkey's ceremonies, its kind and the library's state, kept by their ids for 5 minutes (`CEREMONY_LIFETIME`); `store` refuses an id held already and keeps it as it was; `take` spends one once, and one that answers too late leaves it spent. Down, `SignInUnavailable` (BAR-95 plan R1) | the Valkey adapter, `ValkeyCeremonies` |
| `CodeChallenges` | `store`, `attempt` | The email codes, one per address, kept by digests; `attempt` counts before it compares, and the right code deletes the challenge; the same step counts an address's wrong guesses of the day, and past 10 answers `Locked` | the Valkey adapter, `ValkeyCodeChallenges` |
| `ConsentCatalog` | `current` | The published versions of the consent | the Postgres adapter, `ConsentRepository` |
| `DeletionTrail` | `record` | What a person deleted, by its ids alone, told after the deletion; it has no answer, so it fails no request | `barras-api`'s `LoggedDeletions`, one `info` line each |
| `Digester` | `address`, `code`, `token`, `nonce` | The digests of addresses, codes, refresh tokens and nonces; none can fail, so each answers a plain value | the crypto adapter |
| `IdTokenVerifier` | `verify` | Checks an Apple or Google ID token against its provider's keys held in memory, its `nonce` claim included, and answers the `ProviderIdentity` it vouches for; before its provider's set has loaded, `SignInUnavailable` | the crypto adapter, `IdTokens` |
| `IdentityMailer` | `reserve`, then `QueuePlace::fill` | Holds a place in the email queue before anything is spent or stored, then queues an `IdentityEmail` in it, which cannot fail; a full queue is `SignInUnavailable` and spends nothing | `barras-api`'s queue, `QueuedMailer` |
| `NonceStore` | `store`, `consume` | The nonces handed out, kept by digests for their lifetime; `store` refuses a digest held already and keeps it as it was; `consume` spends one once. A `consume` that reaches Valkey but has no answer within its second is `SignInUnavailable`, and may have spent the nonce: the app asks for a new one | the Valkey adapter, `ValkeyNonces`: `SET NX PX` at `barras:auth:nonce:{hex digest}` to store, `DEL` to consume, no script |
| `PasskeyStore` | `registration_context`, `find`, `held`, `register`, `remove`, `sign_in` | The passkeys, by their credential ids, which no two share. `held` lists a person's, the oldest first, then by id, from the primary. `register` is one step that first checks the session that asks, `SessionEnded` when it is not a live one of the person's, then refuses a sixth passkey as `passkey::check_limit` decides, `PasskeyLimitReached`, and a credential id held already, `PasskeyAlreadyRegistered`; it answers the person's address too; `remove` is one step that checks that session the same way, then deletes the passkey only when it is the person's, `PasskeyNotFound` otherwise; `sign_in` is one step that replaces the record when the library changed it, starts a session and reads the account, recording no consent, and refuses `PasskeyInvalid` unless the passkey is still held as it was read, for its user and with its record, so that two sign-ins at once never move its counter back (BAR-95 plan R2, R6; ADR-0047) | the Postgres adapter, `PasskeyRepository` |
| `PasskeyVerifier` | `start_registration`, `finish_registration`, `start_sign_in`, `finish_sign_in` | The passkey library, synchronous: it makes the options and the state, and checks an answer against them; an answer that fails is `PasskeyInvalid`, but `finish_sign_in` answers apart one that only the counter refuses; a state or a record it cannot read is `Unavailable` | the crypto adapter, `Passkeys` |
| `SecretSource` | `code`, `refresh_token`, `nonce`, `ceremony` | The operating system's random source | the crypto adapter |
| `SecurityEvents` | `report` | A refusal that can mean a stolen credential, by its code and one id, the session's or the passkey's; it has no answer, so it fails no request (ADR-0046) | `barras-api`'s `LoggedSecurityEvents`, one `warn` line and one count each |
| `SessionStore` | `rotate`, `end`, `live`, `close`, `close_others` | The sessions and their chains of refresh tokens; `rotate` is one step that answers the session, its start and its account, or that the token is refused, or that it was used again, with the session that this ended; `live` lists a person's live sessions, at most 50; `close` and `close_others` are each one step that first checks the session that asks, `SessionEnded` when it is not a live one of the person's, then closes one, `SessionNotFound` when it is not live, or every other (ADR-0047) | the Postgres adapter, `SessionRepository` |
| `SignInLimits` | `code_request`, `verify`, `sign_in` | The limits of the BAR-14 spec §3.9; past one, `RateLimited`. `sign_in` is the rate limiter's scope `sign_in_peer`, 60 a minute from one client, which the nonce, Apple, Google and the options of both passkey ceremonies share | the Valkey adapter, `ValkeySignInLimits` |

The kernel's `AccessTokenVerifier`, which the crypto adapter implements too, checks the access
tokens this module issues.

## Errors

`IdentityError`, in `src/domain/errors.rs`: `CONSENT_OUTDATED`, `CODE_INVALID`, `CODE_EXPIRED`,
`SESSION_ENDED`, `SESSION_NOT_FOUND`, `ID_TOKEN_INVALID`, `EMAIL_NOT_VERIFIED`,
`RECENT_SIGN_IN_REQUIRED`, `PASSKEY_INVALID`, `PASSKEY_ALREADY_REGISTERED`,
`PASSKEY_LIMIT_REACHED`, `PASSKEY_NOT_FOUND`, `RATE_LIMITED`, `SIGN_IN_UNAVAILABLE` and `IDENTITY_UNAVAILABLE`. A domain type's constructor returns its own error, with no code:
`EmailAddressError`, `DeviceNameError`, `NotACode`, `NotAConsentVersion`, `NotARefreshToken`,
`NotANonce`, `NotAnIdToken`, `NotACeremonyId`, `NotAPasskeyState`, `NotACredentialId`,
`NotAPasskeyRecord` and `NotPasskeyOptions` (ADR-0039). `PASSKEY_INVALID` is one answer for every answer that fails, so
that it tells no attacker which check did. `ID_TOKEN_INVALID` answers 401 with `WWW-Authenticate: Bearer`, and
says nothing of what the token lacked; `EMAIL_NOT_VERIFIED` answers 403 (BAR-16 plan R4).

## Tables

It owns `roles`, `users`, `user_identities`, `sessions`, `refresh_tokens`, `consent_versions`
and `user_consents`, which `migrations/20261213141202_create_identity.sql` creates, with the role
`trader`; `migrations/20261213141203_publish_consent_draft_1.sql` publishes the consent
`draft-1`. It also owns `permissions` and `role_permissions`, which
`migrations/20261214033758_create_permissions.sql` adds: the record of the kernel's `Permission`
and `Role::permissions`, which no request reads, and to which
`migrations/20261216221029_grant_settings_permissions.sql` adds `settings:read` and
`settings:write`, granted to `trader`; and `passkeys`, which
`migrations/20261216041150_create_passkeys.sql` adds. `users` gains `name` and `phone`, both
nullable, from `migrations/20261216221810_add_name_and_phone_to_users.sql`. `sessions` and
`passkeys` gain `device_name`, nullable, from
`migrations/20261220174141_add_device_name_to_sessions_and_passkeys.sql`: what the app calls the
phone, which a sign-in writes in its session and a registration in its passkey, and no refresh
changes.
`migrations/20261220180535_let_a_session_be_closed.sql` lets `revoked_reason` of `sessions` hold
`closed`, for a session that another, or itself, closed, and `account_deletion`. Identity reads no other
module's table. Locally, `seeds/20261213144851_demo_user.sql` adds the demo user
`demo@barras.test`, a trader named `Demo`, with the phone number `+12025550143`, who accepted
`draft-1` and signs in with an email code (BAR-19 plan S14).
