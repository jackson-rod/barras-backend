# BAR-28: passkeys, sessions, consents and security events, implementation plan

Date: 2026-12-20. Spec: [BAR-97 spec](../specs/BAR-97-menu-and-profile.md), approved.

The spec says what BAR-28 builds (§3.22, point 1):

- The session in the principal, and the check that the session asking for a sensitive change is still live (§3.4; ADR-0047).
- A person's passkeys: the list, the removal, the device's name, and the email that says one was added (§3.5).
- A person's sessions: the list, closing one, closing every other one, and the device's name (§3.6).
- The two security events and their count (§3.7; ADR-0046).
- The consents a person gave (§3.8).
- The trail's line for a removed passkey (§3.11).
- Home's period in the settings (§3.13).
- The routes of §3.19 and the tables of §3.21 that belong to these, the two codes of §3.20, the tests of §6 that touch them, and the docs of §8.

The deletion of the account is BAR-112's, and the notifications are BAR-31's: no job, no `deletionDueAt`, no change to a foreign key and no new variable here.

What §10 leaves to the plan and this plan settles: the text of the email (S6) and the type names in `openapi.json` (S10).

The ADRs that bind it: ADR-0046 and ADR-0047, both accepted; ADR-0003 (ports, and no logging in a module), ADR-0005 and ADR-0006 (codes), ADR-0007 and ADR-0030 (SQL, migrations), ADR-0039 (a step that must happen whole is one port method; what can fail is read before what is spent), ADR-0041 (passkeys) and ADR-0042 (fixed codes).

It adds three migrations, seven routes and no variable. No crate enters from crates.io: `apps/api` takes `prometheus`, which four members hold already (S8).

## How the work runs

- **One pull request**, `feat/BAR-28-passkeys-and-sessions`, from `develop` at `bda05b1`. It carries the approval of the spec, its first commit.
- **One task at a time, test first** (`ub-mode`). Errors are asserted by `code`, never by message (ADR-0017).
- **Every commit compiles and passes the hooks.** A query's `.sqlx/` file is committed with it (`just db-prepare`), a route's change of `openapi.json` too (`just openapi`).
- **A port method changes its signature once.** Each change reaches the fakes, `Unwired`, the repository and its tests, so the final signatures are below, under S1 to S5.
- **A migration enters with the repository that writes it and the tests that hold it.**
- **Docs move with the code.** The design, the schema and the glossary came with the spec; the module READMEs and `CLAUDE.md` change here.
- **No new ADR.**
- **The card** is in `EN PROCESO`, and goes to `EN PRUEBA` when the branch is pushed (ADR-0025).

## Refinements of the spec

**R1. Closing a session and deleting a passkey judge the asking session before anything else the store knows.** The spec gives each route its codes and not their order (§3.19). The order is: 403 `RECENT_SIGN_IN_REQUIRED`, which the token alone decides; 401 `SESSION_ENDED`; then the 404 or the 409. So a session that was closed learns nothing about what the account still holds. A test pins it for each checked write.

**R2. The end of a passkey's registration holds its place in the queue after the recent sign-in and before the ceremony.** The order is: recent sign-in, the place, the ceremony, the answer's check, the store. A queue that is full answers `SIGN_IN_UNAVAILABLE` with the ceremony still usable, as §3.5 asks. A session found ended by the store has spent its ceremony: that person signs in again and starts over, so nothing is lost that they could have used.

**R3. The log line of an email that is not sent names every email, not the code's alone.** Today it is `a code email was not sent`. The queue now takes two kinds, so the line becomes `an email was not sent`, with `email`, a fixed code of the kind (`sign_in_code`, `passkey_added`), beside the failure's `code`. An alarm on the old text must follow it; none exists yet.

