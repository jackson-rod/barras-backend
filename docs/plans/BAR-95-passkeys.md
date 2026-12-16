# BAR-95: passkeys, implementation plan

Date: 2026-12-15. Spec: [BAR-14 spec](../specs/BAR-14-sign-up-and-sign-in.md), approved.

The spec says what BAR-95 builds:
- §3.8 (`:150-160`);
- the four passkey routes and the two association files of §3.11 (`:200-204`);
- `PASSKEY_INVALID` and `PASSKEY_ALREADY_REGISTERED` of §3.12 (`:218-219`);
- the table `passkeys` of §3.13 (`:240`), and the scope `sign_in_peer`, which the two options routes share (`:172`);
- the crypto adapter's part (`:115`, `:117`) and the Valkey row of §4 (`:262`);
- `API_PASSKEY_RP_ID`, `API_PASSKEY_ORIGINS`, `API_APPLE_APP_IDS` and `API_ANDROID_APPS` of §5 (`:287-290`);
- the use cases on fake ports of §6 (`:300`) and the BAR-95 line of §7 (`:332`);
- passkey sign-in, which carries no consent (`:66`);
- the open points of §9 and §10 (`:355`, `:358`, `:363`) and the risk of §11 (`:380`).

ADR-0038 sets the passkeys and their domain. ADR-0039 records identity's codes, its scopes and the crypto adapter (`docs/adr/0039-identity-consent-codes-tokens-sessions-and-access.md:63-64`, `:106`, `:121-122`). This plan says how: the files, the types, the order, the tests. "Refinements of the spec" says where the code, the library or the platforms made a statement of the spec wrong or incomplete.

BAR-95 adds one migration, the table `barras.passkeys`. It adds no permission: the two registration routes take `account:write`, which `Role::permissions` grants already.

## How the work runs

- **One pull request**, `feat/BAR-95-passkeys`, from `develop` at the merge of BAR-16 (`269f088`). It is green alone under `just verify` and `just test-int`.
- **The spike is done**, in a scratch folder outside the repository, and nothing of it is committed. So is the check of the tree, on a `git archive` copy. Their results are in "Settled points".
- **One task at a time, test first.** Each task's tests are written and seen to fail before its code (`ub-mode`). Errors are asserted by `code`, never by message (ADR-0017).
- **Every commit compiles and passes the hooks:** `cargo check --workspace --all-targets` passes after it, and so does `just lint`, which fails on a workspace dependency that no member takes and on a dependency that no code uses. So a dependency enters in the task whose code uses it, and a port gains a method only in a task that gives every implementor that method.
- **Docs move with the code.** The pull request fixes every line that it makes false in `CLAUDE.md`, the glossary, the schema, identity's `README.md`, ADR-0039 and the BAR-14 spec. Each task names its lines. ADR-0038, `Accepted`, stays as written: production's relying party is the root domain it names (`:23`), and staging's own host (Q3) is recorded in ADR-0041.
- **One new ADR**, ADR-0041, `Status: Proposed`, with its row in the index: the library, its pinned version, its licence exception and what it may store (Task 4).
- **The card** went to `EN PROCESO` when this plan started, and goes to `EN PRUEBA` when the branch is pushed (ADR-0025).

## Decisions

Question 3 of the spec (`:355`) is answered: the MPL-2.0 exception, for the five crates alone, recorded in ADR-0041. The answer held it to a clean tree, and the tree is clean (S2). The plan raised three more, now answered.

**Q1. Each user holds at most 5 passkeys.** The spec set no cap.
- Every registration adds a row, and every later registration's options list each of the user's credentials, so that the phone refuses to make a second passkey on the same authenticator (`excludeCredentials`). Without a cap, a user, or a stolen token, could add rows without end, 60 options a minute.
- A person rarely holds more than a few: one per phone, or one synced through iCloud Keychain or Google Password Manager.
- The options and the registration answer 409 `PASSKEY_LIMIT_REACHED` at 5: a new code, added to the spec's §3.11 and §3.12 and to ADR-0039's table, still `Proposed`. Until the Perfil stage brings removal, a person who holds 5 adds no other.

**Q2. Registering a passkey needs a recent sign-in.** Otherwise whoever steals an access token, within its 15 minutes, registers a passkey of their own and signs in with it for as long as it exists: a session can be revoked, and until the Perfil stage a passkey cannot (`:48`). So registration's two routes answer 403 `RECENT_SIGN_IN_REQUIRED` unless the token's session started at most 10 minutes ago (Task 1).
- The time is the session's start, carried in the access token as `auth_time` and kept by every refresh, never the refresh's own time: a stolen refresh token yields tokens whose sign-in stays old, and only a sign-in, by an email code, Apple, Google or a passkey, makes a new one.
- The app's flows meet it as they are: the passkey is offered right after a sign-up or a sign-in, and a recovery is an email code's sign-in. From Perfil, the app signs the person in again first.
- It narrows the gap and does not close it: a token stolen within its session's first 10 minutes still registers. So the list, the removal and the email "a passkey was added" stay with the Perfil stage, before launch.
- The two other answers were weaker: deferring everything leaves the gap open, and the email alone warns of a passkey that the person cannot remove.

**Q3. Staging's relying party is its own API host.** The spec says BAR-95 needs BAR-13's domain (`:251`), which does not exist yet; the four variables are required, and the merge deploys to staging.
- `API_PASSKEY_RP_ID` is `var.api_host` and `API_PASSKEY_ORIGINS` is `https://<host>`, written in `infra/staging/main.tf` from that variable; the host serves the two files itself, with no redirect. Two new required variables, `TF_VAR_apple_app_ids` and `TF_VAR_android_apps`, which the owner sets, with placeholders until the apps exist.
- A passkey is bound to its relying party, so staging's never work on production, nor production's on staging. Production's relying party is the root domain, which BAR-13 chooses.

## Refinements of the spec

**R1. The ceremony in Valkey: one command each, no Lua script (§4 `:262`).** The spec's row gives the ceremony a Lua script, as the email code has. It needs none, as the nonce needs none (BAR-16 plan R2).
- The key is `barras:auth:ceremony:{ceremony id}`. A ceremony id is 43 base64url characters, 32 random bytes drawn by `SecretSource::ceremony()`.
- The id is not digested, as a nonce is. Someone who can read Valkey and learns an id can spend that ceremony. They cannot finish it: finishing needs the authenticator's private key.
- `store` is `SET key value NX PX 300000`. A key already held is refused, as `SIGN_IN_UNAVAILABLE`, as a nonce held already is (`crates/adapters/redis/src/identity/nonces.rs:61`): 32 random bytes never repeat.
- `take` is `GETDEL`, which answers the value and deletes it in one step. So two finishes with one ceremony cannot both have it.
- A `GETDEL` that lands but has no answer within its second answers `SIGN_IN_UNAVAILABLE` and leaves the ceremony spent. The app asks for new options.
- The value is the JSON of identity's ceremony: its kind, `registration` or `sign_in`; the user, for a registration; and the library's state, a string that only the crypto adapter reads.

