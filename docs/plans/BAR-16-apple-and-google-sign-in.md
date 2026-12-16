# BAR-16: Apple and Google sign-in, implementation plan

Date: 2026-12-14. Spec: [BAR-14 spec](../specs/BAR-14-sign-up-and-sign-in.md), approved.

The spec says what BAR-16 builds:
- §3.6 (`:130-138`);
- the nonce, Apple and Google rows of §3.11 (`:197-198`);
- `ID_TOKEN_INVALID` and `EMAIL_NOT_VERIFIED` of §3.12 (`:215-216`);
- the §4 rows marked 16 (`:260-270`);
- `API_APPLE_AUDIENCES` and `API_GOOGLE_AUDIENCES` of §5 (`:282-283`);
- the BAR-16 lines of §6 (`:304`) and §7 (`:328`);
- the open points of §10 (`:361`, `:364`, `:366`).

ADR-0039 records the decisions, in its section "Apple and Google (BAR-16)" (`docs/adr/0039-identity-consent-codes-tokens-sessions-and-access.md:76-82`) and the scope `sign_in_peer` (`:101`). ADR-0040 sends the key sets through the providers adapter's template. This plan says how: the files, the types, the order, the tests. "Refinements of the spec" says where the code or the providers made a statement of the spec wrong or incomplete.

The table is there already. `migrations/20261213141202_create_identity.sql` creates `barras.user_identities` with the providers `apple` and `google` in its CHECK, unique by provider and subject. So BAR-16 adds no migration.

## How the work runs

- **One pull request**, `feat/BAR-16-apple-and-google-sign-in`, from `develop` at the merge of BAR-17 (`2ea95f4`). It is green alone under `just verify` and `just test-int`.
- **The spike is done**, in a scratch folder outside the repository, and nothing of it is committed. Its results are in "Settled points".
- **One task at a time, test first.** Each task's tests are written and seen to fail before its code (`ub-mode`). Errors are asserted by `code`, never by message (ADR-0017).
- **Every commit compiles:** `cargo check --workspace --all-targets` passes after it. A port gains a method only in a task that gives every implementor that method.
- **Docs move with the code.** The pull request fixes every line that it makes false in `CLAUDE.md`, the glossary, identity's `README.md` and the BAR-14 spec. Each task names its lines.
- **No new ADR.** Every decision below fits ADR-0038 and ADR-0039's "Apple and Google (BAR-16)". Q1's answer amends ADR-0039 `:82`, still `Proposed`, as Q1 says.
- **The card** went to `EN PROCESO` when this plan started, and goes to `EN PRUEBA` when the branch is pushed (ADR-0025).

## Owner's question

**Q1. Which Google addresses count as verified?** The owner chose B on 2026-12-15.

Google's guide to verifying its ID tokens says that Google is authoritative for an address only in two cases:
- the address ends in `@gmail.com`;
- `email_verified` is true and the token carries `hd`, a Workspace account. An empty `hd` names no domain, so it counts as none.

For any other address, such as an Outlook address on a Google account, `email_verified` says only that the address was proven once, when the account was made. Someone who held the address then, and has lost it since, still gets tokens that say verified.
- With such a token, they would be linked to the user who holds that address today, and would read that person's data.
- If no user holds it yet, they would create one under that address. The address's later holder, signing in with the email code, would land in their user.

| | A Google address counts as verified | Effect |
| --- | --- | --- |
| A, as written | whenever `email_verified` is true (ADR-0039 `:82`) | No extra rule. Both cases above stay open |
| **B, chosen** | only when Google is authoritative for it: `@gmail.com`, or `email_verified` with `hd` | Closes both cases. The cost: a person whose Google account is on another provider's address can never use the Google button, since nothing ever links their subject. They get 403 `EMAIL_NOT_VERIFIED` and sign in with the email code, or with Apple. The answer is the same whether or not a user holds the address, so it tells nobody whether the address has a user |

- **Apple keeps ADR-0039's rule under either answer.** Its relay address is a fresh address of its own. A real address on an Apple Account can lapse the same way, and Apple gives no `hd` to tell, so that residual risk is accepted.
- **Why B needs no new ADR.** ADR-0038 says "the same verified email links to one user" (`docs/adr/0038-sign-in-without-passwords.md:25`), and B only says what "verified" means for Google, in Google's own words. ADR-0039's linking bullet (`:82`) gains that sentence in this pull request; ADR-0039 is still `Proposed`, so it is amended rather than superseded.
- **Where the rule lives.** The rule is identity's, in the domain (`ProviderIdentity::linkable_email`). The crypto adapter hands over the claims and decides nothing about them.