**R4. `GET /api/v1/me` answers `SESSION_ENDED` only when the account is gone.** The query that reads an account finds no row in two cases: no user, or a user who accepted no consent. The second is a damaged row and stays an outage, as today. So when no row comes, `me` asks whether the user exists, a second query that only that case pays. Signing in, refreshing, accepting a consent and saving the name keep answering an outage, as §3.20 says of any other route.

## Settled points

**S1. Two small types carry what several methods would take one by one,** both in `domain/session.rs`:

- `Asker { user: UserId, session: SessionId }`: who asks, and from which session. A handler builds it from the principal; the checked writes take it.
- `NewSession { token: TokenHash, device_name: Option<DeviceName> }`: what a sign-in gives its session. It takes the place of `token` in the three sign-in steps and in `start_session`.

**S2. `SessionStore`.** `rotate` answers `Refreshed`: `Rotated(Rotated)`, `Refused`, or `Reused(SessionId)`, the session that this very presentation ended. Three methods enter:

- `live(user, now, lifetimes) -> Vec<LiveSession>`: last used first, then by id, at most 50.
- `close(asker, session, now, lifetimes) -> ()`.
- `close_others(asker, now, lifetimes) -> u64`: how many it closed.

**S3. `PasskeyStore`.**

- `held(user) -> Vec<HeldPasskey>`: oldest first, with the name, the creation and the last use.
- `register(asker, passkey, device_name, now, lifetimes) -> Registration`: the passkey registered and the address of its person, read from the row that the step locks already. A read of its own after the ceremony could fail and lose the email.
- `remove(asker, passkey, now, lifetimes) -> ()`.
- `sign_in` takes a `NewSession`.

**S4. `AccountStore` gains `consents(user) -> Vec<AcceptedConsent>`:** version, text, acceptance and whether it is the current one, newest acceptance first. `PasskeyVerifier::finish_sign_in` answers `PasskeyCheck`: `Verified(Option<PasskeyRecord>)` or `CounterRefused`. Neither event is an `IdentityError`: an error's code is public, and §3.20 adds only two. The use case reports the event, then answers the error it answers today.

**S5. Three ports change or enter.**

- `CodeMailer` becomes `IdentityMailer`, and its `QueuePlace::fill` takes an `IdentityEmail`: the address, the subject, the text and the kind, made by `IdentityEmail::code` or `IdentityEmail::passkey_added`. `CodeEmail` goes away.
- `SecurityEvents::report(SecurityEvent)`, with `RefreshTokenReused { session }` and `PasskeyCounterRefused { passkey }`.
- `DeletionTrail::record(DeletionFact)`, with `PasskeyRemoved { user, passkey }`. BAR-112 adds its three facts.

The last two are synchronous and answer nothing, so they cannot fail a request.

**S6. The email about a new passkey,** in Spanish as the code's, its date and time in Bogotá. It never quotes the device's name, which its sender chose.

> Asunto: Se agregó una passkey a tu cuenta de Barras
>
> Hola:
>
> Se agregó una passkey a tu cuenta de Barras el 20 de diciembre de 2026 a las 15:04, hora de Colombia. Con ella se puede entrar a tu cuenta.
>
> Si fuiste tú, no tienes que hacer nada.
>
> Si no fuiste tú, entra a Barras, elimina esa passkey y cierra tus otras sesiones.

**S7. One rule says which sessions are live.** `Session::ended` decides under a lock, for the session that asks and the one to close. The list and `close_others` need it in SQL, so `SessionLifetimes::live_after(now)` gives the two instants that they bind, and a session is live while it was used and started after them. A domain test holds both forms equal at each boundary, and an `int_` test does the same for each query.

**S8. `security_events_total` is registered in the HTTP adapter's registry** by `apps/api/src/security_events.rs`, which takes `prometheus` from the workspace. Both series start at 0, so that an alarm sees the first event as a rise. The line is `a security event`, at `warn`, with `event` and `id`. The trail's is `a deletion`, at `info`, with `fact`, `user_id` and `passkey_id`, in `apps/api/src/deletion_trail.rs`.