**R2. What spends a ceremony, and the order of each finish (§3.8 `:155`).** Any finish whose body is valid and whose ceremony exists spends it, success or failure, as the spec says.
- ADR-0039's rule reads what can fail before the step that spends a code. A ceremony is not a code: asking for another costs one request, not an email. And the finish routes have no limit of their own (`:172`). So each finish takes the ceremony first, and every Postgres read follows the take. The reads are then bounded by the options routes' limit, 60 a minute from one client.
- Registration's finish:
  1. the body's shape, else `VALIDATION_FAILED`, which spends nothing;
  2. the ceremony taken: none, `PASSKEY_INVALID`; Valkey unreachable, `SIGN_IN_UNAVAILABLE`;
  3. a ceremony of the other kind, or of another user than the token's, `PASSKEY_INVALID`;
  4. the credential id read in Postgres: registered already, to anyone, `PASSKEY_ALREADY_REGISTERED` (R4); Postgres down, `IDENTITY_UNAVAILABLE`;
  5. the library's verification: any refusal, `PASSKEY_INVALID`;
  6. the insert, in one transaction with the cap of Q1: a credential id inserted meanwhile, `PASSKEY_ALREADY_REGISTERED`; the cap reached meanwhile, `PASSKEY_LIMIT_REACHED`.
- Sign-in's finish:
  1. the body's shape, else `VALIDATION_FAILED`;
  2. a refresh token drawn, as `SignInWithProvider` draws it before the nonce (`crates/modules/identity/src/application/sign_in_with_provider.rs:52`), so that a failure to draw, `IDENTITY_UNAVAILABLE`, spends nothing;
  3. the ceremony taken, as above; a registration's ceremony, `PASSKEY_INVALID`;
  4. the passkey of the credential id read in Postgres: none, or one whose user is not the answer's user handle, `PASSKEY_INVALID`;
  5. the library's verification against the stored record: any refusal, `PASSKEY_INVALID`. A counter that went back, a sign of a cloned authenticator, is one of them;
  6. one step, in one transaction: the passkey's record replaced when the library says that it changed, its `last_used_at` set, a session started, the account read. Then the access token is issued, at the time read once for the whole sign-in.

**R3. `IDENTITY_UNAVAILABLE` on the passkey routes (§3.11 `:200-203`).** The spec's table lists `SIGN_IN_UNAVAILABLE` alone for the outages. Every passkey route draws a random value, which fails as `IDENTITY_UNAVAILABLE`, as the nonce's route does (`crates/adapters/http/src/identity/routes.rs:103`). Registration's options read the user's email and passkeys, and both finishes read and write Postgres. So all four list `IDENTITY_UNAVAILABLE` too, and document its 503.

**R4. "Registered already" is checked before the library (§3.12 `:219`).** The registration's options list the user's credentials, and the library refuses an answer that names one of them. But it refuses it with the same error as an answer whose algorithm differs from the options' (S1). So the use case reads the credential id in Postgres first (R2 step 4). The unique index on the credential id still catches two registrations of one credential at once.

**R5. The JSON of the options and of the answers (§10 `:363`).**
- The options answer `{ ceremonyId, options }`. `options` is the `publicKey` member of WebAuthn's options, in the shape of the W3C's `PublicKeyCredentialCreationOptionsJSON` or `PublicKeyCredentialRequestOptionsJSON`, every binary value in base64url without padding. Android's Credential Manager takes it as it is; the iOS app reads its challenge and its fields.
- The crypto adapter changes two things in the library's options:
  - registration's `authenticatorSelection` gets `residentKey: "required"` and `requireResidentKey: true`, since sign-in uses discoverable credentials (`:154`) and the library writes `"discouraged"`;
  - sign-in's `mediation`, which the library writes outside `publicKey`, is not sent.
- `options` is a JSON object in `openapi.json` (`value_type = Object`), described by the W3C's name. The handler turns the adapter's string into a `serde_json::Value`; a string that is not JSON is a fault of the app, 500 `INTERNAL_ERROR`.
- The answers carry the credential as the W3C's JSON of it:
  - registration: `ceremonyId` and `credential` with `id`, `rawId`, `type` and `response.clientDataJSON` and `response.attestationObject`;
  - sign-in: `ceremonyId` and `credential` with `id`, `rawId`, `type` and `response.clientDataJSON`, `response.authenticatorData`, `response.signature` and `response.userHandle`.
- The DTO decodes each binary value at the boundary. It must be base64url without padding, and canonical, as the `base64` crate's `URL_SAFE_NO_PAD` reads it. The HTTP adapter takes `base64`, with the workspace's features, which changes no build (S2).
- The rules, each a field of `VALIDATION_FAILED`:
  - `ceremonyId`: 43 base64url characters, as a nonce;
  - `type`: `public-key`;
  - `rawId`: 1 to 1023 bytes, WebAuthn's limit, and `id` the same bytes;
  - `userHandle`: required, 16 bytes, a user's id;
  - every other binary value: not empty. The body's limit of 1 MiB bounds the rest.
- `clientExtensionResults`, `authenticatorAttachment`, `response.transports` and any other member are accepted and ignored. A platform adds members, so none is refused.
- Identity receives bytes, never JSON: `RegistrationAnswer` and `SignInAnswer`. The crypto adapter rebuilds the library's types from them.

**R6. Passkey sign-in records no consent (§2 `:66`).** Its step starts a session without `record_acceptance` (`crates/adapters/postgres/src/identity/account_repository.rs:299`), which the other sign-ins call in `open_session` (`:89`). It answers `SignedIn` with `newUser: false`, and the user's `consentCurrent` as it stands, so the app asks for the new consent when the version moved on.

**R7. The four variables' formats, and the Android origins (§5 `:287-290`).** None is a secret, and each fits `.env`'s characters.
- `API_PASSKEY_RP_ID`: the relying party, a lower-case DNS name of 1 to 253 characters; labels of `a-z 0-9 -`, neither starting nor ending with `-`; no scheme, port or IP address. `localhost` locally.
- `API_PASSKEY_ORIGINS`: one or more `https://<host>`, separated by commas, each host the relying party or a name under it. No port, path, query or fragment. The library accepts `http://` origins (S1), so the configuration refuses them itself. `https://localhost` locally.
- `API_APPLE_APP_IDS`: one or more `<team id>.<bundle id>`, separated by commas. The team id is 10 characters of `A-Z 0-9`; the bundle id 1 to 155 characters of `A-Z a-z 0-9 . -`.
- `API_ANDROID_APPS`: one or more `<package>@<fingerprint>`, separated by commas.
  - The package is two or more segments joined by `.`, each a letter, then letters, digits or `_`; at most 255 characters.
  - The fingerprint is the SHA-256 of the app's signing certificate, 32 pairs of hex digits joined by `:`, in either case. `assetlinks.json` writes it in upper case.
  - A package signed by two certificates is listed twice.
