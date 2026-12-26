# BAR-97: Side menu and profile

Date: 2026-12-20. Status: approved by the owner on 2026-12-20, with every recommendation of §9.

Ticket: BAR-97 (P-05), <https://trello.com/c/Xj86yxXq>. The spec of stage 4 of the [work plan](../backlog/work-plan.md), Side menu and profile. It governs the contract of BAR-28 (P-01), of BAR-112 (P-06) and of the backend part of BAR-31 (P-04). BAR-29 and BAR-30, the app's screens, and the app part of BAR-31 follow it once the stage's designs are ready. Design: [foundation design](2026-11-15-barras-foundation-design.md) §3, §4 and §12; [schema](../schema/barras-schema.md); ADR-0012, ADR-0013, ADR-0015, ADR-0022, ADR-0035, ADR-0038 to ADR-0041. It proposes ADR-0044 to ADR-0047 (§8).

**Call** marks a decision of this spec that the owner did not confirm one by one: approving the spec accepts them.

## 1. Intent

Stages 1 to 3 left a person with an account, a financial profile, settings and a Home. Nothing lets them see or undo any of it: they cannot list their passkeys or their sessions, close a lost phone's session, or delete the account. Apple requires that deletion starts in the app (ADR-0038), and Ley 1581 gives a person the right to ask for it (art. 8 e).

The foundation design had a profile tab and a menu. The stage plan the owner approved makes them one side menu that the person's photo opens, and leaves the settling to this spec (design lines 40, 83 and 86).

This spec settles:

- what the side menu holds and which route feeds each of its items;
- the passkeys and the sessions a person sees and removes;
- how an account is deleted, when, and what little is kept;
- the preferences left over from earlier stages: Home's period and the notifications;
- how a push notification leaves Barras, before any stage has one to send;
- what the menu does not have at first, and why.

After this stage:

- A person sees their passkeys and sessions, removes any of them, and closes every other session in one tap.
- A person deletes their account from the app, has 30 days to change their mind or asks for it 24 hours later, and is told by email.
- The server removes the account's data by itself, and proves the consent it had.
- A phone registers for notifications, a person turns each kind off, and the server honours it.

## 2. Scope

**In** (backend):

- Routes to list and delete passkeys, to list and close sessions, to read the consents given, and to ask for the deletion of the account and cancel it (BAR-28).
- The job that deletes the accounts whose time has come, and the emails around it (BAR-28).
- The setting of Home's period (BAR-28).
- The notification preferences, the push tokens, the port that sends a push and its adapter, and a command that sends one test notification (BAR-31).
- Two security events in the logs and the metrics (BAR-28).

**Out:**

- The app's screens: BAR-29, BAR-30 and the app part of BAR-31.
- What sends a notification: the stages that own prices, trends, news, goals and budgets.
- The plan's screen and the subscription: the billing stage. Reports and reminders, which the wireframe marks as coming soon.
- The time zone: the budgets stage (BAR-96 spec §3.9). A limit on each person's requests: BAR-108.
- The text of the privacy policy and of the consent, and the terms for what is kept: BAR-60.

## 3. Decisions

### 3.1 The side menu, and what feeds it

The menu is the app's. No route returns it: each item reads a route that exists or that this stage adds.

| Item | What feeds it |
| --- | --- |
| Photo and name | `name` of `GET /api/v1/me`; the app draws the initials (§3.3) |
| Mi perfil | `GET /api/v1/me` and the onboarding routes (§3.2) |
| Cuentas y bancos | Capital's accounts (BAR-22 spec) |
| Extractos, Recordatorios | Nothing: the app shows them as coming soon |
| Mejorar mi plan | `plan` and `planExpiresAt` of `GET /api/v1/me`; buying is the billing stage's |
| Moneda e idioma | `GET /api/v1/settings` and its routes, and Home's period (§3.13) |
| Notificaciones | `notifications` of `GET /api/v1/settings` (§3.14) |
| Seguridad | Passkeys (§3.5) and sessions (§3.6) |
| Privacidad y datos | Consents (§3.8), download (§3.9), deletion (§3.10) |
| Ayuda y soporte | Nothing: the app's own content (§3.17) |
| Cerrar sesión | `POST /api/v1/auth/sign-out`, as today |

The security screen's counts, such as «2 dispositivos», are the length of each list.

### 3.2 The name, the phone number and the financial profile: no new route (**Call**)

The onboarding steps stay writable after completion, and a save then changes the answer and nothing else (BAR-96 spec §3.2). So Mi perfil edits them where they already are: `PUT /api/v1/onboarding/name` for the name and the phone number, and the route of each other step for its answers. A second route that writes the same row would be a second set of rules to keep equal.

Mi perfil financiero shows the answers as the person gave them. It shows no risk level and no advice (ADR-0022; BAR-96 spec §3.10).

### 3.3 What the profile leaves out at first (§9 Q4 and Q5)

- **A photo.** The app draws the person's initials. Nobody but the person sees their profile, a face is personal data, and the server has nowhere to put one: a body is JSON of at most 1 MiB, and `infra/` has no bucket. A photo would need storage, resizing, its own deletion and a line in the privacy policy.
- **A new email address.** The address is shown and not edited. It is the key of the email sign-in and of the recovery (ADR-0038), so a change needs proof of both addresses, a delay against a stolen phone, and a rule for the Apple or Google identity that shares it. It is a ticket of its own.
- **Country and city.** Nothing in Barras uses them, and personal data is limited to what its purpose needs (Decree 1377 of 2013, art. 4).

### 3.4 The session in the principal (**Call**)

Three things of this stage need to know which session is asking: the mark «Este dispositivo», closing every other session, and the push token of this phone. The access token already carries it, in the claim `sid` (`crates/adapters/crypto/src/access_tokens.rs:33`), but the kernel's `Principal` drops it (`crates/kernel/src/auth.rs:56-65`).

`Principal` gains `session_id: SessionId`, and `SessionId` moves from identity's domain (`crates/modules/identity/src/domain/session.rs:6`) to the kernel, where the other shared ids are. The token does not change, so the tokens in use stay valid. A token whose `sid` is not a UUID is refused, as one whose `sub` is not.

### 3.5 Passkeys