## Refinements of the spec

**R1. The nonce's form (§3.6 `:132`, §10 `:361`).**
- The server draws 32 random bytes and answers them as base64url without padding: 43 characters, `nonce` in `{ nonce, expiresAt }`.
- The server's rule: the token's `nonce` claim must equal the lower-case hex SHA-256 of the raw nonce that the body carries.
- So the app hands the provider that digest, and sends the raw nonce in the body. OpenID Connect Core 1.0 (§2, the `nonce` claim) has the provider copy the value from the authentication request into the ID token unchanged.
- Whether each library of the app passes the string as given is checked in BAR-18, where the libraries are chosen.
- So the token carries no value that the body repeats, and no token taken from another sign-in carries a live nonce's digest.

**R2. The nonce needs no Lua script (§4 `:261`).**
- The nonce is kept at `barras:auth:nonce:{digest}` with `SET … NX PX 600000`. A single `DEL` consumes it, and its reply of 1 says it was live.
- Each step is one command, which Valkey runs whole, so two requests with one nonce cannot both consume it. A script adds nothing. The code's challenge keeps its scripts.

**R3. The key sets' URLs are variables (§5).**
- `API_APPLE_KEYS_URL` and `API_GOOGLE_KEYS_URL` are required and not secret. `.env.example` gives the providers' real URLs, which work on a developer machine.
- Without them, a process test of `barras-api` would fetch Apple's and Google's key sets, and no test reaches an outside system (`CLAUDE.md:529`). The process tests set both to a closed port on `127.0.0.1`, as they do for `API_SMTP_URL` (`apps/api/tests/e2e_process.rs:102-105`).
- The providers' template accepts `http` on a loopback host alone (ADR-0035), so a deployed value is `https`.
- `infra/staging/main.tf` sets both as literals in the api task's `environment` (`:87-95`). The audiences take two variables in `infra/staging/variables.tf`, as `email_from` does (`:43-50`), and `infra/README.md:71-82` gains their `TF_VAR_` lines.

**R4. `IDENTITY_UNAVAILABLE` on Apple and Google (§3.11 `:198`).**
- The sign-in writes to Postgres, so a database that is down answers 503 `IDENTITY_UNAVAILABLE`, as the email code's verify does (`crates/adapters/http/src/identity/routes.rs:55-66`).
- `POST /auth/nonce` stores in Valkey alone, so it keeps §3.11's `RATE_LIMITED` and `SIGN_IN_UNAVAILABLE`. Its draw can fail as the email code's does, `IDENTITY_UNAVAILABLE` from `SecretSource`, so it lists that code too, as `POST /auth/email/code` does (`routes.rs:44-54`). It takes no body, so it has no `VALIDATION_FAILED`.

**R5. `EMAIL_NOT_VERIFIED` only when the subject is unknown (§3.6 `:137`, ADR-0039 `:82`).**
- The provider's subject finds its user first, whatever the token says of the email.
- The email counts only to link or to create. So a token whose subject is linked signs in even when its email is absent, which Apple's later tokens may be.
- A token with no email, or an email identity cannot read (`EmailAddress::parse`), counts as not verified. So does a Google address that Q1's answer leaves out.

**R6. What each step spends (§3.6 `:134`, "which the check consumes").** `SignInWithProvider` runs in this order:
1. The limit, `sign_in_peer`.
2. The consent: its version must be the current one, or `CONSENT_OUTDATED`.
3. A refresh token is drawn.
4. The clock is read once: the token's expiry, the session's start and the access token's are judged at that time.
5. The ID token is verified against the key set held in memory:
   - a provider whose set has not loaded answers `SIGN_IN_UNAVAILABLE`;
   - any other failure answers `ID_TOKEN_INVALID`.
6. The nonce is consumed: one that is not live answers `ID_TOKEN_INVALID`.
7. The sign-in's one step in Postgres, which links, creates or refuses as R5 and Q1 say, records the consent, and starts the session.
8. The access token is issued.

Every read that can fail comes before the nonce is spent, as `VerifyEmailCode` does (`crates/modules/identity/src/application/verify_email_code.rs:57-91`; BAR-15 plan R25). A token that fails leaves its nonce live until it expires. That is harmless, since only a token that carries the nonce's digest can spend it.