- The spec's `API_PASSKEY_ORIGINS` "lists the origins the apps send" (`:159`). The iOS app sends `https://<relying party>`. The Android app sends `android:apk-key-hash:` and its fingerprint in base64url without padding (S3). So the Android origins are derived from `API_ANDROID_APPS`, not listed, and the two variables cannot disagree. `API_PASSKEY_ORIGINS` holds the `https://` origins alone.
- The crypto adapter's `RelyingParty::new` builds the library's verifier at start:
  - the first origin builds it, the others and the Android origins are added;
  - an origin outside the relying party is named under `API_PASSKEY_ORIGINS`, through `Environment::refuse`;
  - any other refusal of the library is named under `API_PASSKEY_RP_ID`.

**R8. The door of the association files (§3.8 `:160`).**
- `HttpAppBuilder::association_files(files)` serves `GET` and `HEAD` of `/.well-known/apple-app-site-association` and `/.well-known/assetlinks.json`. It runs the middleware of every route, as the realtime door does. Another method answers 405 `METHOD_NOT_ALLOWED`, as on any route.
- Each answers 200 with `content-type: application/json` and the file as its body: no envelope, no `x-error-codes`. The paths are constants of the adapter. `build` refuses a second call.
- The files:
  - Apple's is `{"webcredentials":{"apps":[…]}}`, every app id of `API_APPLE_APP_IDS`;
  - Android's is a list with one statement per package. Each has the relations `delegate_permission/common.handle_all_urls` and `delegate_permission/common.get_login_creds`, as Android's guide writes them, and the package's fingerprints (S3).
- They are not in `openapi.json`: the app never asks for them; Apple's CDN and Android's verifier do.
- `TestClient` lets the two paths through by `GET` and `HEAD`, as it lets the realtime door. An error envelope from them fails the test unless it is a common code at its own status.
- `Dependencies` gains the files. `offline()` serves them naming no app.
- `CLAUDE.md` changes:
  - "The one exception planned is the two association files" becomes the door that serves them;
  - "The realtime door … is the one other way" names the two doors.

**R9. The root domain routes `/.well-known/` to the API; it never redirects (§9 `:358`).** The spec has the root domain "point `/.well-known/`" to the API, and a website "forward that path". The owner's answer to question 6 says that the root domain redirects it. A redirect breaks both platforms:
- Apple fetches the file over HTTPS with no redirect;
- Android's verifier refuses a 301 or a 302 (S3).

So BAR-13 must route the path, or proxy it, to the API, which answers 200 itself. The spec's line is reworded to say so, and the point is carried to BAR-13.

**R10. The tree brings more second majors than the spec says (§3.8 `:158`).** Besides base64 0.21 and thiserror 1.0, it brings second versions of `nom`, `rand_chacha`, `sha1`, `synstructure` and `thiserror-impl`. None has an advisory, and none brings OpenSSL (S2). The spec's line is amended.