- `GET /api/v1/me/passkeys` lists the person's passkeys, at most 5, oldest first: `id`, `deviceName`, `createdAt` and `lastUsedAt`.
- `DELETE /api/v1/me/passkeys/{passkeyId}` deletes one. It asks for a recent sign-in, as adding one does, else 403 `RECENT_SIGN_IN_REQUIRED`. A passkey that is not the person's, or no longer exists, answers 404 `PASSKEY_NOT_FOUND`: the server never tells whether it is someone else's.
- **`deviceName` (Call).** The body that finishes a registration takes an optional `deviceName`, the phone's model as the app reads it, by the kernel's rule for a name a person writes (`crates/kernel/src/written_name.rs:29`): trimmed, 1 to 64 characters, no control character, line separator or bidirectional control. It is `null` for the passkeys of today and for an app that sends none; the app then shows the date. It is not edited: a person tells five passkeys apart by the model and the dates. The wireframe's «where it is kept» is left out, since the server does not learn which manager keeps a passkey.
- **The only passkey can be deleted (§9 Q6).** The wireframe forbids it. A person whose phone was stolen must be able to remove the passkey that is on it, and that is most often the only one. They still get in with the email code, Apple or Google (ADR-0038). The app warns before the last one.
- **Deleting a passkey ends no session (Call).** A passkey and a session are two things: the app offers «Cerrar las demás sesiones» next to it. The passkey stays in the phone's manager, where the person removes it; the server refuses it from then on with `PASSKEY_INVALID`.
- **An email says a passkey was added**, sent after the registration is stored. It gives the date and how to remove the passkey. It never quotes `deviceName`: whoever adds the passkey writes it, and a text of theirs must not arrive in an email of ours. Its place in the email queue is held before the registration spends its ceremony, as a code's is (ADR-0040): a full queue answers `SIGN_IN_UNAVAILABLE`, which the route has already, and no passkey is added in silence. An email the mail server then refuses, or still queued when the process stops, is lost: the list of passkeys is what always tells.

### 3.6 Sessions

- `GET /api/v1/me/sessions` lists the live sessions, the last used first, at most 50: `id`, `deviceName`, `createdAt`, `lastUsedAt` and `current`. A live session is one not revoked, used in the last 30 days and started in the last 90, as a refresh judges it (ADR-0039). Past 50 the oldest are not shown, but closing the others closes them too.
- `DELETE /api/v1/me/sessions/{sessionId}` closes one, the current one included; 404 `SESSION_NOT_FOUND` when it is not a live session of the person's.
- `POST /api/v1/me/sessions/end-others` closes every live session but the one that asks, and answers how many it closed.
- **No recent sign-in is asked to close a session (Call).** The person in a hurry is the one whose phone was stolen. The worst a thief does with it is make the owner sign in again.
- **`deviceName`** comes from the same optional field, by the rule of §3.5, in the four bodies that sign in: email code, Apple, Google and passkey. A refresh does not change it.
- **«Desde» and the approximate place are left out (§9 Q7).** There is one app, so «Desde» would always say the same. The place would need the IP address kept and located, which is more personal data than the list needs.
- **A closed session's access token still reads and edits until it expires, 15 minutes at most,** and so does its websocket: accepted in ADR-0039. Its refresh token is refused at once, and no push goes to its phone from then on (§3.15).
- **It no longer touches the account's security (ADR-0047).** Six writes check, in their own transaction, that the session that asks is live, and answer 401 `SESSION_ENDED` when it is not: finishing a passkey's registration, deleting a passkey, closing a session, closing the others, asking for the deletion and cancelling it. Without the check, the thief whose session was just closed has 15 minutes to add a passkey of their own, close the owner's session or ask for the deletion. Each locks the person's row first, as a registration does today (`crates/adapters/postgres/src/identity/passkey_repository.rs:89`), then reads its session under a lock, so that two phones that close each other at once never block each other: the second finds itself closed.
- A session closed this way has `revoked_reason` `closed`; one ended by a deletion, `account_deletion`.
- **Signing in again to be recent makes a second session.** The app signs the older one out with the refresh token it still holds, so that the list does not grow by one each time.

Ended sessions stay in the table, as ADR-0039 left them. BAR-60 sets for how long, with the rest of §3.12.

### 3.7 Two security events (**Call**; ADR-0046)

Today a refresh token used twice ends its session in silence, and a passkey whose counter does not advance answers `PASSKEY_INVALID` and leaves no trace. Both can mean a stolen credential, and the sign-in audit asked for a trace before launch.

- Each writes one `warn` line, `a security event`, and adds one to `security_events_total`, by `event`: `refresh_token_reused` or `passkey_counter_refused`.
- The line carries one id, the session's or the passkey's, so that who answers the alarm can find the person in the database and warn them. It carries no user, address or token, and the metric carries the event alone.
- **One event proves no attack.** A phone that repeats an old refresh token more than 30 seconds after its rotation is refused the same way (`crates/modules/identity/src/domain/rotation.rs:12`). And a passkey that keeps no counter, always at 0, is never checked by the library, so this event says nothing of it (`webauthn-rs-core` 0.6.3, `src/core.rs`). What an alarm watches is a count that rises.
- The identity module cannot log: it may not depend on `tracing`. It declares the port `SecurityEvents`, which `barras-api` implements.
- The passkeys library tells a counter that did not advance from any other failure (`CredentialPossibleCompromise`), so the crypto adapter can too. The answer to the caller stays `PASSKEY_INVALID`.
- Today the ports hide both from the use cases. `SessionStore::rotate` answers `None` for a reuse as for any other end (`crates/modules/identity/src/ports/session_store.rs:24-34`), and `PasskeyVerifier::finish_sign_in` answers `PasskeyInvalid` for every check that fails (`crates/modules/identity/src/ports/passkey_verifier.rs:37-45`). Each gains an answer of its own for its event. No HTTP answer changes.

### 3.8 Consents

`GET /api/v1/me/consents` lists every consent the person gave, newest first: `version`, `text`, `acceptedAt` and `current`. `version` and `text` mean what they do in the API's `Consent`, and the text is the one they accepted, not today's. `current` is true for the version a person must accept today, as `consentCurrent` of `Me` says of the latest. The kind is left out while there is one; adding it later breaks no app.

Withdrawing the consent is deleting the account (**Call**, which BAR-60 confirms): Barras has one consent, for the processing without which it has nothing to show. So there is no route to withdraw it; the app says so and leads to the deletion.

### 3.9 Download my data waits (§9 Q3)

Recommended: not in the first version. Ley 1581 gives a person the right to know what is kept about them, and 10 working days to answer, plus 5 with a reason (art. 14). It does not ask for a button. The app shows the person most of it already, and a request to support is answered by hand, once the person has proved who they are (§3.17).

