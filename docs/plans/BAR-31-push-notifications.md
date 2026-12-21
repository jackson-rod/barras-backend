# BAR-31: push notifications, implementation plan

Date: 2026-12-20. Spec: [BAR-97 spec](../specs/BAR-97-menu-and-profile.md), approved.

The spec says what BAR-31 builds (§3.22, point 3):

- The notification preferences: four kinds, their defaults, one switch per request, and `notifications` on `Settings` (§3.14).
- The push tokens: one per session, moved when a phone signs in again, sent only to live sessions, and a daily job that deletes those of sessions no longer live (§3.15).
- The port `PushSender`, its adapter on Expo's push service, built on a POST of JSON in the providers' template, and the use case `SendNotification` (§3.16; ADR-0044).
- The command `barras-ingest notify <user id> <kind>`, which sends one test notification (§3.16).
- The routes of §3.19, the tables of §3.21, the variables of §5 and the tests of §6 that belong to these, and the docs of §8.

What §10 leaves to the plan and this plan settles: the text of the test notification (S8), the type names in `openapi.json` (S12), and whether the push service gives tokens in another form than `ExponentPushToken[…]` (R1).

The ADRs that bind it: ADR-0044, which settles the provider, the POST, what is tried again and the server's text; ADR-0042 (fixed codes in code, a CHECK in the table); ADR-0003 (ports, bridges, no logging in a module); ADR-0005 and ADR-0006 (codes); ADR-0007 and ADR-0030 (SQL, migrations); ADR-0013 and ADR-0035 (jobs, providers); ADR-0022 (no advice, nothing private); ADR-0047 (which writes check the session: none of these).

It adds two migrations, three routes, one job, one command and two variables, `INGEST_EXPO_PUSH_URL` and `INGEST_EXPO_ACCESS_TOKEN`. No crate enters from crates.io: `barras-adapter-providers` takes `barras-settings`, and `apps/ingest` takes `barras-settings`, both members already.

## How the work runs

- **One pull request**, `feat/BAR-31-push-notifications`, from `develop` at `1a0e0e0`.
- **One task at a time, test first** (`ub-mode`). Errors are asserted by `code`, never by message (ADR-0017).
- **Every commit compiles and passes the hooks.** A query's `.sqlx/` file is committed with it (`just db-prepare`), a route's change of `openapi.json` too (`just openapi`), and a change of dependencies with what `just hakari` writes.
- **A port method changes its signature once.** The final signatures are below, under S2.
- **A migration enters with the repository that writes it and the tests that hold it.**
- **Docs move with the code.** The schema and the glossary came with the spec; the settings README, `CLAUDE.md`, `infra/README.md`, `.env.example` and the foundation design change here.
- **No new ADR:** ADR-0044 holds every decision this card makes.
- **The card** is in `EN PROCESO`, and goes to `EN PRUEBA` when the branch is pushed. It stays there until a notification reaches a phone of each system, which needs the owner's accounts (§7).

## Refinements of the spec

**R1. Two forms of the token, one rule.** Expo's own check of a token, `isExpoPushToken` in `expo-server-sdk`, takes `ExponentPushToken[…]`, `ExpoPushToken[…]` and a bare UUID. The app gets its token from `getExpoPushTokenAsync`, which gives the first form today. `PushToken` takes the two bracketed forms: the prefix, `[`, 1 or more printable ASCII characters other than a space, `[` and `]`, then `]`, at most 200 characters in all. It refuses the bare UUID, which the app never sends. Any other is `VALIDATION_FAILED` at `token`, `is not valid`, quoting nothing (§3.15).

**R2. No push beside the deletion warning.** The BAR-112 plan carried "a push notice beside the warning" to this card. This card does not build it: the spec names four kinds, and `SendNotification` sends one of them, none of which is about the account; a fifth push would depart from the approved spec. The spec's warning is the email (§3.11), which reaches the person whether or not a phone of theirs is signed in, since asking for the deletion ends every live session and so silences every phone until the person signs in again (§3.10, §3.15). A push about the account would need a spec of its own.