**R7. How the key sets refresh (§3.6 `:135`).**
- Each provider's set is fetched at start, then every 6 hours. A fetch that fails before the first load is tried again a minute later, until one succeeds. A fetch that fails after it leaves the set it had in place.
- A token whose `kid` the set lacks answers `ID_TOKEN_INVALID` and nudges the refresher. The refresher fetches at most once a minute per provider, counting every fetch, so a run of such tokens costs one fetch a minute.
- A fetched set replaces the old one whole. `Cache-Control` is not read: 6 hours is the spec's, and is shorter than either provider's rotation.
- Every fetch runs in the refresher's task, never on a request's path.

**R8. A key the verifier cannot use is skipped, not the set refused.**
- A key counts only when its `kty` is `RSA`, its `alg` is `RS256` or absent, its `use` is `sig` or absent, and it has a `kid`, an `n` and an `e`.
- Any other key is left out. A set in which no key counts is a failed fetch.
- So a provider that adds a new kind of key beside its RSA keys does not stop sign-in.

**R9. The bodies (§3.11 `:198`).**
- `idToken` is 1 to 8,192 characters.
- `nonce` is 43 characters of the base64url alphabet.
- `consentVersion` follows the rule of the email code's verify.
- A body that breaks a rule answers 422 `VALIDATION_FAILED`, the field named.

## Settled points

**S1. The spike.** jsonwebtoken 12.0.0 with `rust_crypto` is the workspace's (`Cargo.toml:64`). Against Apple's real key set (3 keys) and Google's (2 keys), all RSA and RS256:
- both parse as `JwkSet`;
- a set that holds keys of other kinds (OKP Ed448, RSA with an unknown `alg`, an unknown `kty`, EC P-521) still parses with its RSA keys;
- an RS256 token verifies with the issuer, the audience, a leeway of 60 s and the required claims `exp`, `iss`, `aud`, `sub`;
- a wrong audience is refused, and so is an HS256 token signed with the public key as its secret;
- a token 61 s past its `exp` is refused, and one 59 s past it passes;
- a verification takes about 1 ms.

Apple answers its set as `application/json;charset=UTF-8` with `no-store`; Google with a `max-age` of about 5 hours. `ProviderClient` does not read the content type (`crates/adapters/providers/src/client.rs:147-166`), so both decode.

**S2. The checks** (§10 `:366`):
- RS256 alone: `Validation::algorithms` holds it alone, and a key is built with `DecodingKey::from_rsa_components` from `n` and `e`.
- Leeway 60 s on `exp`, judged by the adapter itself:
  - jsonwebtoken would read the system's clock, so its own check is off (`validate_exp = false`), as for the access tokens (`crates/adapters/crypto/src/access_tokens.rs:49-56`, `:118`);
  - the adapter refuses a token once more than 60 s have passed since its `exp`, at the time the use case read (R6);
  - this is the rule the spike saw jsonwebtoken apply: 59 s past passed and 61 s past was refused.
- Required claims: `exp`, `iss`, `aud`, `sub`. The `nonce` claim is compared by the crypto adapter itself (ADR-0039 `:80`), and a token without one is refused. An empty `sub` is refused too: it would name no one, and every such token would share it.

**S3. The issuers and the key sets' URLs.**

| Provider | Issuers accepted | Key set |
| --- | --- | --- |
| Apple | `https://appleid.apple.com` | `https://appleid.apple.com/auth/keys` |
| Google | `https://accounts.google.com`, `accounts.google.com` | `https://www.googleapis.com/oauth2/v3/certs` |

**S4. The claims read.**
- `sub` becomes the identity's subject.
- `email` and `email_verified` are read; Apple's `email_verified` may be the string `"true"` or a boolean, and both are read.
- `hd` is read and handed over, for Q1's rule in the domain.
- Nothing else is kept, and the token itself is never stored or logged.

**S5. Test keys.**
- The crypto adapter's `testing` gains a fixed RSA-2048 key. Two reasons it is not drawn per test: an RSA key cannot be drawn with `ring`, and drawing one with the `rsa` crate takes seconds in a debug build.
- It is committed as PKCS#1 DER bytes, never as PEM. The spike signed with `EncodingKey::from_rsa_der` on PKCS#1 DER under `rust_crypto`, and verified with `DecodingKey::from_rsa_components`. The same key as PKCS#8 DER failed to sign.
- It signs only tests' tokens. No deployed verifier can accept it, since a deployed verifier holds only keys fetched from the configured URLs.
- `.env.example`'s keys are refused outside `local` (BAR-15 plan R12); this key is in no environment at all.