A download built now would hold a third of the sections the wireframe draws, and each later stage would change it. When the sections exist it is one streamed file, never a large JSON in a request (ADR-0014). The app's deletion screen offers the support channel where the wireframe offers the download.

### 3.10 Asking for the deletion of the account (ADR-0045)

The owner decided that a deleted account has 30 days to change one's mind, and then everything is deleted; BAR-60 confirms it. This spec adds one choice and one exception, both questions of §9.

`POST /api/v1/me/deletion` takes `timing`, and asks for a recent sign-in:

| `timing` | When the account is deleted |
| --- | --- |
| `in_30_days` | 30 days later; what the app offers first |
| `in_24_hours` | 24 hours later, for who does not want to wait (§9 Q1) |

**Why the second choice.** A request to delete personal data must be answered within 15 working days, and 8 more when the person is told why (Ley 1581, art. 15). Thirty calendar days are about 21 working days. When the person picks the 30 days, the wait is theirs, not ours. Apple and Google ask for a deletion that does not drag on, and to say how long it takes. Why 24 hours and not at once: the email that warns the owner needs time to be read when a thief asked for it. Who signs in with the email code has their proof and their warning in the same mailbox, so whoever holds it can hide the warning. What is left to them is the app, which signed them out; 72 hours would give them more time to notice, and §9 Q1 offers it.

What a request does, in one transaction:

- It locks the person's row first, as the job does (§3.11), and answers `SESSION_ENDED` when the row is gone or the session that asks has ended (§3.6). So an access token that outlives the account cannot open its deletion again. The cancellation locks in the same order.
- It stores the time due, with the digest of the address (§3.12): the job could not compute it, since the digest's key is `barras-api`'s alone. A second request replaces the first: the person's newest word wins.
- It leaves the warning to send, `warned_at` empty, when no deletion was pending or the new time is earlier than the pending one, so that no one shortens 30 days to 24 hours in silence.
- It ends every session, the one that asks included, so every phone goes to the sign-in screen.
- It deletes nothing else. The passkeys and the identities stay, so that the person can come back.

It answers `dueAt` and `appleLinked`, true when the person signs in with Apple (§3.12). The account is never deleted before `dueAt`, which can only move later, by the time the warning takes to leave.

**The warning.** An email says when the account will be deleted and how to stop it. It is the owner's only warning against a thief, so it must not be lost, and the queue of `barras-api` loses what it holds when the process stops (`apps/api/src/mail_queue.rs:105-106`). The job sends it instead, within 15 minutes, and the account stays until 24 hours after it left. The one exception is an address that takes no email for 7 days (§3.11).

**Coming back.** The person signs in as always. No sign-in route says that a deletion is pending before the person has proved who they are (ADR-0039). `GET /api/v1/me`, and the account in every sign-in's answer, gain `deletionDueAt`, `null` when none is pending. When it has a time, the app shows one screen: keep the account, or leave it. `DELETE /api/v1/me/deletion` keeps it, and answers the account with `deletionDueAt` at `null`; with none pending it answers the same. Signing in alone cancels nothing (**Call**): a person may sign in only to look, and silence must not undo what they asked for.

While a deletion is pending the server refuses nothing else. Daily snapshots go on, so that a person who comes back has no gap (§9 Q1).

### 3.11 The job that deletes (ADR-0045)

`purge_accounts` is a job of `barras-ingest`, every 15 minutes. The use case and its port are identity's. Each run warns, then deletes.

**It warns** each person whose deletion has `warned_at` empty. The email names the time due, or 24 hours from now when that is later. Once the mail server has taken it, the job writes `warned_at` and that same time as `due_at`, only on the request it read: one cancelled or made again meanwhile stays as it is. So no account is deleted less than 24 hours after its warning left. A deploy, a crash or a failed send delays the warning to the next run, and the deletion with it. A failed send logs its stable code at `warn`, never the address, and does not fail the run. An address that takes no email must not keep an account for ever: 7 days after the request, a deletion whose time has come goes ahead without its warning, and the run logs how many did at `warn`. The plan narrows this: an unwarned deletion past its 7 days goes only when the same run tried its warning and the send failed, so a warning that left, whose mark then failed, is never followed by its deletion within 24 hours unless a later send fails too (BAR-112 plan S5).

**It deletes** each account whose time has come, warned or past those 7 days. Each is one transaction, with a longer statement timeout than the pool's 5 seconds:

1. It locks the person's row and their deletion, skipping a row someone else holds: the next run takes it. It goes on only if the deletion is still due, and warned or past its 7 days, so a person who cancelled a moment before is safe.
2. It copies the consents to `retained_consents` (§3.12).
3. It deletes the row of `barras.users`, and every table of every module goes with it.
4. It marks the deletion as completed.

After the commit it sends the email that says the deletion is complete, which Apple asks for, to the address it read in step 1 and keeps nowhere. If the process stops between the two, the account is deleted and that email is lost. An email that fails after the mailer's own retries is lost too: the job logs its stable code at `warn`, never the address, and the run still succeeds, since the account is deleted and no later run could send it.

One account that fails does not stop the others. The run then fails with `ACCOUNT_PURGE_FAILED` and is tried again as any job is. The run's log says how many accounts it deleted; which ones, by id alone, is the trail's (below).

**Every foreign key to a user cascades.** Those of settings and capital do already. Identity's four do not, nor the refresh tokens' to their session, so a migration makes them `ON DELETE CASCADE`. An `int_` test reads the catalog of Postgres and fails when any foreign key to `barras.users` does not cascade, so that no later stage forgets its own. The plan widens it to every table the cascade reaches and to the index each such key needs, and leaves `refresh_tokens.replaced_by`, a table's reference to itself, at `NO ACTION`, since a chain's tokens go with their session together (BAR-112 plan S14).

**Four indexes are missing.** Postgres looks for the rows that point at each deleted row, and reads the whole table when no index serves.

- `user_identities.user_id` and `refresh_tokens.replaced_by` have none.
- `accounts.user_id` and `investments.user_id` have a partial one alone, of the rows not archived (`migrations/20261218062541_create_accounts.sql:59-60`, `migrations/20261219162109_create_investments.sql:76-77`), which cannot serve a search of every row.

The migration adds the four. The same `int_` test fails when a foreign key on the path of the deletion has no whole index that starts with its columns.