**R3. Only `notify` reads the push service's variables in this stage.** `INGEST_EXPO_PUSH_URL` and `INGEST_EXPO_ACCESS_TOKEN` are required by the command that sends, `notify`, which has a configuration of its own (S9), as `barras-api migrate` has. `barras-ingest` with no command takes them with the first job that sends, in a later stage: a field that nothing reads would fail `just lint`. So the binary that serves boots with or without them. The ingest service's task definition carries both, and the owner runs `notify` as a one-off task of that family with its command overridden, so the deploy keeps its image current (S13). The e2e checks of `.env.example` count the variables of `NotifyConfig` as variables `barras-ingest` reads.

**R4. A token written for a session that is gone writes nothing.** The principal's session comes from a verified access token, so its row exists unless the purge deleted the person within the token's 15 minutes. The write inserts from `barras.sessions` where the session is the asker's and belongs to the person, so it writes nothing then and answers 200, as the token would have been deleted with the session. A purge that lands between the read and the insert fails the foreign key, SQLSTATE 23503, which answers `SETTINGS_UNAVAILABLE` as every other write of settings does today. A closed but not deleted session's token is written: it is never a target (§3.15), and the daily job deletes it.

**R5. Two sessions that write one token at once: the later wins.** The transaction deletes the token's row of any other session, then upserts this session's. When two sessions write the same token at once, the second insert waits for the first transaction, then fails the unique index on `token` with SQLSTATE 23505. The store runs its transaction once more, which then sees the first row and moves it. A second 23505 answers `SETTINGS_UNAVAILABLE`.

**R6. A switch written for a person who is gone answers as the other settings do.** Writing a preference for a person the purge deleted fails the foreign key and answers `SETTINGS_UNAVAILABLE`, as the four writes of `barras.user_settings` do today. Their access token ends within 15 minutes, and no refresh follows it.

## Settled points

**S1. The domain of settings.** Each type owns its rules and is tested directly:

- `NotificationKind`, a `FixedCode`: `price_alerts`, `trends`, `news`, `goals`, in that order (`ALL`), and `default_enabled`: on, on, off, on (§3.14).
- `Notifications`, the four switches as a person stands: built from the choices stored, each kind once, and read as the four kinds in order, each with `enabled`, its choice or its default. `Settings` carries it as `notifications`, and `Settings::new_person()` holds no choice.
- `PushToken`, built by `PushToken::new(&str) -> Result<PushToken, PushTokenError>` by the rule of R1. `PushTokenError` names the rule broken, never the input. Its `Debug` shows `******`; `as_str` hands the value to the adapters alone.
- `Notification { title, body }` and `NotificationTexts { es, en }`, with `in_language(Option<Language>) -> &Notification`: Spanish when none is chosen (BAR-96 spec §3.7).
- `Delivery`, the service's word on one message: `Taken`, `Unregistered`, or `Refused(PushRefusal)`, where `PushRefusal` is `MessageTooBig`, `MessageRateExceeded`, `MismatchSenderId`, `InvalidCredentials`, `Other` or `Unanswered`, each with a stable snake_case code; `Unanswered` is a message of a request that failed after an earlier request of the same send was taken, or that was never sent after it (S6).
- `SendOutcome`: `KindOff`, `NoToken`, or `Sent { taken, refused: Vec<PushRefusal>, unregistered, unregistered_left }`, where `unregistered_left` counts the tokens the service no longer knows that could not be deleted (S3).
- `SettingsError` gains `PushUnavailable(Cause)`, code `PUSH_UNAVAILABLE`, kind unavailable: the push service could not be reached, or refused the request whole, before it took any request of the send (S6). No route answers it; `notify` prints it.

**S2. The ports.** `SettingsStore` gains one method, and settings gains two ports:

```rust
// SettingsStore
/// Stores the person's choice for `kind`, then answers their settings: two statements, since a
/// read in the upsert's statement would not see the row it writes.
async fn set_notification(
    &self,
    user: UserId,
    kind: NotificationKind,
    enabled: bool,
) -> Result<Settings, SettingsError>;

#[async_trait]
pub trait DeviceTokenStore: Send + Sync {
    /// Keeps `token` for the session, moving it from any other session (R4, R5).
    async fn keep(&self, user: UserId, session: SessionId, token: &PushToken, now: OffsetDateTime)
        -> Result<(), SettingsError>;
    /// Removes the session's token; nothing when it has none.
    async fn forget(&self, user: UserId, session: SessionId) -> Result<(), SettingsError>;
    /// In one query: the person's choice for `kind`, their language, and the tokens of their live
    /// sessions at `now`.
    async fn targets(&self, user: UserId, kind: NotificationKind, now: OffsetDateTime)
        -> Result<Targets, SettingsError>;
    /// Deletes, in one statement, the tokens the service no longer knows, wherever they are.
    async fn forget_tokens(&self, tokens: &[PushToken]) -> Result<u64, SettingsError>;
    /// Deletes the tokens of sessions no longer live at `now`, and answers how many.
    async fn prune(&self, now: OffsetDateTime) -> Result<u64, SettingsError>;
}

pub struct Targets {
    pub choice: Option<bool>,
    pub language: Option<Language>,
    pub tokens: Vec<PushToken>,
}

#[async_trait]
pub trait PushSender: Send + Sync {
    /// Sends each message, answering one `Delivery` per message, in order.
    async fn send(&self, messages: &[PushMessage]) -> Result<Vec<Delivery>, SettingsError>;
}

pub struct PushMessage {
    pub token: PushToken,
    pub notification: Notification,
}
```

The store returns the person's choice, not the switch: the default is the domain's, applied by `Notifications`.

**S3. The use cases**, each one struct and one `execute`, with the clock where it needs the time:

- `SetNotification(user, kind, enabled) -> Settings`.
- `KeepPushToken(user, session, token) -> ()` and `ForgetPushToken(user, session) -> ()`.
- `SendNotification(user, kind, texts) -> SendOutcome`: reads the targets; stops with `KindOff` when the switch is off, or `NoToken`; sends the text of the person's language to each token; then deletes the tokens answered `Unregistered`, in one call, and counts the rest. Once the service has taken the request, the use case answers `Sent`, never an error: an error would invite its caller to try again, and a notification the phone showed would be sent twice. So a deletion that fails is counted in `unregistered_left`, which the caller logs; the next send meets the same answer and deletes it then.
- `PruneDeviceTokens() -> u64`.

The plan is not checked here: the stage that sends price alerts checks it (§3.14; ADR-0010).

**S4. The live session, by identity's rule.** A token is a target when its session is not revoked, was used after `now − idle` and started after `now − absolute`, the rule of a refresh (§3.6). The composition root hands `DeviceTokenRepository::new(pools, SessionLifetimes::STANDARD)` identity's lifetimes, and the repository asks `live_after(now)` for the two bounds, so the rule lives in identity alone (§3.21). `prune` deletes the tokens whose session fails the same rule, the negation of the targets' condition in SQL, which one test holds against the other.

**S5. The POST in the providers' template.** `ProviderClient` gains `post_json<T: DeserializeOwned>(&self, url: &Url, bearer: &BearerToken, body: &impl Serialize) -> Result<T, ProviderError>`:

- The body is serialized once, before the first attempt, and every attempt sends the same bytes, with `content-type: application/json` and `accept: application/json`.
- `BearerToken` is the adapter's: built from the value the composition root hands over, its `Debug` shows `******`, and its header value is marked sensitive, so that no log of reqwest or hyper shows it.
- `retrying` takes a policy. `Retry::Always`, the GET's, is today's rule. `Retry::UnlessSent`, the POST's, tries again a connection that could not be opened, `Timeout` with `NoConnectionWithin` or `Unavailable` with `ConnectionFailed`, a 5xx, `Unavailable` with `Status`, and a 429 by today's rule; never `Timeout` with `NoAnswerWithin` nor `Unavailable` with `ExchangeFailed` (§3.16; ADR-0044). The rule reads the cause's kind, so it stays inside the crate.
- The same metrics, one per attempt, and the same refusal of an origin that is neither `https` nor `http` on a loopback host.