**S6. Nothing new to install.**
- No new crate: the key sets decode with `serde`, verify with `jsonwebtoken`, and are fetched with the providers' `reqwest`.
- No new OpenTofu provider (§10 `:364`): traffic out is open already (`infra/modules/network/main.tf:177-188`).
- No migration, no new permission: the three routes are public.

**S7. The user agent and the metrics.**
- The key sets go out as `barras-api/<version>` (§3.3, spec `:102`).
- They are counted under the providers' metrics, which `barras-api` registers already for its mail server (`apps/api/src/lib.rs:205-206`), as `apple_keys` and `google_keys`.

## Tasks

### Task 1: the domain and the nonce in identity

**Files:**
- `crates/modules/identity/src/domain/`:
  - `provider.rs`: `Provider { Apple, Google }`, with its stored name.
  - `nonce.rs`: `Nonce`, 43 characters of base64url, its constructor returning `NotANonce`.
  - `digests.rs`: adds `NonceDigest`, the lower-case hex SHA-256.
  - `id_token.rs`: `IdToken`, 1 to 8,192 characters, and `NotAnIdToken`.
  - `provider_identity.rs`: `ProviderIdentity { provider, subject, email, email_verified, hosted_domain }`, the claims as the token gave them. Its method `linkable_email()` applies R5 and Q1's answer.
- `domain/errors.rs`: `IdTokenInvalid` (`ID_TOKEN_INVALID`, `Unauthenticated`) and `EmailNotVerified` (`EMAIL_NOT_VERIFIED`, `Forbidden`). The doc of `SignInUnavailable` (`:33`) already says "a key set has not loaded".
- `ports/`:
  - `nonce_store.rs`: `NonceStore`, with `store(&NonceDigest, Duration)` and `consume(&NonceDigest) -> bool`.
  - `id_token_verifier.rs`: `IdTokenVerifier`, synchronous:
    `verify(Provider, &IdToken, &NonceDigest, OffsetDateTime) -> Result<ProviderIdentity, IdentityError>`.
  - `Digester::nonce` (`digester.rs:10`).
  - `SecretSource::nonce` (`secret_source.rs:8`).
  - `SignInLimits::sign_in(peer)` (`sign_in_limits.rs:13`).
- `application/issue_nonce.rs`: `IssueNonce`, which runs the limit, then draws, digests and stores the nonce, and answers `{ nonce, expires_at }`, 10 minutes on.
- `testing.rs`: `FakeNonces`, `FakeVerifier`, which answers what a test sets, and the new methods of `FakeSecrets`, `FakeDigester` (`:474`) and `FakeLimits` (`:409`).
- The implementors of the three ports that grow, so that the commit compiles:
  - `crates/adapters/crypto/src/secrets.rs` draws the nonce (`:49`) and digests it (`:66`).
  - `crates/adapters/redis/src/identity/sign_in_limits.rs` adds the scope `sign_in_peer`, 60 a minute, beside `verify_peer` (`:25`).
  - `apps/api/src/identity.rs`: `Unwired` answers each new method as it answers the others.

**Tests:**
- Each type's constructor, accepted and refused.
- `NonceDigest` against a vector computed by hand.
- `linkable_email()` for each provider:
  - with the email absent, unreadable, unverified and verified;
  - for Google under Q1's B, also a verified `@gmail.com` address, a verified address with `hd`, and a verified address of another provider without `hd`;
  - the domain judged on the canonical address: `USER@GMAIL.COM` counts, while `notgmail.com` and `gmail.com.example` do not.
- `IssueNonce`:
  - the limit refuses first and stores nothing;
  - Valkey down answers `SIGN_IN_UNAVAILABLE`;
  - the stored digest is the nonce's;
  - the expiry is 10 minutes after the clock's time.
- The crypto adapter: a nonce is 43 characters that `Nonce` accepts, and two are never equal.
- The Valkey adapter: `sign_in_peer`'s limit is the spec's, in `the_limits_are_those_of_the_spec`, and its scope is one the limiter takes.

**Commit:** `feat(BAR-16): add the nonce and the provider identity to identity`.

### Task 2: the sign-in's step in Postgres, and `SignInWithProvider`