**The daily snapshots.** A spike on the Postgres of `compose.yaml` showed the clash that BAR-25's plan foresaw: a person deleted while their batch of snapshots runs makes the whole batch fail on its foreign key, and Postgres's log keeps the person's id. With `FOR KEY SHARE` on the batch's read of `barras.users`, the job skips the people a batch holds, a batch leaves out a person whose deletion is in progress, and nothing fails. (Until BAR-118 it waited for that deletion first: its [plan](../plans/BAR-118-faster-purge.md), R1.) An ordinary edit of the person is not blocked.

**What `barras-ingest` may touch.** The job gives that binary two secrets it lacks today, the mail server's and the push service's. Its Postgres user may read and write every table (`infra/staging/sql/roles.sql:54`), the refresh tokens' digests and the passkeys included, which no job reads. So `roles.sql` takes its rights on `refresh_tokens` and `passkeys` away, when those tables exist: its task first runs before any migration (`infra/README.md`), so it runs once more after them. It keeps `sessions`, which a push reads (§3.15). A spike showed that the deletion still reaches both tables: Postgres runs a cascade with the rights of the table's owner.

**Backups.** Postgres's automatic backups live 7 days (`infra/modules/postgres/main.tf:67`), so the data is gone from them a week later. A snapshot made by hand, or the final one of a database taken down (`infra/modules/postgres/main.tf:69-70`), lives until someone deletes it. Valkey's keys about a person expire on their own.

A restored backup brings back more than data: the accounts deleted since, the deletions people cancelled since, the passkeys they removed and the sessions they closed. So the job must not run on it as it stands: it would delete for good someone who had cancelled. This stage leaves what the repair needs, and BAR-61 writes the step:

- **A deletion trail in the logs.** Asking for a deletion, cancelling it, completing it and removing a passkey each write one `info` line after the commit: what happened, the user's id, and the time due or the passkey's id; never an address, a name or a token. Identity cannot log, so it declares the port `DeletionTrail`, which each binary implements. Staging keeps its logs 14 days (`infra/modules/ecs_service/variables.tf:64-68`), longer than the automatic backups, and so must production.
- **Before a restored database serves,** with the job stopped: the trail is applied again, every session is ended, and every deletion still pending has `warned_at` emptied and `due_at` moved to at least 7 days ahead. So each of those people is warned again, with time to say no.
- **A snapshot older than the trail is never restored to serve,** since nothing can tell who left after it.

A process that stops between a commit and its line loses that line. Accepted: it matters only if a backup of those same days is restored too, and the new warning covers a lost request or cancellation.

### 3.12 What is kept, and what the stores ask (§9 Q2)

The owner's words were that everything is deleted. Decree 1377 of 2013 asks the one who processes data to keep proof of the authorisation it was given (art. 8). Recommended: keep that proof, and nothing more.

| Kept | Why |
| --- | --- |
| `retained_consents`: the user's id, the consent's version and when it was accepted | The proof |
| `account_deletions`: the user's id, the address digest, and when it was asked for, warned about, due and done | Without the digest no one could tell whose proof it is, nor answer a person who asks what became of their account |

The address digest is an HMAC, so the address cannot be read from it. It is still data about a person: the app says before the deletion that this proof is kept, and BAR-60 sets for how long. Until then nothing deletes it. For 14 days the logs also hold the trail's lines, by id alone (§3.11).

- **A key of its own, `API_RETENTION_KEY`.** The sign-in's `API_HMAC_KEY` must be free to change the day it leaks, and a new key makes every old digest useless. The new key has this one use and stays in `barras-api`, so whoever reads the database, or runs inside `barras-ingest`, cannot try addresses against the digests.
- **Finding a proof.** `barras-api retained-consents` reads an address from its standard input and prints the versions and times kept for it. Without it nobody could use the digest.
- **Apple's hidden address.** Who signed in with Apple and hid their email has a relay address in Barras, and the digest is of that one. So the email that says the deletion is done names the address the account had: it is what finds the proof later.

What the stores ask, and who does it:

- **Apple, sign-in tokens.** Apple asks an app that offers its sign-in to revoke the tokens. Revoking needs a token of Apple's, and Barras keeps none: it receives the ID token alone. Apple's guide for that case is to delete the data and lead the person to its page on removing an app, which the app does when `appleLinked` is true. Before launch, a fresh Apple code taken at the deletion can be exchanged and revoked at once, storing nothing. It needs the owner's Apple key, so it goes to BAR-61.
- **Google Play, a web link.** Google also asks for a way to ask for deletion without the app. A page with the support address is enough; BAR-61 publishes it.
- **The subscription.** A store's subscription is the person's contract with the store, and the server cannot cancel an Apple one. The wireframe says «cancelamos la suscripción»: it must ask the person to cancel it in the store first. The billing stage settles it.
- **The app's words change.** The wireframe says the deletion cannot be undone. It must say when it happens, how to come back, and what is kept.

### 3.13 Home's period and the theme

- `PUT /api/v1/settings/home-period` takes `homePeriod`: `one_day`, `seven_days` or `thirty_days`. `null`, or no value, goes back to the default, one day, which the owner settled with Home. `Settings` carries `homePeriod`: the person's, or `one_day` when they chose none, as `displayCurrency` does. `GET /api/v1/options` lists `homePeriods`.
- The dashboard does not change. It carries the three periods already (BAR-22 spec), and the app picks which to show first.
- **The theme stays on the phone (Call).** BAR-96's spec recommended it: a person may want a dark phone and a light tablet, and the server does nothing with it.

### 3.14 Notification preferences

Four kinds, from the wireframe, with its defaults (§9 Q9):

| Code | What it is about | Default |
| --- | --- | --- |
| `price_alerts` | A price the person asked to be told about; Pro | on |
| `trends` | A favourite that moves strongly | on |
| `news` | News of the favourites | off |
| `goals` | Goals and budgets | on |

- `PUT /api/v1/settings/notifications` takes `kind` and `enabled`, both required: a switch has two positions, so `null` means nothing here. One kind per request, so two quick taps on two switches never undo each other.
- `Settings` carries `notifications`, the four kinds in this order with `enabled`. A row is stored only for a switch the person moved, so a default can still change for the others.
- The kinds and their defaults live in settings' code, and a CHECK holds the codes in the table (ADR-0042, proposed).
- A person on Lite may move the switch of `price_alerts`. The stage that sends the alerts checks the plan (ADR-0010).
- **The app shows a switch when something sends its kind.** No kind has a sender in this stage, so the screen says so instead of drawing four switches that do nothing.

### 3.15 Push tokens

A push token is the address of one installation of the app, which Expo's service gives the phone. It belongs to the session, not to the person: when the session ends, the phone must fall silent.