**S6. Expo's adapter**, `ExpoPushSender` of `crates/adapters/providers/src/expo_push.rs`, provider `expo_push`, implements settings' `PushSender`:

- `ExpoPushSender::new(url: &SourceUrl, access_token: String, user_agent, settings, metrics)`. Its `Debug` names the host alone.
- Each request carries at most 100 messages, each `{"to", "title", "body"}`; a longer list goes in requests of 100, one after the other.
- The answer is `{"data": [...]}`, one result per message. `"status": "ok"` is `Taken`. `"status": "error"` reads `details.error` alone: `DeviceNotRegistered` is `Unregistered`, the four other codes their `PushRefusal`, any other `Other`. `message` is never read, since it quotes the token. A count of results other than the count of messages is `UnexpectedResponse`.
- A `ProviderError` is `SettingsError::PushUnavailable`, with it as its source.
- Only the first request's, though: once the service has taken a request, a later one that fails leaves its messages and those after it `Refused(PushRefusal::Unanswered)`, code `unanswered`, sends nothing more and logs its code at `warn`, so that the use case answers `Sent`, never an error (S3).
- Its attribution names Expo's push service and its link.

**S7. `RecordedSource` reads a request's body and headers.** A recorded request may carry `body`, compared with the request's as JSON values, and `headers`, each named header compared by its exact value. Both are optional, so the recordings that exist are unchanged. The push recordings name the body sent and `authorization: Bearer test-robot-token`, a value of the test alone.

**S8. The text of the test notification**, in `apps/ingest/src/notify.rs`, a fixed text the server writes for a person (ADR-0044). It says nothing the person owns and gives no advice (ADR-0022):

| | Title | Body |
| --- | --- | --- |
| `es` | Barras | Esta es una notificación de prueba. Si la ves, las notificaciones de Barras llegan a este teléfono. |
| `en` | Barras | This is a test notification. If you see it, Barras notifications reach this phone. |

**S9. The command `notify`.** `barras-ingest notify <user id> <kind>`, of `apps/ingest/src/notify.rs`:

- Its configuration, `NotifyConfig`, reads `APP_ENV`, `INGEST_DATABASE_URL`, `INGEST_EXPO_PUSH_URL` and `INGEST_EXPO_ACCESS_TOKEN`, in that order, by the rules of `IngestConfig`: one line per problem, naming the variable, never the value. `INGEST_EXPO_ACCESS_TOKEN` is a `Secret<String>`, handed to the adapter with `into_exposed()`.
- With `APP_ENV` `production`, it exits 1 with `notify is refused in production`, before it connects to anything.
- The user id is a canonical UUID and the kind one of the four codes; anything else, or another count of arguments, is the usage error of an unknown command, exit 2.
- It builds one pool of one connection, the `DeviceTokenRepository` with identity's lifetimes, `ExpoPushSender` with the user agent `barras-ingest/<version>` and a registry of its own, and the system clock, and runs `SendNotification` with the texts of S8.
- It prints one line to standard output and exits 0: `sent: <n> taken, <n> refused, <n> unregistered`, with each refusal's code, and `, <n> unregistered not deleted` when any; `nothing sent: the kind is turned off`; or `nothing sent: no live session has a push token`. A failure prints `the notification was not sent: <code>` to standard error and exits 1. No line names a token, an address or the person.

**S10. The job `prune_device_tokens`**, of `apps/ingest/src/device_tokens.rs`: daily at 03:30 Bogotá time, after `prune_ingest_runs`, with `RetryPolicy::STANDARD` and `STANDARD_DEADLINE`. It runs settings' `PruneDeviceTokens`, logs `the push tokens of ended sessions were deleted` with the count at `info`, and fails with `SETTINGS_UNAVAILABLE` when the store does. `binary_jobs` hands it in beside the others.