**R11. The library's record, and what is not stored.**
- `barras.passkeys.record` is `jsonb`: the library's `Passkey`, its credential id, public key and counter. Only the crypto adapter reads it. It is written as `$1::text::jsonb` and read as `record::text`, so sqlx needs no `json` feature.
- The version is pinned, `=0.6.3`. A record committed in the crypto adapter's tests must still read after any change of version (ADR-0041).
- The credential id is also a column of its own, unique, for the lookup and R4.
- The user handle is the user's id, which the library requires as a UUID (S1). The options name the user by their email, which the phone shows beside the passkey.
- The card names a device name for each passkey; the spec does not. The plan follows the spec. Perfil, which lists the passkeys, can add one.
- Two sign-ins at once with one synced passkey can both pass: iCloud Keychain and Google Password Manager keep the counter at 0, so the counter guards hardware keys alone. Accepted. Where the counter moves, the sign-in writes its record only while the row still holds the record it read, so of two sign-ins at once the second is refused `PASSKEY_INVALID` and the counter never goes back (the audit's L2).

## Settled points

**S1. The spike.** webauthn-rs 0.6.3, `default-features = false` with `conditional-ui` and `danger-allow-state-serialisation`, against a software authenticator written by hand on `ring` (ES256, attestation `none`):
- a registration and a discoverable sign-in pass. The Android origin, `android:apk-key-hash:` and a fingerprint in base64url, is accepted as an allowed origin;
- the library's options write `residentKey: "discouraged"` and `requireResidentKey: false`, and `userVerification: "required"` (R5);
- what it refuses, and the error it names:

| Case | Library's error |
| --- | --- |
| an answer signed for another ceremony's challenge | `MismatchedChallenge` |
| a signature by another key for the same credential id | `AuthenticationFailure` |
| an answer from another origin | `InvalidRPOrigin` |
| a user handle that is not 16 bytes of a UUID | `InvalidUserUniqueId` |
| a counter that goes back after one that moved | `CredentialPossibleCompromise` |
| a registration of a credential its options excluded | `CredentialAlteredAlgFromRequest`, the same as an algorithm other than the options' (R4) |

- the same state used twice is accepted both times: the library keeps no memory of a ceremony, so Valkey's `GETDEL` must take it once (R1);
- `update_credential` answers whether the record changed, which is when the sign-in step writes it (R2);
- sizes, as JSON: the registration's options 620 bytes, its state 404, a stored passkey 534, a sign-in's state 155. A ceremony fits Valkey well under 1 KiB.

**S2. The tree**, checked on a copy of the repository with the dependency added to the crypto adapter and the exceptions of `deny.toml`:
- `Cargo.lock` gains 41 packages and loses none. None is OpenSSL; the one name with `openssl` in it, `openssl-probe`, is there already.
- `cargo deny --locked check` passes: advisories, bans, licences and sources.
- `barras-api`'s tree, normal and build, gains second versions of `base64` (0.21.7), `nom` (7 and 8), `rand_chacha` (0.9 and 0.10), `sha1` (0.10 and 0.11), `synstructure` (0.13 and 0.14) and `thiserror` with `thiserror-impl` (1 and 2). Only `base64`'s, `rand_chacha`'s and `thiserror`'s are new to the lock file; the others only the tests built until now (R10).
- `just hakari` adds to `workspace-hack` `const-oid`, `displaydoc`, `getrandom`, `hybrid-array`, `num-traits`, `rand` 0.10, `subtle`, `url`, `uuid` with `serde`, `zerocopy` and `zeroize`, and `just hakari-check` passes.
- `base64` in the HTTP adapter, at the workspace's version and features, changes neither `workspace-hack` nor any check.
- The licence: `webauthn-rs`, `webauthn-rs-core`, `webauthn-rs-proto`, `webauthn-attestation-ca` and `crypto-glue` are MPL-2.0, each named in `[[licenses.exceptions]]`, as question 3's answer allows. Every other new crate is on the allowlist already.
- The bans, each crate with its direct parents as its wrappers, so that no crate reaches the library past its ban:
  - `webauthn-rs`: the crypto adapter;
  - `webauthn-rs-core`: `webauthn-rs`;
  - `webauthn-rs-proto` and `webauthn-attestation-ca`: `webauthn-rs-core`;
  - `crypto-glue`: `webauthn-rs-core` and `webauthn-attestation-ca`.

**S3. The association files.**
- Apple's, from [Supporting associated domains](https://developer.apple.com/documentation/xcode/supporting-associated-domains):
  - `{"webcredentials":{"apps":["<team id>.<bundle id>"]}}`;
  - served over HTTPS at `/.well-known/apple-app-site-association`, with no redirect, as `application/json`.
- Android's, from [Credential Manager's prerequisites](https://developer.android.com/identity/credential-manager/prerequisites):
  - a list of statements, each `{"relation":["delegate_permission/common.handle_all_urls","delegate_permission/common.get_login_creds"],"target":{"namespace":"android_app","package_name":"<package>","sha256_cert_fingerprints":["<fingerprint>"]}}`;
  - served at `/.well-known/assetlinks.json` with a 200 and `Content-Type: application/json`; a 301 or a 302 fails it.
- The Android app's origin is `android:apk-key-hash:` and the SHA-256 of its signing certificate in base64url without padding (S1).

**S4. The relying party's checks**, run against `WebauthnBuilder` in the spike:

| Relying party | Origin | Builder |
| --- | --- | --- |
| `localhost` | `https://localhost` | accepts |
| `localhost` | `http://localhost:8080` | accepts |
| `barras.example` | `https://barras.example` | accepts |
| `barras.example` | `https://app.barras.example` | accepts |
| `barras.example` | `https://other.example` | refuses |
| `barras.example` | `http://barras.example` | accepts |

So the builder refuses an origin outside the relying party, and the configuration must refuse `http` and a port itself (R7).

**S5. The test authenticator.** The crypto adapter's `testing` gains `SoftAuthenticator`, the spike's: an ES256 key drawn with `ring` per test, a credential id drawn per test, and the CBOR of its answers written by hand.
- It answers a registration's options and a sign-in's, for an origin the test names, with the counter the test names.
- No new crate: `ring` is the crypto adapter's already.
- It signs only tests' answers: no deployed relying party lists a test's credential.

**S6. What BAR-95 does not need.**
- No new OpenTofu provider, and no new grant: `infra/staging/sql/roles.sql:54` grants `barras_api` and `barras_ingest` every new table of the schema.
- No new permission: the registration routes take `account:write`, the sign-in routes are public.
- No outside call: the library verifies with the keys the passkeys carry, and no attestation's certificate is fetched.

## Tasks

The tasks follow the decisions Q1–Q3.

### Task 1: the sign-in time in the access token

**Files:**
- `crates/kernel/src/auth.rs`: `Principal` (`:49`) gains `signed_in_at: Option<OffsetDateTime>`, the start of the token's session (Q2); `None` for a token issued before the claim existed, which counts as an old sign-in.
- `crates/adapters/crypto/src/access_tokens.rs`:
  - `Claims` (`:31`) gains `auth_time`, OpenID Connect's name for the time of the sign-in, written on every token;
  - read with `#[serde(default)]` and left out of the required claims (`:58`): during a rollout the old revision ignores the new claim, since `Claims` refuses no unknown one, and the new revision reads its absence as `None`;
  - `verify` (`:111`) hands it over as `signed_in_at`.
- `crates/modules/identity/src/`:
  - `ports/access_token_issuer.rs`: `issue` (`:13`) takes `signed_in_at`;
  - `ports/session_store.rs`: `Rotated` (`:13`) gains the session's `created_at`, which the Postgres adapter's rotation selects already (`crates/adapters/postgres/src/identity/session_repository.rs:96`) and hands over (`:59`);
  - `application/verify_email_code.rs:84` and `sign_in_with_provider.rs:76` pass `now`, the session's start; `refresh_session.rs:42` passes the rotated session's start, never the refresh's time;
  - `domain/recent_sign_in.rs`: `RECENT_SIGN_IN`, 10 minutes, and `check(signed_in_at, now)`, `RECENT_SIGN_IN_REQUIRED` unless the sign-in is at most that old; a sign-in ahead of `now`, by another task's clock, passes;
  - `domain/errors.rs`: `RecentSignInRequired` (`RECENT_SIGN_IN_REQUIRED`, `Forbidden`).
- The implementors of `issue`: the crypto adapter's `AccessTokens` (`:72`), `Unwired` (`apps/api/src/identity.rs:364`) and `FakeIssuer` (`crates/modules/identity/src/testing.rs:693`); and `FakeDatabase`'s `Rotated` (`:365`).
- Every `Principal` built by hand gains the field: `crates/kernel/src/auth.rs:157` and `:166`, `crates/kernel/src/access.rs:111`, `crates/adapters/crypto/src/tests/access_tokens.rs:91`, `crates/adapters/http/src/router.rs:661`, `crates/adapters/http/src/tests/identity.rs:48`, `crates/adapters/http/src/tests/signed_in.rs:204` and `:496`, `crates/adapters/realtime/src/tests/fakes.rs:79`, `apps/api/tests/e2e_realtime.rs:81` and `apps/api/examples/load_smoke.rs:189`.
- The token's claims, where they are listed: `docs/specs/BAR-14-sign-up-and-sign-in.md:107`, `docs/adr/0039-identity-consent-codes-tokens-sessions-and-access.md:53` and `CLAUDE.md:378`.

**Tests:**
- `check`: none refuses; 10 minutes old passes; 10 minutes and a second refuses; a minute ahead passes.
- The error's code and kind, in `every_error` of `errors.rs`'s tests (`:101`), which grows from 9 to 10.
- The crypto adapter: a token gives back the sign-in time it was issued with; a token without `auth_time`, signed by the same key, verifies with `None`.
- `RefreshSession`: the token a refresh issues carries the session's start, not the clock's time.
- `crates/adapters/postgres/tests/int_identity.rs`: a rotation's `Rotated` carries the session's `created_at`.

**Commit:** `feat(BAR-95): carry the sign-in time in the access token`.

### Task 2: passkeys in identity's domain and ports

**Files:**
- `crates/modules/identity/src/domain/`:
  - `ceremony.rs`: `CeremonyId`, 43 characters of base64url that decode to 32 bytes (`base64url::is_32_bytes`), its constructor returning `NotACeremonyId`; `PasskeyState`, the library's state, a non-empty string identity never reads; `Ceremony { kind, state }`, with `CeremonyKind::Registration(UserId)` or `CeremonyKind::SignIn`; `CEREMONY_LIFETIME`, 5 minutes.
  - `passkey.rs`:
    - `CredentialId`, 1 to 1023 bytes, its constructor returning `NotACredentialId`; `PasskeyId`, a UUID v7;
    - `PasskeyRecord` and `PasskeyOptions`, non-empty strings that only the crypto adapter reads;
    - `RegistrationAnswer { credential_id, client_data, attestation_object }` and `SignInAnswer { credential_id, client_data, authenticator_data, signature, user_handle }`, the bytes of R5, the handle a `UserId`;
    - `NewPasskey { credential_id, record }`, `StoredPasskey { id, user, record }`, `RegisteredPasskey { id, created_at }`, `RegistrationContext { email, credentials }` and `CeremonyStarted { ceremony_id, options }`;
    - `PASSKEY_LIMIT`, 5 (Q1), and `check_limit(held)`, `PASSKEY_LIMIT_REACHED` at 5 or more: the cap's decision, a pure function that the Postgres adapter calls inside its transaction and the fake calls too, as `rotation::decide` is (`crates/modules/identity/src/domain/rotation.rs:54`).
- `domain/errors.rs` (`:19-46`, codes `:51-59`): `PasskeyInvalid` (`PASSKEY_INVALID`, `Unauthenticated`), `PasskeyAlreadyRegistered` (`PASSKEY_ALREADY_REGISTERED`, `Conflict`) and `PasskeyLimitReached` (`PASSKEY_LIMIT_REACHED`, `Conflict`).
- `ports/`:
  - `ceremony_store.rs`: `CeremonyStore`, with `store(&CeremonyId, &Ceremony, Duration)` and `take(&CeremonyId) -> Option<Ceremony>`.
  - `passkey_verifier.rs`: `PasskeyVerifier`, synchronous:
    - `start_registration(UserId, &EmailAddress, &[CredentialId]) -> (PasskeyOptions, PasskeyState)`;
    - `finish_registration(&RegistrationAnswer, &PasskeyState) -> NewPasskey`;
    - `start_sign_in() -> (PasskeyOptions, PasskeyState)`;
    - `finish_sign_in(&SignInAnswer, &PasskeyState, &PasskeyRecord) -> Option<PasskeyRecord>`, the record when it changed;
    - each in a `Result<_, IdentityError>`.
  - `passkey_store.rs`: `PasskeyStore`:
    - `registration_context(UserId) -> RegistrationContext`;
    - `find(&CredentialId) -> Option<StoredPasskey>`;
    - `register(UserId, &NewPasskey, OffsetDateTime) -> RegisteredPasskey`, one step with the cap and the unique credential id (R2);
    - `sign_in(&StoredPasskey, Option<&PasskeyRecord>, TokenHash, OffsetDateTime) -> SignedUpOrIn`, one step that records no consent (R6);
    - each in a `Result<_, IdentityError>`.
  - `SecretSource::ceremony` (`secret_source.rs:17`, beside `nonce`).
- `testing.rs`: `FakeCeremonies`; `FakePasskeys`, the verifier, which answers what a test sets; `PasskeyStore` for `FakeDatabase` (`:212`), with an outage of its own; `FakeSecrets::ceremony` (`:538`); `Fakes` (`:755`) holds them.
- The implementors of `SecretSource`, so that the commit compiles:
  - `crates/adapters/crypto/src/secrets.rs` draws the ceremony id as it draws the nonce (`:72`);
  - `apps/api/src/identity.rs`: `Unwired` (`:332`) answers it as it answers the others.

**Tests:**
- `check_limit`: 4 passes, 5 and 6 refuse.
- Each type's constructor, accepted and refused: a ceremony id of 42 and 44 characters, and one with `=` or `+`, as `nonce.rs` tests its own; a credential id of 0, 1, 1023 and 1024 bytes.
- The three errors' codes and kinds, in `every_error` of `errors.rs`'s tests (`:101`), which grows from 10 to 13.
- The crypto adapter: a ceremony id is 43 characters that `CeremonyId` accepts, and two are never equal.

**Commit:** `feat(BAR-95): add passkeys to identity's domain and ports`.

### Task 3: the four use cases

**Files:**
- `crates/modules/identity/src/application/`, each on fake ports, after `sign_in_with_provider.rs`:
  - `start_passkey_registration.rs`: `StartPasskeyRegistration`, for a user, the time of their sign-in and a peer: `recent_sign_in::check` first, before any port; the limit `sign_in_peer`; the context; `check_limit` on its credentials; the ceremony id drawn; the verifier's start, with the user's id, their email as the name shown, and their credentials excluded; the ceremony stored for `CEREMONY_LIFETIME`; `CeremonyStarted`.
  - `register_passkey.rs`: `RegisterPasskey`, registration's finish: `recent_sign_in::check` first, before any port, then R2's order.
  - `start_passkey_sign_in.rs`: `StartPasskeySignIn`, for a peer: the limit, the ceremony id, the verifier's start, the ceremony stored, `CeremonyStarted`.
  - `sign_in_with_passkey.rs`: `SignInWithPasskey`, sign-in's finish in R2's order, which answers `SignedIn`.
  - `mod.rs`.
- `crates/modules/identity/README.md`: the use cases and the ports; `:6`, "The passkeys come in BAR-95", becomes what they do.

**Tests:**
- Both options:
  - the limit refuses first, and nothing is drawn or stored;
  - a draw that fails answers `IDENTITY_UNAVAILABLE`, and Valkey down `SIGN_IN_UNAVAILABLE`;
  - the ceremony is stored under the id answered, of its kind and, for a registration, of its user, for 5 minutes.
- Registration's options: the user's credentials reach the verifier as excluded; Postgres down answers `IDENTITY_UNAVAILABLE`; at 4 passkeys it answers options, at 5 `PASSKEY_LIMIT_REACHED`, and nothing is stored.
- Both registration use cases: a sign-in 10 minutes and a second old answers `RECENT_SIGN_IN_REQUIRED`, and no port is called: nothing is counted, drawn, taken or stored.
- Registration's finish:
  - no ceremony, a sign-in's ceremony, another user's ceremony, or the verifier's refusal: `PASSKEY_INVALID`;
  - a ceremony is spent by its first finish, whatever it answered: the second answers `PASSKEY_INVALID`;
  - a credential id registered already, to the same user or another: `PASSKEY_ALREADY_REGISTERED`, before the verifier is called;
  - the store's own `PASSKEY_ALREADY_REGISTERED` and `PASSKEY_LIMIT_REACHED`, as two concurrent registrations meet them, pass through;
  - success stores the verifier's record for the ceremony's user, and answers its id and time.
- Sign-in's finish:
  - a draw that fails spends no ceremony;
  - no ceremony, a registration's ceremony, an unknown credential id, a user handle that is not the passkey's user, or the verifier's refusal: `PASSKEY_INVALID`, and no session;
  - the record is written only when the verifier answers a new one;
  - success: a session for the passkey's user, tokens the issuer issued for them at the clock's time, `newUser` false, `consentCurrent` as the account stands, and no acceptance recorded.

**Commit:** `feat(BAR-95): register and sign in with a passkey`.

### Task 4: the library, in the crypto adapter

**Files:**
- `Cargo.toml` `[workspace.dependencies]`: `webauthn-rs = { version = "=0.6.3", default-features = false, features = ["conditional-ui", "danger-allow-state-serialisation"] }`.
- `crates/adapters/crypto/Cargo.toml`: takes `webauthn-rs`, `url` and `uuid`, and `serde_json` outside `testing` too, each with a comment that says why.
- `deny.toml`: the five licence exceptions and the five bans of S2, each with a reason.
- `just hakari`: `crates/workspace-hack/Cargo.toml`, the members' lines, `Cargo.lock`.
- `crates/adapters/crypto/src/passkeys.rs`:
  - `RelyingParty::new(id, origins, android fingerprints)`, on the library's builder, its refusals mapped as R7 says to `RelyingPartyError::{Id, Origin}`, which name the rule and never the value; its `Debug` names the relying party alone, since `ApiConfig` derives `Debug` (`apps/api/src/config.rs:54`);
  - `Passkeys`, the `PasskeyVerifier`, on the library's `Webauthn` with the name "Barras":
    - the options rewritten as R5 says, and the states and records written and read as the library's JSON;
    - the answers rebuilt from R5's bytes into `webauthn-rs-proto`'s types;
    - every refusal of the library `PASSKEY_INVALID`; a state or a record it cannot read `IDENTITY_UNAVAILABLE`, with its cause, a sentence of a fixed set.
- `crates/adapters/crypto/src/testing.rs`: `SoftAuthenticator` (S5).
- `crates/adapters/crypto/src/tests/passkeys.rs`, with a record and the test key that made it committed as constants.
- `docs/adr/0041-passkeys-on-webauthn-rs.md`, `Status: Proposed`: the library and its pin; the MPL-2.0 exception for the five crates, and its condition, a clean tree; the record kept as the library's JSON, and the committed record that a change of version must still read; a ceremony spent before the reads of its finish (R2); registration only within 10 minutes of a sign-in (Q2); the association files served by `barras-api`; staging's relying party, its own host (Q3). Its row in `docs/adr/README.md`.
- `docs/adr/0039-identity-consent-codes-tokens-sessions-and-access.md:64`: "adds its WebAuthn library" names ADR-0041.
- `docs/specs/BAR-14-sign-up-and-sign-in.md:158`: the second majors of R10.
- `CLAUDE.md`: `:151`, the crypto adapter verifies the passkeys; `:230-231` and `:243`, the ban on `webauthn-rs`; `:272`, the MPL-2.0 exception.

**Tests:**
- A registration and a sign-in with `SoftAuthenticator`, for the web origin and for an Android origin.
- Each refusal of S1's table answers `PASSKEY_INVALID`, and so does an answer for another relying party.
- The options: `residentKey` `required`, `requireResidentKey` true, `userVerification` `required`, no `mediation`, the excluded credentials listed, and the user's id as the handle.
- `finish_sign_in` answers a record when the counter moved, and none when it did not.
- The committed record still reads, and a sign-in signed by its key verifies against it.
- `RelyingParty::new` refuses an origin outside the relying party as `Origin`, and builds with an Android origin for each fingerprint. The formats of the variables are config's (Task 7).

**Commit:** `feat(BAR-95): verify passkeys with webauthn-rs`.

### Task 5: the table, in Postgres

**Files:**
- `migrations/<timestamp>_create_passkeys.sql`, by `just db-migrate create_passkeys`: `barras.passkeys` with
  - `id uuid PRIMARY KEY`;
  - `user_id uuid NOT NULL REFERENCES barras.users (id)`, as the identity tables reference it (`migrations/20261213141202_create_identity.sql:32`), and an index on it;
  - `credential_id bytea NOT NULL UNIQUE`, with a CHECK of 1 to 1023 bytes, WebAuthn's limit;
  - `record jsonb NOT NULL`, with a CHECK that it is an object;
  - `created_at timestamptz NOT NULL` and `last_used_at timestamptz`;
  - a comment on each CHECK that says why.
- `crates/adapters/postgres/src/identity/passkey_repository.rs`: `PasskeyRepository`, the `PasskeyStore`, with its mapper in both directions:
  - `register` locks the user's row (`FOR UPDATE`), counts their passkeys, calls `check_limit`, and inserts; the unique violation of the credential id is `PASSKEY_ALREADY_REGISTERED`;
  - `sign_in` writes the record when it changed and `last_used_at`, then `start_session` (`session_repository.rs:215`) and `read_account` (`account_repository.rs:320`), in one transaction;
  - the record written as `$1::text::jsonb` and read as `record::text` (R11).
- `crates/adapters/postgres/src/identity/mod.rs:8-20`: the module and its export.
- `.sqlx/`, by `just db-prepare`.
- `crates/adapters/postgres/tests/int_identity.rs`: the passkeys' tests.
- `docs/schema/barras-schema.md:52-54`: the columns.

**Tests:**
- Register, find and sign in round trip, the record and the times as written.
- The same credential id registered twice, by one user or two: `PASSKEY_ALREADY_REGISTERED`, and one row.
- Five passkeys, then a sixth: `PASSKEY_LIMIT_REACHED`. Two registrations at once at four: one row more, never two.
- The sign-in step records no acceptance, starts a session that refreshes, and leaves the record as it was when none is given.
- A database that refuses the connection: `IDENTITY_UNAVAILABLE`.

**Commit:** `feat(BAR-95): store passkeys in postgres`.

### Task 6: the ceremonies, in Valkey

**Files:**
- `crates/adapters/redis/src/identity/ceremonies.rs`: `ValkeyCeremonies`, the `CeremonyStore` of R1, with its mapper in both directions, as JSON.
- `crates/adapters/redis/src/identity/mod.rs:9` and `crates/adapters/redis/src/lib.rs:71`: its export.
- `crates/adapters/redis/tests/int_identity.rs`: the ceremonies' tests.
- `docs/specs/BAR-14-sign-up-and-sign-in.md:262`: the ceremony stored and taken with one command each, no script.
- `CLAUDE.md:145`, `:406` and `:414`: the ceremonies in Valkey, their key and their two commands.

**Tests:**
- Store then take answers the ceremony, both kinds; a second take answers none.
- An id stored already is refused, `SIGN_IN_UNAVAILABLE`, and the first ceremony stays.
- The key expires after its time.
- A value that is not a ceremony answers `SIGN_IN_UNAVAILABLE`, and is spent.
- Valkey paused: `SIGN_IN_UNAVAILABLE`, within a second.

**Commit:** `feat(BAR-95): keep passkey ceremonies in valkey`.

### Task 7: the four variables

**Files:**
- `apps/api/src/config.rs`:
  - the four constants beside `API_GOOGLE_KEYS_URL` (`:32`), in the list (`:113`), read beside the others (`:154`);
  - `PasskeyOriginsValue`, `AppleAppIdsValue` and `AndroidAppsValue`, each a `FromEnvValue` with R7's rules, as `AudiencesValue` is (`:391`);
  - `ApiConfig` (`:55`) gains `relying_party`, built by the crypto adapter's `RelyingParty::new` from the relying party, the origins and the Android apps' fingerprints, and refused through `Environment::refuse` as R7 says; and `apple_app_ids` and `android_apps`, for the files of Task 9.
- `.env.example`: `API_PASSKEY_RP_ID=localhost`, `API_PASSKEY_ORIGINS=https://localhost`, and an app id and an Android app of placeholders, beside `API_APPLE_AUDIENCES` (`:35`).
- The process tests hand the binary the four variables: `apps/api/tests/e2e_identity.rs` (`:748`, `:817`), `e2e_process.rs` (`:112`, `:242`), `e2e_realtime.rs` (`:427`) and `e2e_tls.rs` (`:88`).
- `infra/staging/variables.tf`: `apple_app_ids` and `android_apps`, required, each with a `validation` of R7's format, after `google_audiences` (`:63`).
- `infra/staging/main.tf`, the API's `environment` (`:87-101`): `API_PASSKEY_RP_ID = var.api_host`, `API_PASSKEY_ORIGINS = "https://${var.api_host}"`, `API_APPLE_APP_IDS = var.apple_app_ids`, `API_ANDROID_APPS = var.android_apps` (Q3).
- `infra/README.md`: step 3 (`:74`, `:84`) and every later apply (`:157`) name the two new variables, with what the owner puts in them before the apps exist.
- `CLAUDE.md:487`: the four variables.
- `README.md:82`: a `.env` from before passkeys adds the four variables of `.env.example`.
- `docs/specs/BAR-14-sign-up-and-sign-in.md:159`: the Android origins come from `API_ANDROID_APPS` (R7).

**Tests:**
- Each value's rules, accepted and refused, with the variable named and the value never quoted, as `config.rs`'s tests do (`:531`, `:624`): an origin over `http`, with a port, a path, a query or a fragment; a relying party with a scheme, a port, upper case, a label that starts or ends with `-`, or an IP address; an app id with a team id of 9 or 11 characters; a package of one segment, or a segment that starts with a digit; a fingerprint of 31 pairs, or with a character outside hex.
- An origin outside the relying party is named under `API_PASSKEY_ORIGINS`.
- The four variables missing are named with the others, at once (`e2e_process.rs:242`).
- `just infra-check` passes.

**Commit:** `feat(BAR-95): read the relying party and the apps from the environment`.

### Task 8: the four routes

**Files:**
- `crates/adapters/http/src/identity/dto/`:
  - `ceremony_started.rs`: `{ ceremonyId, options }`, `options` an object (R5);
  - `register_passkey.rs` and `passkey_sign_in.rs`: the answers, with R5's rules, decoded at the boundary into `RegistrationAnswer` and `SignInAnswer`;
  - `passkey_registered.rs`: `{ id, createdAt }`;
  - the sign-in answers the DTO `SignedIn` of `signed_in.rs` (`:14`), as the other sign-ins do.
- `crates/adapters/http/src/identity/routes.rs`:
  - `IdentityUseCases` (`:30`) gains the four use cases;
  - four handlers. The options take the client's address, `ConnectInfo<SocketAddr>`, as the nonce's route does (`:187`); registration's take the user and the time of their sign-in with the extractor `SignedIn`;
  - `identity_routes` (`:45`): the registration routes with `Access::to(Permission::AccountWrite)`, the sign-in routes public. Each lists the codes of the spec's table (`:200-203`), plus `IDENTITY_UNAVAILABLE` (R3) and, on registration's two, `PASSKEY_LIMIT_REACHED` (Q1) and `RECENT_SIGN_IN_REQUIRED` (Q2), whose 403 each documents with a description that names the guard's codes too, since `route` adds the guard's 403 only to an operation that documents none (`CLAUDE.md:337`).
- `crates/adapters/http/Cargo.toml`: `base64.workspace = true`, with its comment (R5).
- `apps/api/src/identity.rs`:
  - `IdentityPorts` (`:43`) gains the ceremonies, the passkeys' store and their verifier;
  - `wire` (`:67`) takes the `RelyingParty` and builds `ValkeyCeremonies`, `PasskeyRepository` and the crypto adapter's `Passkeys`;
  - `offline()` (`:95`) and `Unwired` (`:190`) answer them unavailable, `SIGN_IN_UNAVAILABLE` for the ceremonies and `IDENTITY_UNAVAILABLE` for the rest, as for the other ports.
- `apps/api/src/lib.rs:209`: `wire` takes `config.relying_party`.
- `openapi.json`, by `just openapi`.
- `apps/api/tests/e2e_identity.rs`: its world (`:125`) wires a relying party of `localhost`; the routes' tests, with `SoftAuthenticator`.
- `crates/modules/identity/README.md`: the routes.
- `docs/glossary.md`: passkey, ceremony, relying party, discoverable credential, association file and recent sign-in, each with its source.
- `docs/specs/BAR-14-sign-up-and-sign-in.md:200-203` and `:218-219`: the codes of R3, Q1 and Q2. `docs/adr/0039-identity-consent-codes-tokens-sessions-and-access.md`: `PASSKEY_LIMIT_REACHED` and `RECENT_SIGN_IN_REQUIRED` in its table of codes, after `:122`; the ADR is still `Proposed`.
- `CLAUDE.md:371-372`: a passkey signs in first, by discoverable credentials, and a user signed in within 10 minutes registers one. `:469`: `IdentityPorts::wire` builds on the relying party too.

**Tests:**
- Register then sign in, end to end through the real app on a Postgres and a Valkey of their own: the options, the answer, `{ id, createdAt }`; then the sign-in's options and answer, a `SignedIn` whose access token reaches `GET /me` and whose refresh token refreshes.
- Registration's routes without a token: 401 `UNAUTHENTICATED`.
- Each rule of R5 refused as a field of `VALIDATION_FAILED`, keyed by its JSON path, `credential.rawId` among them, with nothing spent: the ceremony still finishes afterwards.
- Unknown members, `clientExtensionResults` and `response.transports` among them, are accepted.
- A ceremony finished twice: `PASSKEY_INVALID` the second time. A registration's ceremony at the sign-in route: `PASSKEY_INVALID`.
- A credential registered twice: 409 `PASSKEY_ALREADY_REGISTERED`. Five registered, then the options: 409 `PASSKEY_LIMIT_REACHED`.
- A token not yet expired whose sign-in is 11 minutes old by the world's clock (`FixedClock::advance`): 403 `RECENT_SIGN_IN_REQUIRED` on registration's two routes.
- The options routes share `sign_in_peer` with the nonce: the 61st request of a minute from one client answers 429 `RATE_LIMITED` with `Retry-After`.
- An app on identity's offline ports, with the kernel's `FixedTokens` as its verifier, its principal signed in at the clock's time, answers valid bodies 503 as the first port each route calls: the two options and registration's finish `SIGN_IN_UNAVAILABLE`, from the limits and the ceremonies; sign-in's finish `IDENTITY_UNAVAILABLE`, from the refresh token's draw.
- `TestClient` checks every code against the document, as for every route.

**Commit:** `feat(BAR-95): serve passkey registration and sign-in`.

### Task 9: the association files

**Files:**
- `crates/adapters/http/src/association.rs`: `AssociationFiles`, the two files written once at start from the app ids and the Android apps, each fingerprint in upper-case hex pairs joined by `:` (S3); `AssociationFiles::none()`, which names no app.
- `crates/adapters/http/src/app.rs`: `HttpAppBuilder::association_files(files)`, after `realtime` (`:145`); `build` (`:173`) refuses a second call (R8).
- `crates/adapters/http/src/testing/test_client.rs`: the two paths let through by `GET` and `HEAD`, as the realtime route is (`:163-169`).
- `apps/api/src/lib.rs`: `Dependencies` (`:64`) gains `association_files`; `offline()` (`:90`) hands `AssociationFiles::none()`; `build_app` passes them to the builder beside the realtime door (`:152`); `run` (`:178`) builds them from `config.apple_app_ids` and `config.android_apps`.
- `CLAUDE.md:301` and `:338-339`: the second door (R8). `:469`: `Dependencies` holds the association files, and `offline()` names no app.
- `docs/specs/BAR-14-sign-up-and-sign-in.md:160` and `:358`: the root domain routes or proxies `/.well-known/` and answers 200, never a redirect (R9).
- The HTTP adapter's crate doc: the door, beside the realtime door's.

**Tests:**
- In process: each file by `GET`, 200, `content-type: application/json`, the body as S3 writes it for two Apple apps and an Android package with two fingerprints; `HEAD` the same head with no body; `POST` 405 `METHOD_NOT_ALLOWED`; each answer carries `x-request-id`.
- Neither path is in `openapi.json`, and `metadata_problems` stays empty.
- `build` refuses a second `association_files`.
- The offline app serves both files, naming no app.
- `e2e_process.rs`: the binary serves the files of the variables it was handed.

**Commit:** `feat(BAR-95): serve the passkeys' association files`.

### Task 10: the gate

1. `just verify` and `just test-int`, green.
2. `just quality` on the paths of the change: a CRAP score under 10, no pair at 0.8 or above and no surviving mutant are the targets (ADR-0034). What misses a target is fixed, or named in the pull request's description with its reason.
3. A review and a security audit, each on a `git archive` copy of the branch in a scratch folder. Each finding is fixed in a commit of its own, or answered in the description.
4. A check by hand against the local services, with `just db-up`, `just db-deploy` and `just dev`: the two files, by `curl`; the four routes' answers to an empty body, `VALIDATION_FAILED` and `UNAUTHENTICATED`; the four routes in `openapi.json`, with their codes.
5. The description, by the `pr` skill on the template, checked with `cargo xtask check-pr`.
6. The branch pushed by its clone's own command, through the hooks; the card to `EN PRUEBA`.

## Carried to later cards

| Point | Where it is closed |
| --- | --- |
| The root domain routes or proxies `/.well-known/` to the API, which answers 200; a redirect breaks both platforms (R9) | BAR-13, the domain |
| Production's four variables: the root domain as the relying party, its origin, the real app ids and the Android apps' fingerprints | BAR-13, then the deploy of production |
| Staging's `TF_VAR_apple_app_ids` and `TF_VAR_android_apps`, set to the real apps once they exist (Q3) | The owner, before the apps test passkeys on staging |
| The app's side: the options handed to iOS's `ASAuthorization` and Android's Credential Manager as they are, and a sign-in and a registration on a real iPhone and a real Android phone | BAR-18, the app's sign-in |
| The app's answer to `RECENT_SIGN_IN_REQUIRED`: a sign-in again, then the registration once more (Q2) | BAR-18, the app's sign-in |
| A session revoked within its first 10 minutes still registers until its access token expires, as that token still passes every signed-in route (Q2) | Accepted |
| The list of a user's passkeys, its removal, the email "a passkey was added", and a device name for each (Q2, R11; the email is also the audit's I3: a token stolen within 10 minutes of a sign-in can add a passkey that lasts) | The Perfil stage (stage 4, spec BAR-97), before launch |
| Two sign-ins at once with one synced passkey can both pass, its counter at 0 (R11) | Accepted; reopened only if a hardware key is offered |
| A counter that goes back, the sign of a cloned authenticator, answers `PASSKEY_INVALID` and leaves no trace: the library's events are dropped from the logs, and no log or metric of ours names it. Refresh-token reuse, which revokes its session, is as silent. Which security events the logs and the metrics keep is one decision for them all, an ADR, and its remedy, removing the passkey and its sessions, needs the removal route (the audit's L3) | The Perfil stage (stage 4, spec BAR-97), with the passkeys' list and removal |
| Each options call of a passkey sign-in, like each nonce, stores a key in Valkey for minutes, limited per client alone, an IPv6 address by its /64: a client that holds a wide IPv6 range can grow Valkey's memory, and a full Valkey stops the sign-ins and the limits. A coarser limit or a cap for all, and an alarm on Valkey's memory, are measured and set for both routes at once, with an ADR (the audit's L4) | The Launch stage, BAR-61's load test |
| The binary fields of a passkey's answer are capped by the 1 MiB body alone. The library parses them only with a live ceremony, a registration's only for a signed-in user. A maximum for each would add refusals to R5's contract, so each is set from the sizes the real platforms send, which no test here measures (the audit's I2) | BAR-18, the app's sign-in, as a change to R5 in the spec |