- `PUT /api/v1/settings/push-token` takes `token` and keeps it for the session that asks. The app sends it at each start, after the phone's permission. A session has one token, and a new one replaces it. A token another session had moves to this one: it is the same phone, signed in again. One transaction deletes the token's row of any other session, then writes this session's, since the table is unique by both.
- `DELETE /api/v1/settings/push-token` removes the session's token, and answers the same when there is none.
- The token has the form `ExponentPushToken[…]`, at most 200 characters; any other is `VALIDATION_FAILED`. The plan checks whether the service gives any other form.
- A push goes to the tokens of live sessions alone, by the rule of §3.6. Signing out, closing a session and asking for the deletion silence the phone with no step of their own. A daily job of settings in `barras-ingest`, `prune_device_tokens`, deletes the tokens of sessions that are no longer live: identity keeps an ended session's row, and the phone's token has no reason to stay with it.
- A token is written and never read back: no route returns it, and no log or error quotes it. Whoever holds one could send to that phone.

### 3.16 Sending a notification (ADR-0044; §9 Q8)

**The provider.** Recommended: Expo's push service. The app is built on Expo, so one token and one request reach both iOS and Android. It is free, it holds Apple's and Google's credentials so that the server has neither, and it has no promise of service. The alternative is to talk to APNs and FCM directly: two protocols, two sets of keys, two formats. The port hides the choice, so it can change later.

**The pieces.** Settings declares the port `PushSender` and the use case `SendNotification`. It takes a person, a kind and the text in each language, and:

1. reads in one query whether the kind is on, the person's language and the tokens of their live sessions;
2. stops when the kind is off or there is no token, and says which;
3. sends the text in the person's language, Spanish while they have chosen none (BAR-96 spec §3.7);
4. deletes a token the service says is no longer registered.

So a switch turned off is honoured in one place, on the server, whatever stage sends. A later stage reaches it through a port of its own and a bridge in `barras-ingest` (ADR-0003).

**The adapter** is built from the template of the providers (ADR-0035), which only knows GET. It gains a POST of JSON:

- At most 100 messages a request, to `INGEST_EXPO_PUSH_URL`, with the access token of `INGEST_EXPO_ACCESS_TOKEN` in its `Authorization` header. With the service's enhanced security on, a push token alone is then not enough to send. The token is a robot user's, with the least role that can send: a person's token acts on everything that person can reach.
- The spike showed that the service answers 200 even when a message fails: each message has its own result, in the order sent. The adapter reads each one. The service's text quotes the token, so only its code is kept.
- **A timeout is not tried again.** The service may have taken the message, and the same notification twice is worse than one lost. Neither is an exchange that breaks off once the connection is open, for the same reason. A connection that could not be opened, a 429 and a 5xx are tried again, as the service asks. The template gives the first two failures of a connection one error, `ProviderError::Unavailable`, and tries both again (`crates/adapters/providers/src/client.rs:213-217`, `crates/adapters/providers/src/retry.rs:69`), so the POST needs a rule of its own.
- Receipts, which tell later whether Apple or Google took the message, wait for the first stage that sends. Until then a dead token stays until a day after its session ends, and a session ends after 30 days unused at most.

**What a notification says (Call).** It shows on a locked screen, so it never says what the person owns or how much, and it is never advice (ADR-0022). Its texts are in the repository in both languages: ADR-0044 adds them to the emails and the consent as text the server writes for a person.

**The test notification.** `barras-ingest notify <user id> <kind>` sends one fixed text through the same use case, and prints what happened without a token. It is refused when `APP_ENV` is `production`. With it BAR-31 proves that a notification reaches a phone of each system, and that a kind turned off does not. It needs the owner's accounts (§9).

### 3.17 Help and support (§9 Q10)

No route. The questions and answers, the legal texts and the support address are the app's own content, which changes with a version of the app. «Ver el tour otra vez» is the app's too: the server keeps which tours were seen, and seeing one again changes nothing (BAR-96 spec §3.7).

**Support never acts on an email alone (Call).** Anyone can write from an address that looks like someone else's. Before support sends a person their data or asks for a deletion in their name, the person proves who they are: they sign in to the app and do it there, or send back a code that support sent to the account's own address. The same holds for a request from the web page (§3.12).

### 3.18 Permissions

No new permission and no plan feature. Identity's routes need `account:read` to read and `account:write` to change; those of settings, `settings:write`. `trader` holds all of them.

### 3.19 The routes

All are signed-in routes, so each also answers `UNAUTHENTICATED`, `TOKEN_EXPIRED` and `PERMISSION_DENIED`.

| Route | Access | Answer | Its own codes |
| --- | --- | --- | --- |
| `GET /api/v1/me/passkeys` | `account:read` | The passkeys | `IDENTITY_UNAVAILABLE` |
| `DELETE /api/v1/me/passkeys/{passkeyId}` | `account:write` | `data: null` | `PASSKEY_NOT_FOUND`, `RECENT_SIGN_IN_REQUIRED`, `SESSION_ENDED`, `IDENTITY_UNAVAILABLE` |
| `GET /api/v1/me/sessions` | `account:read` | The live sessions | `IDENTITY_UNAVAILABLE` |
| `DELETE /api/v1/me/sessions/{sessionId}` | `account:write` | `data: null` | `SESSION_NOT_FOUND`, `SESSION_ENDED`, `IDENTITY_UNAVAILABLE` |
| `POST /api/v1/me/sessions/end-others` | `account:write` | `ended`, how many | `SESSION_ENDED`, `IDENTITY_UNAVAILABLE` |
| `GET /api/v1/me/consents` | `account:read` | The consents given | `IDENTITY_UNAVAILABLE` |
| `POST /api/v1/me/deletion` | `account:write` | `dueAt`, `appleLinked` | `VALIDATION_FAILED`, `RECENT_SIGN_IN_REQUIRED`, `SESSION_ENDED`, `IDENTITY_UNAVAILABLE` |
| `DELETE /api/v1/me/deletion` | `account:write` | `Me` | `SESSION_ENDED`, `IDENTITY_UNAVAILABLE` |
| `PUT /api/v1/settings/home-period` | `settings:write` | `Settings` | `VALIDATION_FAILED`, `SETTINGS_UNAVAILABLE` |
| `PUT /api/v1/settings/notifications` | `settings:write` | `Settings` | `VALIDATION_FAILED`, `SETTINGS_UNAVAILABLE` |
| `PUT /api/v1/settings/push-token` | `settings:write` | `data: null` | `VALIDATION_FAILED`, `SETTINGS_UNAVAILABLE` |
| `DELETE /api/v1/settings/push-token` | `settings:write` | `data: null` | `SETTINGS_UNAVAILABLE` |