**Files:**
- `crates/modules/identity/src/domain/linking.rs`: `linking::decide(by_subject, linkable_email, by_email) -> Linking`, pure, with the variants `SignIn(user)`, `Link(user)`, `Create(email)` and `Refuse`. `Refuse` becomes `EmailNotVerified`.
- `ports/account_store.rs`: `AccountStore::sign_in_with_provider(&ProviderIdentity, ConsentVersion, TokenHash, OffsetDateTime) -> Result<SignedUpOrIn, IdentityError>`, one step.
- `crates/adapters/postgres/src/identity/account_repository.rs` implements it in one transaction, as `sign_up_or_in` does (`:39-57`):
  1. the user of `(provider, subject)`;
  2. without one, the user of the linkable email;
  3. `linking::decide`;
  4. then, as decided: the identity inserted with `ON CONFLICT (provider, subject) DO NOTHING`, or the user and the identity created, re-read on a conflict as `email_user` does (`:82`). After either insert the identity's user is read again, so that the session starts for the user the identity names, whichever request wrote it;
  - `Refuse` ends the transaction before any write.
  5. `record_acceptance` (`:142`), `start_session` and `read_account` (`:163`).
- `testing.rs`: `FakeDatabase` (`:178`, its `AccountStore` at `:202`) gains the same step, deciding through `linking::decide`.
- `apps/api/src/identity.rs:182`: `Unwired`'s `AccountStore` answers the new method as it answers the others, so that the commit compiles.
- `application/sign_in_with_provider.rs`: `SignInWithProvider`, in R6's order, answering `SignedIn` (`domain/sign_in.rs`).
- `.sqlx/`, from `just db-prepare`.

**Tests:**
- `linking::decide`, every branch.
- `SignInWithProvider` with the fakes, one test per step of R6:
  - the limit refuses before anything is read;
  - an outdated consent spends no nonce;
  - a set not loaded answers `SIGN_IN_UNAVAILABLE` and spends no nonce;
  - a refused token answers `ID_TOKEN_INVALID` and spends no nonce;
  - a nonce spent once answers `ID_TOKEN_INVALID` the second time;
  - the subject's user signs in with no email;
  - a linkable email links;
  - no linkable email and an unknown subject answers `EMAIL_NOT_VERIFIED`, whether or not a user holds the address, and creates nothing;
  - a new user is created on Lite with the consent recorded;
  - Postgres down answers `IDENTITY_UNAVAILABLE`.
- `crates/adapters/postgres/tests/int_identity.rs`:
  - the subject signs in twice to one user and two sessions;
  - an email user gains an Apple identity and stays one user;
  - two concurrent first sign-ins of one subject make one user;
  - concurrent first sign-ins of Apple and Google with one linkable email make one user with two identities, and neither answers an error;
  - an unknown subject with no linkable email answers `EMAIL_NOT_VERIFIED`, and leaves no user, identity, consent or session row, both when a user holds the address and when none does;
  - an Apple relay address makes a user of its own;
  - the mappers round trip `user_identities`' provider.

**Commit:** `feat(BAR-16): sign in with a provider identity in one step`.

### Task 3: the nonces in Valkey

**Files:**
- `crates/adapters/redis/src/identity/nonces.rs`: `ValkeyNonces`, with `SET … NX PX` and `DEL` at `barras:auth:nonce:{digest}` (R2). Every `ValkeyError` maps to `SIGN_IN_UNAVAILABLE` through `unavailable` (`code_challenges.rs:166`).
- `crates/adapters/redis/src/client.rs`: `Valkey::nonces()`, beside `code_challenges()` (`:73`).
- `crates/adapters/redis/src/lib.rs:67`: the export.

**Tests:**
- `crates/adapters/redis/tests/int_identity.rs`:
  - a stored nonce is consumed once, and the second time answers false;
  - its time to live is 10 minutes;
  - 20 concurrent consumes of one nonce see exactly one true;
  - a paused Valkey answers `SIGN_IN_UNAVAILABLE` within a second.

**Docs:**
- `docs/specs/BAR-14-sign-up-and-sign-in.md:261`: the nonce takes no Lua script (R2).

**Commit:** `feat(BAR-16): keep the nonces in valkey`.

### Task 4: the key sets in the providers adapter

**Files:**
- `crates/adapters/providers/src/key_sets.rs`: `KeySetSource`, one provider of the template for each of `KeySetSource::apple(url, …)` and `KeySetSource::google(url, …)`, named `apple_keys` and `google_keys`, each with its `Attribution`. It is built as `SampleProvider` is (`sample.rs:35-46`), and `fetch()` answers `PublishedKeys`: each key's `kty`, `kid`, `alg`, `use`, `n` and `e` as optional strings, any other member ignored. Its `Debug` names the host alone.
- `crates/adapters/providers/src/lib.rs:41-47`: the exports.
- `crates/adapters/providers/tests/fixtures/apple_keys/` and `google_keys/`:
  - each provider's real set, captured by hand, with its `origin`;
  - a set with foreign keys beside the RSA ones;
  - a 5xx then a success;
  - a body that is not a key set.