**S11. The migrations**, one per table, as §3.21 and the schema say:

- `barras.notification_preferences`: `user_id uuid NOT NULL REFERENCES barras.users ON DELETE CASCADE`, `kind text NOT NULL` with a CHECK on the four codes, `enabled boolean NOT NULL`, primary key `(user_id, kind)`.
- `barras.device_tokens`: `session_id uuid PRIMARY KEY REFERENCES barras.sessions ON DELETE CASCADE`, `user_id uuid NOT NULL REFERENCES barras.users ON DELETE CASCADE` with an index of its own, `token text NOT NULL UNIQUE` with a CHECK of at most 200 characters, `updated_at timestamptz NOT NULL`.

`int_cascade` lists both among the tables a person's deletion empties. `roles.sql` needs no change: its default privileges give `barras_api` and `barras_ingest` their rights on a new table.

**S12. The names in `openapi.json`.** The request bodies are `SettingsNotification { kind, enabled }` and `SettingsPushToken { token }`, as `SettingsHomePeriod` is named; `Settings` gains `notifications`, a list of `NotificationSetting { kind, enabled }`. `kind` or `enabled` missing or `null` answers `VALIDATION_FAILED`, `is required`; a kind not of the four, `is not one of the accepted values`; a token missing, `null` or not of R1's form, `is required` or `is not valid`.

**S13. Infrastructure.** Staging gains the variable `expo_access_token`, sensitive, and the secret `expo-access-token` that holds it, as `smtp-url` is made; the execution role may read it. The ingest service's task definition carries `INGEST_EXPO_PUSH_URL`, `https://exp.host/--/api/v2/push/send`, among its plain variables, as `INGEST_TRM_URL` is, and `INGEST_EXPO_ACCESS_TOKEN` among its secrets. `infra/README.md` says how to run `notify` as a one-off task of the ingest family with its command overridden, and that the token is a robot user's with the least role that can send.

## Tasks

Each task ends green under `just lint`, `just test` and the `int_` and `e2e_` targets it touches, in one or two commits. The plan enters with Task 1.

### Task 1: the domain of notifications

**Files:** `crates/modules/settings/src/domain/` (`notification_kind.rs`, `notifications.rs`, `push_token.rs`, `notification.rs`, `delivery.rs`, `errors.rs`), `lib.rs`.

1. Test first, then build the types of S1 but `Settings`' new field: the kinds' codes, order and defaults; `Notifications` from choices, each kind once, read in order with defaults; `PushToken`'s two forms, its limits (empty inside, a space, a bracket, 201 characters), its error that quotes nothing, and its `Debug`; the text by language, Spanish by default; the refusals' codes.
2. `SettingsError::PushUnavailable` with its code and kind, asserted by code.

### Task 2: the preferences stored

**Files:** a migration, `crates/modules/settings/src/domain/settings.rs`, `ports/settings_store.rs`, `application/set_notification.rs`, `testing.rs`; `crates/adapters/postgres/src/settings/settings_repository.rs`, `tests/int_settings.rs`, `tests/int_cascade.rs`; `.sqlx/`; every other place that builds a `Settings`.

1. The migration of `notification_preferences` (S11).
2. `Settings` gains `notifications`; every constructor, mapper and fake changes in this one task (`grep` for `Settings {` and `new_person`).
3. `read` becomes one statement that answers a row for every person, with or without a row of `user_settings`, the switches as two arrays of codes, on and off. Each write that answers `Settings` returns the same arrays. The repository's header says that `set_notification` takes two statements, and why (S2).
4. `SetNotification` with the fake store; `int_settings`: a switch stored and read back, moved twice, read for a person with no `user_settings` row; the CHECK refuses a code that is not a kind; `int_cascade`.

### Task 3: the route of the preferences