Changes to routes that exist, each one an addition that an app of today can ignore:

- `Me` gains `deletionDueAt`.
- The bodies of the four sign-ins and of the end of a passkey's registration take the optional `deviceName`. Today they ignore a field they do not know, so an app that sends it before the server takes it loses the name alone.
- `Settings` gains `homePeriod` and `notifications`; the options gain `homePeriods`.
- `GET /api/v1/me` gains the code `SESSION_ENDED` (§3.20), and so does the end of a passkey's registration (§3.6).

An id in a path that is not a canonical UUID answers 404 `ROUTE_NOT_FOUND`, as everywhere.

### 3.20 The error codes

| Code | Kind | Status | When |
| --- | --- | --- | --- |
| `PASSKEY_NOT_FOUND` | not found | 404 | The passkey is not the person's, or no longer exists |
| `SESSION_NOT_FOUND` | not found | 404 | The session is not a live one of the person's (§3.6) |

The rest exist. An access token may outlive an account for up to 15 minutes, when the person signed in during the grace and never cancelled. `GET /api/v1/me` and the six writes of §3.6 then answer 401 `SESSION_ENDED`, which sends the app to its sign-in screen, and the six answer it too when the session that asks was closed; today the store answers such a person as an outage (`crates/modules/identity/src/ports/account_store.rs:25-26`), since no account could be deleted. Any other route finds nothing to read, or fails to write as an outage does.

### 3.21 The tables

Changed:

| Table | Change |
| --- | --- |
| `barras.sessions` | `device_name text NULL`, 1 to 64 characters; `revoked_reason` also takes `closed` and `account_deletion` |
| `barras.passkeys` | `device_name text NULL`, 1 to 64 characters |
| `barras.user_settings` | `home_period text NULL`, CHECK in `one_day`, `seven_days`, `thirty_days` |
| `barras.user_identities`, `sessions`, `user_consents`, `passkeys` | Their foreign key to `barras.users` becomes `ON DELETE CASCADE` |
| `barras.refresh_tokens` | Its foreign key to `barras.sessions` becomes `ON DELETE CASCADE` |
| `barras.user_identities`, `accounts`, `investments` | An index on `user_id`, of every row |
| `barras.refresh_tokens` | An index on `replaced_by`, of every row; its foreign key to the token that replaced it stays `NO ACTION` |

New, all with `timestamptz` in UTC:

| Table | Owner | Columns |
| --- | --- | --- |
| `barras.account_deletions` | identity | `id uuid` primary key; `user_id uuid`, with no foreign key since it outlives the user; `address_digest bytea`, 32 bytes; `requested_at`; `due_at`; `warned_at NULL`, when the mail server took the warning; `completed_at NULL`. A unique partial index on `user_id` where it is not completed; partial indexes on `(requested_at, user_id)` where it is neither completed nor warned, and on `(due_at, user_id)` where it is not completed; an index on `address_digest`, not unique. Cancelling deletes the pending row; a completed one stays, the proof that the account was deleted |
| `barras.retained_consents` | identity | `user_id uuid`, with no foreign key; `consent_version_id` → `consent_versions`; `accepted_at`. Primary key on the first two |
| `barras.notification_preferences` | settings | `user_id` → `users`, cascade; `kind text`, CHECK in the four codes; `enabled boolean`. Primary key on the first two |
| `barras.device_tokens` | settings | `session_id` primary key → `sessions`, cascade; `user_id` → `users`, cascade, indexed; `token text` UNIQUE, at most 200 characters; `updated_at` |

The [BAR-112 plan](../plans/BAR-112-account-deletion.md) changed two of these rows: `account_deletions` keeps each completed deletion, so it takes an id of its own and an index for each of the job's reads and for the digest, which one address may have twice (R3), and `replaced_by` keeps `NO ACTION`, with an index of every row that its check reads (S14).

Settings reads `barras.sessions`, which is identity's, to know which sessions are live. The composition root hands its repository identity's lifetimes, so the rule of 30 and 90 days stays written once.

### 3.22 The order of the work (**Call**)

BAR-28 is two pieces of work that are each a ticket's size, so the deletion has a card of its own, BAR-112 (P-06):

1. **BAR-28:** the session in the principal and the check of ADR-0047, passkeys, sessions, consents, the security events, the email about a new passkey, the trail of a removed one, and Home's period.
2. **BAR-112, the deletion:** its routes, its job, its emails, its trail, what is kept, and the rights of `barras-ingest`. It comes after BAR-28, which ends sessions with a reason and checks the one that asks.
3. **BAR-31, backend:** preferences, push tokens, the adapter, the use case and the test command. It needs the session in the principal, so it comes after BAR-28; the deletion may go before or after it.

The app's tickets follow the backend's, once the owner says the stage's designs are ready.

### 3.23 What waits for other stages

| What | Where |
| --- | --- |
| The terms of `retained_consents`, `account_deletions` and ended sessions with their device names; whether withdrawing the consent is the deletion; whether the daily snapshots may go on while a deletion is pending | BAR-60 |
| The consent and the privacy policy name the device names and the push service before any of them is live; the contract with the push service, which handles personal data outside Colombia | BAR-60 |
| Revoking Apple's tokens, the web page for deletion, the steps after restoring a backup (§3.11), how long production keeps its logs | BAR-61 |
| A limit on each person's requests, the emails they cause included | BAR-108 |
| Push receipts, and sending to many people at once | The first stage that sends |
| The subscription of a person who deletes the account | The billing stage |
| A photo, a new email address, a download | Tickets of their own, if the owner asks (§9) |

## 4. Changes by crate