**Tests:** in `src/tests/key_sets.rs`, against `RecordedSource`:
- each real set reads whole;
- the foreign keys come through for the crypto adapter to skip;
- a 5xx is tried again;
- a body that is not a key set is `PROVIDER_UNEXPECTED_RESPONSE`;
- an `http` URL on another host is refused when the provider is built.

**Commit:** `feat(BAR-16): fetch the key sets of apple and google`.

### Task 5: the ID tokens in the crypto adapter

**Files:**
- `crates/adapters/crypto/src/id_tokens.rs`: `IdTokens`, identity's `IdTokenVerifier`.
  - One key ring per provider, behind a lock, empty until its first load.
  - `load(Provider, impl IntoIterator<Item = PublishedKey>) -> Result<usize, NoUsableKey>` keeps R8's keys and replaces the ring whole.
  - `verify` reads the header's `kid`, picks the key, and checks S2's rules, S3's issuers and the provider's audiences, given at `new`. It compares the `nonce` claim with the digest, and maps S4's claims into `ProviderIdentity` as given.
  - An unknown `kid` calls the `KeyMissing` port, which the adapter declares, with the provider.
- `PublishedKey` is the crypto adapter's own type: the adapters do not see each other's, and `apps/api` maps one into the other.
- `crates/adapters/crypto/src/testing.rs`:
  - `TestKeys` (`:19`) gains the fixed RSA key of S5, its `PublishedKey`, and `sign_id_token(claims)`;
  - `sign_claims` (`:40`) stays for malformed headers.
- `crates/adapters/crypto/src/lib.rs:16-21`: the exports.

**Tests:** in `src/tests/id_tokens.rs`:
- a token signed with the test key passes;
- at 60 s past its `exp` a token passes, and at 61 s it is `ID_TOKEN_INVALID`, judged at the time handed in and not the system's;
- each claim wrong in turn is `ID_TOKEN_INVALID`: issuer, audience, nonce, a missing or empty `sub`, a missing `nonce`;
- a token whose `alg` is HS256, `none` or ES256 is `ID_TOKEN_INVALID`;
- an unknown `kid` is `ID_TOKEN_INVALID` and calls `KeyMissing` once;
- an empty ring is `SIGN_IN_UNAVAILABLE`;
- foreign keys are skipped, and a set of foreign keys alone is `NoUsableKey`;
- Apple's string `email_verified` reads as true;
- `hd` comes through as given, and is absent when the token has none.

**Commit:** `feat(BAR-16): verify apple and google id tokens`.

### Task 6: the key sets in `barras-api`

**Files:**
- `apps/api/src/config.rs`:
  - `ApiConfig` (`:51`) and `VARIABLES` (`:84-98`) gain `API_APPLE_AUDIENCES`, `API_GOOGLE_AUDIENCES`, `API_APPLE_KEYS_URL` and `API_GOOGLE_KEYS_URL`;
  - each audience list is one or more values separated by commas, each 1 to 255 characters of `A-Z a-z 0-9 . _ -`;
  - each URL follows the providers' rule.
- `apps/api/src/key_sets.rs`: `KeySetRefresher`, one task per provider, on R7's schedule.
  - It maps `PublishedKeys` into `PublishedKey` and loads them into `IdTokens`.
  - A failed fetch logs `a key set was not fetched` at `warn`, with the provider and the error's stable code alone.
  - `KeyMissing` is bridged to a `tokio::sync::Notify` per provider.
  - `spawn` and `stop` work as `MailWorker`'s do (`apps/api/src/mail_queue.rs:97`, `:107`). A fetch that `stop` cancels logs nothing, so the log still ends with `shutting down` and `stopped`, as `e2e_process.rs:380` and `e2e_realtime.rs:539` assert.
- `apps/api/src/lib.rs`:
  - `run` (`:173`) builds the two sources and `IdTokens`, from the audiences and the URLs;
  - `listen` (`:239`) spawns the refresher right after it logs `listening` (`:254`), and stops it at the signal, before it logs `shutting down`: a fetch and its retries can outlast the drain, and would log after that line. The sets loaded stay for the requests in flight. A refresher dropped without `stop`, as when a server fails first, ends its tasks too.
  - So a binary that cannot bind fetches nothing, and `listening` stays the first line of the log, which `e2e_process.rs:379` asserts. Its first fetch fails within a second on a closed port, and could otherwise come first.
  - `IdTokens` reaches the routes in task 7.