## Merge Danger

- **Four new required variables.** `barras-api` refuses to start without `API_PASSKEY_RP_ID`, `API_PASSKEY_ORIGINS`, `API_APPLE_APP_IDS` and `API_ANDROID_APPS`. A developer copies them from `.env.example`. Staging needs `TF_VAR_apple_app_ids` and `TF_VAR_android_apps` set and `infra/staging` applied before the merge's deploy. The deploy takes the latest revision of each task's family with the new image, so without that apply the new tasks of `barras-api` refuse to start, ECS's circuit breaker rolls the service back to the old revision, and the deploy's rollout step fails (`.github/workflows/deploy-staging.yml:277`). The migration has run by then; the old code ignores the new table.
- **The contract grows.** Four routes and four codes, `PASSKEY_INVALID`, `PASSKEY_ALREADY_REGISTERED`, `PASSKEY_LIMIT_REACHED` and `RECENT_SIGN_IN_REQUIRED`, in `openapi.json`; two files outside it, at the root, which no client of `/api/v1` sees. The access token gains `auth_time`, which the app does not read; during the rollout each revision accepts the other's tokens (Task 1). Nothing else that exists changes.
- **One migration**, `barras.passkeys`, which only adds a table. `barras-api migrate` applies it in the deploy, before the new tasks start.
- **41 new crates** in `Cargo.lock`, none OpenSSL, and the MPL-2.0 exception for five of them, recorded in ADR-0041, `Proposed` until the owner accepts it. The release build of `barras-api` grows by the library and its tree.
- **The record is the library's JSON.** A later version of webauthn-rs that cannot read it would lock every passkey out; the pin and the committed record's test stop such an upgrade at review (R11).