| Crate | Change |
| --- | --- |
| `crates/kernel` | `SessionId`; `Principal.session_id` |
| `crates/modules/identity` | `DeviceName`, the deletion's timing and due time; the ports `SecurityEvents`, `DeletionTrail`, the deletions' store and `DeletionMailer`, by which the job sends its two emails and waits for the answer; `CodeMailer` becomes `IdentityMailer`, whose place in the queue takes the code or the passkey added; new methods on the session and passkey stores, and the session that asks in the six writes of §3.6; `rotate` and `finish_sign_in` tell their event apart (§3.7); a use case per route, `PurgeDueAccounts` and `FindRetainedConsents`; the texts of three emails |
| `crates/modules/settings` | Home's period, the notification kinds and preferences, `PushToken`; the ports `PushSender` and the tokens' store; a use case per route, `SendNotification` and `PruneDeviceTokens` |
| `crates/adapters/postgres` | The repositories of both; `FOR KEY SHARE` in the snapshots' read of people |
| `crates/adapters/http` | The routes, their DTOs, `deviceName` in five bodies |
| `crates/adapters/crypto` | `Principal.session_id`; the counter that does not advance told apart; the digest of `API_RETENTION_KEY` |
| `crates/adapters/providers` | POST of JSON in `ProviderClient`; the push adapter and its contract test |
| `crates/adapters/realtime` | Its tests' principals alone |
| `crates/testkit` | `RecordedSource` also checks the body of a request: today it checks the method, the path and the query alone |
| `apps/api` | The wiring; `SecurityEvents` on the logs and the registry; `DeletionTrail` on the logs; the command `retained-consents`; an email queue that takes any of identity's emails, where it now takes the code's alone (`apps/api/src/mail_queue.rs`) |
| `apps/ingest` | The jobs `purge_accounts` and `prune_device_tokens`; `DeletionTrail` on the logs; the command `notify`, where it now takes no command (`apps/ingest/src/cli.rs:13-18`); the mailer and the push adapter |
| `migrations/` | The tables of §3.21 |
| `infra/` | The new variables and their secrets; `sql/roles.sql` takes from `barras-ingest`'s user its rights on `refresh_tokens` and `passkeys`, when the tables exist |

## 5. Configuration

All are required and listed in `.env.example`. The first is `barras-api`'s, the rest `barras-ingest`'s:

| Variable | What |
| --- | --- |
| `API_RETENTION_KEY` | The key of the digests kept after a deletion (§3.12): 32 bytes in standard base64, a `Secret`. Outside `local` the one of `.env.example` is refused by its fingerprint, as `API_HMAC_KEY`'s is. It never changes, and it is backed up apart: without it no proof can be matched to a person |
| `INGEST_SMTP_URL` | The mail server, a `Secret`, by the rule of `API_SMTP_URL` |
| `INGEST_EMAIL_FROM` | The address the deletion's emails come from |
| `INGEST_EXPO_PUSH_URL` | Where the push service takes messages, by the rule of `ProviderClient` |
| `INGEST_EXPO_ACCESS_TOKEN` | The service's access token, a robot user's, a `Secret` |

## 6. Tests

**Domain**

- `DeviceName`: trimmed, its limits; control characters, line separators and bidirectional controls refused; its error never quotes the value.
- The deletion's time due for each `timing`, and after its warning; whether it may go at a given moment: due and warned, due and not warned, and past its 7 days.
- The notification kinds: their codes, their order, their defaults. The push token's form, and that its `Debug` hides it.

**Use cases, with fakes**

- A passkey is deleted only with a recent sign-in, and only the person's own; the only one can go.
- A registration that succeeds sends the email. A full queue refuses it, and the ceremony is still there to try again.
- Closing a session, closing the others, and asking for the deletion, each with the reason it records.
- A second request for deletion replaces the time due, and asks for a second warning only when the new time is earlier. Cancelling twice answers the same.
- `PurgeDueAccounts` warns once, moves the time due when the warning leaves late, deletes nobody who was not warned until their 7 days pass, and leaves alone a request that changed while its email was leaving.
- It goes on after one account fails, then reports the failure; it sends one last email per account deleted and none for a failed one; a last email that fails is reported by its code, and the run succeeds.
- Each of the four facts of §3.11 leaves its line in the trail, after the commit and never when it failed; no line holds an address, a name or a token.
- `SendNotification` sends nothing for a kind turned off or with no token; picks the language; deletes a token no longer registered.
- A reused refresh token and a counter that does not advance each record their event, with the id of its row alone.
- `FindRetainedConsents` finds the proof of an address under the retention key, and nothing under another.

**Postgres (`int_`)**

- Every foreign key to `barras.users` cascades, and each on the path of the deletion has its index, read from the catalog.
- A request for deletion after the job has deleted the account answers `SESSION_ENDED`, and the completed row does not change.
- A person with rows in every table is deleted whole, and their proof stays. The test finds the tables in the catalog, so a later stage's table joins it.
- A deletion and a batch of snapshots at once, each way round: both succeed.
- A cancellation and the job at once: the account is either kept or deleted, never half.
- Each of the six writes of §3.6 answers `SESSION_ENDED` to a session that has ended, and changes nothing. Two sessions that close each other at once: one succeeds, the other finds itself ended, and neither waits for ever.
- With the rights `roles.sql` leaves to `barras-ingest`, its user reads neither `refresh_tokens` nor `passkeys`, and still deletes a person whole.
- A token moves from one session to another, also when that session holds a token already. An ended, idle or expired session's token is not among the targets, and the daily job deletes it.
- Mappers round trip in both directions.

**HTTP (`e2e_`)**

- Each route of §3.19, with each of its codes; another person's passkey and session answer 404.
- After the request for deletion every refresh token answers `SESSION_ENDED`; signing in again shows `deletionDueAt`; cancelling clears it.
- A sign-in's answer before any proof is the same with and without a deletion pending.

**Ingest**

- `purge_accounts` against a Postgres and a Mailpit container: the warning received, then the rows gone and the last email received.
- `notify` against a recorded source: sent, kind turned off, refused in production.

**Providers**

- The push adapter against recordings of the service: a message taken, one refused inside a 200, `DeviceNotRegistered`, a 429, and a timeout that is not tried again.

## 7. Done when

- Every route of §3.19 is served, documented and covered.
- A deleted account leaves no row but its proof, on a database that every stage has filled.
- The email about a new passkey, the warning of a deletion and the one about a deletion done arrive in the local Mailpit.
- A test notification reaches a development build on iOS and one on Android, and a kind turned off does not. This step needs the owner's accounts; without them BAR-31 stays in review.

## 8. Decisions to record

Four ADRs, proposed with this spec and `Accepted` on 2026-12-20:

- **ADR-0044, push notifications through Expo's service.** The provider, the POST in the providers' template, what is tried again, and the server's text in notifications.
- **ADR-0045, deleting an account and what is kept.** The two times, the warning before the deletion and its one exception, cancelling, the job, the rule that every foreign key to a user cascades, the proof that stays and its key, and what a restored backup needs.
- **ADR-0046, security events.** Which events leave a trace, and the one id each carries.
- **ADR-0047, the writes that check their session.** The six writes that a closed session can no longer make, an exception to the rule that no request reads the database to authorise (ADR-0010).