- `apps/api/Cargo.toml:59`: the dev-dependency on tokio gains `test-util`, for the paused clock. tokio is left out of hakari's traversal already (`.config/hakari.toml:69-71`), so the generated crate does not change.
- `.env.example`: the four variables, after `API_EMAIL_FROM` (`:33`).
- Every test that starts the binary from `.env.example`'s values sets both URLs to a closed port, since the file's values are the providers' real URLs:
  - `apps/api/tests/e2e_process.rs:94-106`, `with_database`;
  - `apps/api/tests/e2e_identity.rs:388`;
  - `apps/api/tests/e2e_realtime.rs:410`;
  - `apps/api/tests/e2e_tls.rs:71`.
- `infra/staging/main.tf` (`:87-95`), `infra/staging/variables.tf` and `infra/README.md:71-82`, as R3 says.

**Tests:**
- `apps/api/src/key_sets.rs`, on tokio's paused clock, with a fake source:
  - the first fetch runs at start;
  - a failure is tried again each minute until a load;
  - a load is refreshed after 6 hours;
  - a failure after a load keeps the set;
  - nudges within a minute make one fetch;
  - `stop` ends the task during a fetch.
- `apps/api/tests/e2e_process.rs`:
  - an empty environment names the four variables (`:156`);
  - an audience list or a URL that breaks its rule stops the binary, named;
  - with both URLs at a closed port, the binary starts, serves, and logs `a key set was not fetched` once for each provider, after `listening`;
  - the tests that read the log (`:340`, `:366`, `:411`) pass unchanged.
- `apps/api/tests/e2e_openapi.rs`: the `.env.example` check (`:107-111`) passes both ways.

**Docs:**
- `CLAUDE.md`:
  - `:146-147`, the providers' layout, which names the key sets;
  - `:151`, the crypto adapter verifies the ID tokens;
  - `:484`, the four variables;
  - `:529`, no test reaches Apple or Google.
- `docs/specs/BAR-14-sign-up-and-sign-in.md` §5 (`:282-283`): two rows for the URLs beside the audiences' (R3).
- `docs/glossary.md`: a new term, "key set", beside "ID token" (`:105`).

**Commit:** `feat(BAR-16): load the key sets of apple and google in barras-api`.

### Task 7: the routes

**Files:**
- `crates/adapters/http/src/identity/routes.rs`:
  - `IdentityUseCases` (`:28`) gains `issue_nonce` and `sign_in_with_provider`;
  - `identity_routes` (`:41-97`) gains `POST /api/v1/auth/nonce`, `POST /api/v1/auth/apple` and `POST /api/v1/auth/google`, all `Access::public()`, with §3.11's codes and R4's;
  - the handlers take the client's address as the verify handler does (`:203`).
- `crates/adapters/http/src/identity/dto/`: `nonce.rs` (`{ nonce, expiresAt }`) and `provider_sign_in.rs` (`{ idToken, nonce, consentVersion }`, R9). The answer reuses `signed_in.rs`.
- `crates/adapters/http/src/tests/identity.rs:109`: the adapter's own tests build the two new use cases on the fakes.
- `apps/api/src/identity.rs`:
  - `IdentityPorts` (`:36`) gains `nonces` and `id_tokens`;
  - `wire` (`:57`) takes `Arc<IdTokens>`, and `run` (`apps/api/src/lib.rs:196`) hands it the one that task 6 built;
  - `Unwired` implements `NonceStore` and `IdTokenVerifier`, and `offline()` (`:82`) gives it for both;
  - `use_cases` (`:104`) builds the two new use cases.
- `apps/api/tests/e2e_identity.rs:78`: the in-process wiring hands `wire` an `IdTokens` loaded with the test key.
- `openapi.json`, from `just openapi`.

**Tests:**
- `apps/api/tests/e2e_identity.rs`, on the app `build_app` wires, with Postgres and Valkey containers, and `IdTokens` loaded with the test key:
  - a nonce, then an Apple token that carries its digest, signs up a new user and answers 200 with both tokens;
  - the same subject on Google is another identity;
  - a Google token with `hd`, for the email of a user signed up by code, links to that user, and `GET /me` shows one user;
  - a verified Google address that is not `@gmail.com` and has no `hd` answers 403 `EMAIL_NOT_VERIFIED`, both when a user holds it and when none does, and creates nothing;
  - a replayed nonce answers 401 `ID_TOKEN_INVALID` with `WWW-Authenticate`;
  - a token signed by another key answers 401;
  - an outdated consent answers 409;
  - an unverified email answers 403 `EMAIL_NOT_VERIFIED`;
  - a body that breaks R9 answers 422 naming its field;
  - 61 nonces in a minute from one address answer 429 with `Retry-After`;
  - an `IdTokens` with no set loaded answers 503 `SIGN_IN_UNAVAILABLE`.