**Files:** `crates/adapters/http/src/settings/` (`dto/notification.rs`, `dto/settings.rs`, `routes.rs`), `src/tests/settings.rs`; `apps/api/src/settings.rs`; `apps/api/tests/e2e_settings.rs`; `openapi.json`; `crates/modules/settings/README.md`.

1. `PUT /api/v1/settings/notifications` with `SettingsNotification` (S12), access `settings:write`, codes `VALIDATION_FAILED` and `SETTINGS_UNAVAILABLE`; `Settings` answers `notifications` on every route that answers it.
2. e2e: the four kinds read with their defaults; a switch moved and read back by `GET /api/v1/settings`; each 422 of S12; 503 `SETTINGS_UNAVAILABLE` offline; 401 without a token.
3. `just openapi`; the module README lists the route, the use case and the table.

### Task 4: the tokens stored

**Files:** a migration; `crates/modules/settings/src/ports/device_token_store.rs`, `application/keep_push_token.rs`, `forget_push_token.rs`, `testing.rs`; `crates/adapters/postgres/src/settings/device_token_repository.rs`, `tests/int_device_tokens.rs`, `tests/int_cascade.rs`; `.sqlx/`.

1. The migration of `device_tokens` (S11).
2. `DeviceTokenStore` (S2), its fake, `KeepPushToken` and `ForgetPushToken` with the fake.
3. `DeviceTokenRepository::new(pools, lifetimes)` (S4), each method by S2, R4 and R5.
4. `int_device_tokens`: a token kept, replaced, moved from another session, moved onto a session that holds a token already; the session of another person writes nothing; a session gone writes nothing; `forget` with and without a token; `targets` answers the choice, the language and the tokens of live sessions alone, a revoked, an idle and an expired session's left out; `prune` deletes exactly those three; `forget_tokens` deletes the tokens named; `int_cascade`.

### Task 5: the routes of the tokens

**Files:** `crates/adapters/http/src/settings/` (`dto/push_token.rs`, `routes.rs`), `src/tests/settings.rs`; `apps/api/src/settings.rs`; `apps/api/tests/e2e_settings.rs`; `openapi.json`; the module README.

1. `PUT` and `DELETE /api/v1/settings/push-token` (§3.19), each `data: null`; the session from `SignedIn`'s principal.
2. e2e: a token kept answers 200 and is stored for the asker's session alone; a second `PUT` replaces it; `DELETE` twice answers 200; each 422 of S12; 503 offline; and no answer of any route quotes the token.
3. `just openapi`; the README.

### Task 6: sending, through the ports

**Files:** `crates/modules/settings/src/ports/push_sender.rs`, `application/send_notification.rs`, `application/prune_device_tokens.rs`, `testing.rs`.

1. `PushSender` and its fake, which answers a `Delivery` per message as told, or an error.
2. `SendNotification` (S3) with fakes: nothing sent for a kind off, by choice or by default, or with no token; a kind on by default sends; the text of the person's language, Spanish when none; one message per token; the unregistered tokens deleted in one call; a deletion that fails counted in `unregistered_left`; a refusal counted by code; `PUSH_UNAVAILABLE` when the sender fails; `SETTINGS_UNAVAILABLE` when the read does, and nothing sent.
3. `PruneDeviceTokens` with the fake.

### Task 7: a POST in the providers' template

**Files:** `crates/testkit/src/recorded_source.rs`; `crates/adapters/providers/src/client.rs`, `retry.rs`, `bearer.rs`, `lib.rs`, `src/tests/`, `tests/fixtures/sample/`.

1. `RecordedSource` matches a recorded `body` as JSON and recorded `headers` by value (S7); its tests: a body or a header that differs is a request it has no answer for, and the recordings that exist still load.
2. `BearerToken`, its `Debug`, and `post_json` with `Retry::UnlessSent` (S5).
3. Against recorded sources: a 503 then a 200 is tried again; a 429 then a 200 is tried again; an answer later than the timeout is tried once alone, `PROVIDER_TIMEOUT`; a connection refused at a closed port is tried three times; the body and the `Authorization` header reach the source; the GET's rule is unchanged.