**S9. The locks.** Every checked write goes through one helper of the Postgres adapter, `live_asker`: it locks the person's row `FOR NO KEY UPDATE`, then reads the asking session `FOR UPDATE`, and answers `SessionEnded` when either is missing, when the session is another person's, or when it has ended. `rotate` locks a session alone and never the person after it, and a sign-in's insert takes `FOR KEY SHARE` on the person, which that lock allows; so no two steps wait for each other in a circle. Two checked writes of one person go one after the other.

**S10. The types in `openapi.json`:** `Passkey` and `Passkeys`, `Session` and `Sessions`, `SessionsEnded`, `AcceptedConsent` and `AcceptedConsents`, and the body `SettingsHomePeriod`, beside `SettingsLanguage`. A list is an object with one member, as `Accounts` is.

**S11. These reads use the primary.** The app lists its passkeys or its sessions right after it changes them, and a replica could still show the old ones (ADR-0007).

**S12. The table keeps the whole rule of `DeviceName`,** as `barras.users.name` keeps `PersonName`'s: 1 to 64 characters, no control character, no line separator, no bidirectional control, no white space at either end. Without it, one bad row would fail the list of its person. The CHECK of `revoked_reason` has no name in its migration, so its real one is read from a database before the new migration drops it.

**S13. Home's period follows the language's path,** one `FixedCode` and one route, with `home_period_in_force()` answering `one_day` for a person who never chose.

## Tasks

Each task ends green under `just lint`, `just test` and the `int_` and `e2e_` targets it touches, and is one or two commits.

### Task 1: the session in the principal

**Files:** `crates/kernel/src/{auth,access,id}.rs` and `lib.rs`; `crates/modules/identity/src/domain/session.rs`; `crates/adapters/crypto/src/access_tokens.rs` and its tests; every test that builds a `Principal`.

1. `SessionId` moves to the kernel; identity uses it from there.
2. Red: a token whose `sid` is not a UUID is refused as `UNAUTHENTICATED`, and an accepted one names its session.
3. `Principal` gains `session_id`, read from `sid`. The token does not change.

### Task 2: the device's name

**Files:** Create `domain/device_name.rs` and a migration, `add_device_name_to_sessions_and_passkeys`. Modify `domain/session.rs`, the three sign-in ports and use cases, `testing.rs`, the account, session and passkey repositories, and the four sign-in DTOs.

1. `DeviceName`, by the kernel's `written_name`, at most 64 characters; its error never quotes the value.
2. The migration adds both columns with the CHECK of S12. Two `int_` tests hold the table and the type equal, as the name's do.
3. `NewSession` replaces `token` in the sign-in steps (S1). `deviceName` enters the four bodies: absent or `null` stores `NULL`, and a name that breaks the rule answers `VALIDATION_FAILED` at `deviceName`.
4. A refresh leaves the name as it was.

### Task 3: the sessions

**Files:** Create `application/{list_sessions,close_session,close_other_sessions}.rs`, `dto/{sessions,sessions_ended}.rs` and a migration, `let_a_session_be_closed`. Modify `domain/{session,errors}.rs`, `ports/session_store.rs`, the session repository, `routes.rs` and the wiring.

1. `Revocation::Closed`, stored `closed`. The migration reads the CHECK's real name (S12) and lets in `closed` and `account_deletion`.
2. `SessionLifetimes::live_after` and the test of S7.
3. `live_asker`, with `close` and `close_others` on it (S9). Tests: an ended asker of each kind, another person's session, a person who is gone, the asker's own session, the order of R1, and the sessions past the 50 of the list.
4. Two sessions that close each other at once: one closes, the other answers `SESSION_ENDED`, and neither waits without end.
5. The three routes, with `current` from the principal, and their e2e tests.

### Task 4: the passkeys