- `apps/api/tests/e2e_identity.rs`, the binary as a process, beside the email code's test (`:388`):
  - both URLs point at one `RecordedSource`, at two paths, one exchange each. The test writes the recording and its body into `CARGO_TARGET_TMPDIR` from `TestKeys`' published key, its origin saying so, so that no committed file can drift from the key;
  - the test asks for a nonce, then tries the Apple sign-in again while it answers 503 `SIGN_IN_UNAVAILABLE`, until the first fetch has landed, within a deadline; then the same for Google;
  - then a token of each provider, signed with the test key, signs in, and the source has answered both exchanges.
- `TestClient`'s guard checks every code and status against the document.

**Docs:**
- `crates/modules/identity/README.md`:
  - `:5-6`, which says Apple and Google come in BAR-16;
  - the routes' table (`:18-26`);
  - the use cases (`:32-51`);
  - the ports' table (`:55-65`);
  - the errors (`:72-75`).
- `docs/specs/BAR-14-sign-up-and-sign-in.md`:
  - `:137`, the linking rule (R5, Q1);
  - `:197-198`, `IDENTITY_UNAVAILABLE` on the nonce, Apple and Google (R4).
  - `:132` stays: it leaves the nonce's form to this plan, which R1 fixes.
- `CLAUDE.md`:
  - `:372`, the linking rule (R5, Q1);
  - `:405` and `:412`, the nonces in Valkey and the scope `sign_in_peer`;
  - `:466`, `IdentityPorts::wire` takes `IdTokens`.
- `docs/adr/0039-identity-consent-codes-tokens-sessions-and-access.md:82`: Q1's B, in Google's own words.

**Commit:** `feat(BAR-16): serve apple and google sign-in`.

### Task 8: the gate

The gate of BAR-17's task 5:
1. `just verify` and `just test-int` pass.
2. `just quality` runs on the paths of the change.
3. One code review and one security audit run, on a `git archive` copy.
4. A check by hand:
   - `just dev` fetches both real key sets, and the log shows no `a key set was not fetched`;
   - `POST /auth/nonce` answers a nonce;
   - `POST /auth/apple` with a made-up token answers 401 `ID_TOKEN_INVALID`.
5. The `pr` skill writes the description, and `cargo xtask check-pr` passes on it.
6. The branch is pushed, and the card moves to `EN PRUEBA`.

## Carried to later cards

| Point | Where it is closed |
| --- | --- |
| A real sign-in end to end needs the owner's Apple Developer Program membership, the bundle id, and Google's client ids (§3.14 `:249`). Until then, staging's audiences are placeholders, and only the tests' key signs in. | BAR-18, where the app first signs in; the owner sets `TF_VAR_apple_audiences` and `TF_VAR_google_audiences` |
| The common Google sign-in library for React Native documents the nonce in its paid version alone. Whether the app pays for it, or uses another library that passes R1's digest unchanged, is a decision of the app, checked against R1's rule. | BAR-18 |
| The screen that says Apple's relay address makes another user (§3.6 `:138`). | BAR-18 |
| Whether a key set is held is seen only in the logs and the 503s; readiness does not show it. | No card yet; noted on BAR-18's card for staging's first real sign-in |

## Merge Danger

- **Four new required variables.** `barras-api` refuses to start without `API_APPLE_AUDIENCES`, `API_GOOGLE_AUDIENCES`, `API_APPLE_KEYS_URL` and `API_GOOGLE_KEYS_URL`.
  - Every local `.env` needs them: copy the four lines of `.env.example`.
  - Staging needs `TF_VAR_apple_audiences` and `TF_VAR_google_audiences` set, and `infra/staging` applied, before the deploy of this merge. Otherwise the new tasks stop at start, while the old ones keep serving.
- **The contract grows.** `openapi.json` gains three routes and two codes. No route changes. No app reads them yet: the frontend's work starts at BAR-7.
- **`barras-api` calls out to Apple and Google** at start and every 6 hours. A key set that cannot be fetched leaves those sign-ins answering 503. The email code and everything else keep working.
- **No migration**, and the tokens' claims do not change.