### Task 8: Expo's adapter

**Files:** `crates/adapters/providers/Cargo.toml`, `src/expo_push.rs`, `src/lib.rs`, `src/tests/expo_push.rs`, `tests/fixtures/expo_push/`; `crates/workspace-hack`, `Cargo.lock`.

1. The providers adapter takes `barras-settings`; `just hakari`.
2. `ExpoPushSender` (S6), test first against recordings: a message taken; one refused inside a 200, by its code; `DeviceNotRegistered`; an unknown code as `Other`; a 429 then a 200; a timeout not tried again, `PUSH_UNAVAILABLE`; a count of results that differs, `PUSH_UNAVAILABLE`; 101 messages in two requests, the deliveries in order.
3. The recordings are written by hand from the spike's answers and the service's documentation, the token in each a made-up one: the spike, with no access token, could send to no real device, so a message taken is recaptured when the owner's accounts allow (§7).

### Task 9: the job `prune_device_tokens`

**Files:** `apps/ingest/Cargo.toml`, `src/device_tokens.rs`, `src/lib.rs`, `tests/e2e_device_tokens.rs`.

1. `apps/ingest` takes `barras-settings`; `just hakari`.
2. The job of S10, handed in by `binary_jobs`.
3. Its test: one `run` with a `FixedClock` on a Postgres container, the tokens of a revoked, an idle and an expired session deleted, a live one kept; the code when the database cannot answer.

### Task 10: the command `notify`

**Files:** `apps/ingest/src/notify.rs`, `cli.rs`, `config.rs`, `tests/e2e_notify.rs`, `tests/e2e_process.rs`; `.env.example`.

1. `NotifyConfig` and the command of S9, the texts of S8.
2. `.env.example` gains both variables; the two checks of `.env.example` in `e2e_process.rs` count `NotifyConfig::VARIABLES` as the binary's.
3. `e2e_notify`, the binary against a Postgres container and a recorded source: sent, printing the counts and no token; the kind turned off, nothing sent; no token, nothing sent; refused with `APP_ENV` `production`, before any request; an empty environment naming the four variables; a user id or a kind that is not valid, exit 2.

### Task 11: infrastructure and docs

**Files:** `infra/staging/` (`main.tf`, `variables.tf`, `iam.tf`), `infra/modules/secrets/`, `infra/README.md`; `CLAUDE.md`; `docs/specs/2026-11-15-barras-foundation-design.md`; `docs/glossary.md`; `crates/modules/settings/README.md`; `crates/adapters/providers/README.md` when it lists the providers.

1. S13, under `just infra-check`.
2. `CLAUDE.md`: "Every request is a GET" gives way to the GET and the POST of S5; the variables, `INGEST_EXPO_PUSH_URL` and `INGEST_EXPO_ACCESS_TOKEN`, read by `notify`; the job `prune_device_tokens`, the command `notify` and the push adapter; the providers' metric names, `expo_push`.
3. The foundation design and the glossary where they name the push service or the tokens; the README of each crate touched.
4. `just verify` and `just test-int`, then the review and the security audit.

## Merge Danger

- The next `tofu apply` of staging asks for `expo_access_token`: the owner makes Expo's robot user, with the least role that can send, and its token first. Until then, staging runs as it does: `barras-ingest` serves without the two variables (R3), and `STAGING_DEPLOY` is off.
- Two new tables, and nothing in a table that exists changes. `Settings` gains a field, which an app that does not know it ignores.
- No notification has reached a phone: that waits for the owner's accounts, Apple's push key and Firebase's in Expo, and the card stays in `EN PRUEBA` until then (§7).

## Carried to later cards

- The jobs that send: the price alerts, which check the plan (§3.14), the trends, the news and the goals, each through its own port and a bridge in `barras-ingest` (§3.16).
- The service's receipts, read some time after a send (§3.16).
- A push about the account, such as one beside the deletion's warning: it needs a spec of its own (R2).
- The recording of a message taken, captured again against the real service once the owner's accounts allow (Task 8).