**Files:** Create `application/{list_passkeys,remove_passkey}.rs`, `ports/deletion_trail.rs`, `dto/passkeys.rs` and `apps/api/src/deletion_trail.rs`. Modify `domain/{passkey,errors}.rs`, `ports/passkey_store.rs`, `register_passkey.rs`, the passkey repository, `routes.rs` and the wiring.

1. `held` and the list's route.
2. `remove`, with the recent sign-in first, and its route. The trail's line comes after the commit, and never when the step failed. Removing a passkey ends no session.
3. `register` takes the asker and the device's name, and answers the person's address.

### Task 5: the email about a new passkey

**Files:** Create `domain/identity_email.rs`. Modify `ports/code_mailer.rs`, which becomes `ports/identity_mailer.rs`, `request_email_code.rs`, `register_passkey.rs`, `apps/api/src/mail_queue.rs` and its tests, `README.md` and `CLAUDE.md`.

1. `IdentityEmail` with the text of S6; a test reads the date and the time in Bogotá, across midnight UTC.
2. The queue carries any of identity's emails, and its line follows R3.
3. The registration holds its place as R2 says. Tests: a success sends one email; a full queue leaves the ceremony usable; a registration that fails sends none.

### Task 6: the two security events

**Files:** Create `ports/security_events.rs` and `apps/api/src/security_events.rs`. Modify `crates/adapters/crypto/src/passkeys.rs`, `ports/{session_store,passkey_verifier}.rs`, `refresh_session.rs`, `sign_in_with_passkey.rs`, the session repository and the wiring.

1. First, red, in the crypto adapter: a passkey stored with a counter above the one its authenticator presents. If the library does not tell it apart from any other failure, the work stops here, since §3.7 rests on it.
2. `PasskeyCheck` and `Refreshed` (S2, S4). The HTTP answers stay `PASSKEY_INVALID` and `SESSION_ENDED`, and a test says so.
3. The port's implementation (S8): one line and one count per event, and no id in the metric. A reuse is reported once: a second try of the same token finds its session ended.

### Task 7: the consents

**Files:** Create `application/list_consents.rs` and `dto/consents.rs`. Modify `ports/account_store.rs`, the account repository, `testing.rs`, whose catalog must keep every version, `routes.rs` and the wiring.

1. `consents`, with the text that was accepted and not the current one, newest first; `current` agrees with `consentCurrent` of `Me`.
2. The route and its e2e test.

### Task 8: the account that is gone

**Files:** `get_me.rs`, the account repository, `testing.rs`, `routes.rs`.

1. `me` answers `SESSION_ENDED` for a person who is gone, and an outage for one with no consent (R4).
2. An e2e test deletes the person's row and reads the code, the 401 and its `WWW-Authenticate` on `GET /api/v1/me` and on each checked write.

### Task 9: Home's period

**Files:** Create `domain/home_period.rs`, `application/set_home_period.rs`, `dto/home_period.rs` and a migration, `add_home_period_to_user_settings`. Modify the settings store, its repository, `testing.rs`, `dto/{settings,options}.rs`, `routes.rs` and the wiring. It depends on no other task.

### Task 10: the docs and the checks

1. The identity and settings READMEs, `CLAUDE.md`, and the schema and the glossary where the code settled a detail.
2. `just verify`, `just test-int`, and `just quality` on the changed paths. The flows by hand against the local services, the email read in Mailpit.
3. One code review and one security audit over the whole branch.

## Merge Danger

- The three migrations only add: nullable columns, and a CHECK that lets in two values more. The code of `develop` runs on the new schema, so a rollback of the binary needs no rollback of the database.
- Dropping and adding a CHECK locks `barras.sessions` while Postgres reads it, which is short at its size today.
- An access token issued before the deploy carries `sid` already, so nobody signs in again.

## Carried to later cards

- **BAR-112:** the two other checked writes, `account_deletion` as a reason that something writes, the trail's three other facts, its implementation in `barras-ingest`, and `deletionDueAt`.
- **The alarm** on `security_events_total` belongs to the ticket that sets up the alarms of production.