The same pull request updates the foundation design (its lines on Perfil and the Menú, on settings' tables, on P-01 and on the push provider), the [schema](../schema/barras-schema.md) and the [glossary](../glossary.md). `CLAUDE.md` changes with the code.

## 9. Questions for the owner

The owner answered on 2026-12-20: each recommendation below is accepted, 24 hours in question 1. The support address of question 10 is recorded outside this repository, and goes into the app's help screen.

Product choices only; the rest is decided above. Each has a recommendation, which the spec already follows.

1. **Deleting sooner than 30 days.** You decided on 30 days. The law gives 15 working days to answer such a request, and the 30 days go past them unless the person picks them. Recommended: the app offers the 30 days first, and a second choice, 24 hours. Two things to settle with it:
   - **24 or 72 hours.** Whoever gets into a person's mailbox can sign in with the email code, ask for the deletion and hide the warning. 72 hours give the owner more time to notice that the app signed them out, and still answer the law well in time. Recommended: 24, since who leaves wants to leave; 72 is the safer choice.
   - **The daily capital while they wait.** Recommended: Barras goes on saving it, so that who comes back has no gap. The alternative is to stop the day they ask. BAR-60 confirms either.
2. **What is kept after a deletion.** You said everything goes. The law asks to keep proof that the person gave their consent. Recommended: keep only that proof, with a code that says whose it is without showing the email. BAR-60 says for how long.
3. **Download my data.** Recommended: not in the first version. Who asks support gets it by hand, within 10 working days. The button comes when more sections exist.
4. **A photo.** Recommended: not at first; the app shows the initials.
5. **A new email address, country and city.** Recommended: none at first. The email is shown and cannot be edited; country and city are not asked, since nothing uses them.
6. **The only passkey.** The wireframe does not let it be deleted. Recommended: let it, with a warning, so that whoever lost their phone can remove it. They still get in by email, Apple or Google.
7. **The place of a session.** The wireframe shows a city. Recommended: show only the phone's model and the dates, since a place means keeping the IP address and locating it.
8. **The push service.** Recommended: Expo's: free, and one request for iOS and Android. It promises no level of service, and it can be replaced later without touching the rest.
9. **The kinds of notification.** The wireframe's four, with its defaults: prices on, trends on, news off, goals on. Recommended: those four, and the app shows each switch only when something sends it.
10. **Help and support.** Recommended: an email address to start with, and WhatsApp later if people ask for it.

**What only the owner can do**, for BAR-31 and the launch:

- The Apple Developer account and its key for push (99 USD a year), without which no notification reaches an iPhone.
- A Firebase project, for Android.
- The Expo account, with its enhanced security on, and the access token of a robot user with the least role that can send.
- The page for asking for a deletion on the web, with the support address.
- When the deletion ships: a key of its own for `API_RETENTION_KEY`, with a copy kept apart, and the roles task of `infra/README.md` run once more after the migrations.

None of them stops the code of BAR-28 or of BAR-112.

## 10. Left to the plan

- The texts of the three emails and of the test notification.
- The name of the types in `openapi.json`: `Account` and `Accounts` are capital's already.
- The statement timeout of a deletion, measured on a person at every limit.
- How `barras-api retained-consents` is run in a deployed environment, by whom, and what trace it leaves.
- What a sign-in does when it meets the job on the same person: it must sign up again or fail cleanly, never half.
- How many accounts the job reads at a time, and how it passes over one that is held.
- Whether the push service gives tokens in another form than `ExponentPushToken[…]`.

## 11. Risks

- **A thief deletes the account.** They need a recent sign-in: the phone's biometrics, or the mailbox. The email warns the owner, who has 24 hours at least from the moment it leaves to sign in and stop it. A thief who holds the mailbox can hide it, as they defeat every recovery (ADR-0038); the app, signed out, is then the only sign, and §9 Q1 offers more time.
- **A person's own requests send emails.** Adding a passkey, or asking for the deletion, sends one each time, to their own address alone; removing one and cancelling send none. BAR-108 limits it.
- **The mail server is down for days.** Deletions wait for their warning, 7 days from the request at most, so one asked for in 24 hours can take a week. Each failed send logs its code and counts in the mail server's metric.
- **The push service has no promise.** A notification can be late or lost. No stage may use one for something the person must know; the app always shows it too.
- **Someone registers another person's push token.** Their notifications would reach that person's phone, and that person would get none until the app starts again. A token is not guessable and no route returns one.
- **A later table forgets to cascade.** The test on the catalog fails before it is merged.
- **An access token outlives what closed it** by 15 minutes at most, to read and to edit: accepted in ADR-0039. The writes on the account's security refuse it (ADR-0047).
- **The retention key is lost.** The proofs stay and match no one. It is backed up apart (§5).
- **The terms of BAR-60 arrive late.** Nothing deletes the proof until then. It is small, and launch waits for BAR-60 anyway.

## Sources

Read on 2026-12-20.

- Ley 1581 de 2012, arts. 8, 14 and 15: <https://normograma.mintic.gov.co/mintic/compilacion/docs/ley_1581_2012.htm>.
- Decreto 1377 de 2013, arts. 4, 8, 9 and 11: <https://normograma.mintic.gov.co/mintic/compilacion/docs/decreto_1377_2013.htm>.
- Apple, offering account deletion in an app: <https://developer.apple.com/support/offering-account-deletion-in-your-app/>.
- Apple, TN3194, account deletions and revoking tokens of Sign in with Apple: <https://developer.apple.com/documentation/technotes/tn3194-handling-account-deletions-and-revoking-tokens-for-sign-in-with-apple>.
- Google Play, account deletion requirements: <https://support.google.com/googleplay/android-developer/answer/13327111>.
- Expo, sending notifications, its setup and its questions: <https://docs.expo.dev/push-notifications/sending-notifications/>, <https://docs.expo.dev/push-notifications/push-notifications-setup/>, <https://docs.expo.dev/push-notifications/faq/>.
- Expo, access tokens of a person and of a robot user: <https://docs.expo.dev/accounts/programmatic-access/>. It does not say which a server should use; the choice of a robot user is this spec's.
- Three spikes, all thrown away. The push service's answers to messages that fail; no message was delivered to a phone. And two on the Postgres of `compose.yaml`: a deletion against a batch of snapshots, and a user with no rights on `refresh_tokens`, whose deletion of a person still cascades into it.
