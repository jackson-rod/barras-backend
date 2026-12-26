# BAR-112: the deletion of the account, implementation plan

Date: 2026-12-20. Spec: [BAR-97 spec](../specs/BAR-97-menu-and-profile.md), approved.

The spec says what BAR-112 builds (§3.22, point 2):

- Asking for the deletion of the account, and cancelling it (§3.10; ADR-0045).
- `deletionDueAt` on `Me`, so that a person who signs in again sees the deletion pending (§3.10).
- The job `purge_accounts` of `barras-ingest`, which warns, then deletes (§3.11).
- Every foreign key to a user cascading, the indexes the deletion needs, and `FOR KEY SHARE` in the daily snapshots' read (§3.11).
- What is kept, `retained_consents` and `account_deletions`, under a key of its own, and the command that finds it (§3.12).
- The deletion trail's three other facts, in both binaries (§3.11).
- The rights of `barras-ingest` on the refresh tokens and the passkeys (§3.11).
- The routes of §3.19 and the tables of §3.21 that belong to these, the tests of §6 that touch them, and the docs of §8.

BAR-28 left it the two other checked writes, `account_deletion` as a reason that something writes, the trail's three other facts, its implementation in `barras-ingest`, and `deletionDueAt`. The notifications are BAR-31's: no push token, no `INGEST_EXPO_*` variable here.

What §10 leaves to the plan and this plan settles: the texts of the two emails (S4), the type names in `openapi.json` (S12), the deletion's statement timeout and how it is measured (S7), how `retained-consents` runs deployed and what trace it leaves (S10), a sign-in that meets the job (S8), and the size of a batch and how a held row is passed over (S6).

The ADRs that bind it: ADR-0045, accepted; ADR-0047 (the checked writes); ADR-0003 (ports, and no logging in a module), ADR-0005 and ADR-0006 (codes), ADR-0007 and ADR-0030 (SQL, migrations), ADR-0013 and ADR-0035 (jobs), ADR-0039 (a step that must happen whole is one port method; what can fail is read before what is spent), ADR-0040 (email).

It adds two migrations, two routes, one job, one command and three variables, `API_RETENTION_KEY`, `INGEST_SMTP_URL` and `INGEST_EMAIL_FROM`. No crate enters from crates.io: `apps/ingest` takes `barras-identity`, a member already.

## How the work runs

- **One pull request**, `feat/BAR-112-account-deletion`, from `develop` at `d9ceb25`.
- **One task at a time, test first** (`ub-mode`). Errors are asserted by `code`, never by message (ADR-0017).
- **Every commit compiles and passes the hooks.** A query's `.sqlx/` file is committed with it (`just db-prepare`), a route's change of `openapi.json` too (`just openapi`), and a change of dependencies with what `just hakari` writes.
- **A port method changes its signature once.** The final signatures are below, under S2 and S3.
- **A migration enters with the repository that writes it and the tests that hold it.**
- **Docs move with the code.** The design, the schema and the glossary came with the spec; the module README, `CLAUDE.md`, `infra/README.md` and `.env.example` change here.
- **No new ADR.**
- **The card** is in `EN PROCESO`, and goes to `EN PRUEBA` when the branch is pushed (ADR-0025).

## Refinements of the spec

**R1. A second request starts the clock again.** `requested_at` takes the time of the newest request, not the first: the 7 days after which a deletion goes ahead unwarned count from the person's newest word. So a request of 24 hours made on the tenth day of a 30 days' wait is still warned. The job writes `warned_at` only on the request it read, matched by its `requested_at` and its `due_at` (§3.11).

**R2. The request reads the address before its transaction.** The use case reads the person's account, then digests the address under the retention key, then hands the digest to the store's one step. Barras never changes an address: no route does (§9 Q5), and linking Apple or Google never rewrites `barras.users.email`. A person deleted between the read and the step is found gone by the step, which answers `SESSION_ENDED` (§3.10).

**R3. The digest is its own type.** `RetentionDigest`, not `AddressDigest`, so that the sign-in's digest can never be stored in its place. `account_deletions` has no unique index on it: one address can sign up and be deleted twice, two users with two ids.

**R4. The job has ports of its own.** The routes use `DeletionStore`; the job uses `PurgeStore` and `DeletionMailer`. The Postgres adapter's one `DeletionRepository` implements both stores, and each binary is handed only the port it uses (§3.11).

**R5. A row held by someone else is passed over, not failed.** The purge's lock skips a row someone else holds, and the account waits for the next run, 15 minutes later (§3.11). Only an account whose transaction fails counts towards `ACCOUNT_PURGE_FAILED`, which is a code of `barras-ingest`'s job: identity's use case reports how many failed, and the job fails the run on it.

**R6. Every sign-in locks the user it signs in.** Each read of the user a sign-in will start a session for takes `FOR KEY SHARE`: by the email code, by Apple or Google, and by a passkey, whose sign-in reads its user before it touches the passkey (S8). Without the lock, a passkey's sign-in that updates its passkey and then inserts its session deadlocks with a purge that deletes the user and then cascades to that passkey.

**R7. A run has a time budget.** The job's deadline is the standard 10 minutes, and an email can take about 31 seconds when the mail server fails (S6). So a run starts no warning after 4 minutes and no deletion after 8; what is left waits for the next run. The accounts whose purge failed last are tried after every other, so that purges that always fail do not spend each run before the ones behind them; the process remembers them, and a restart learns them again (BAR-44).

**R8. The proof is found per deleted account.** `FindRetainedConsents` answers, for each account deleted under the address, when it was deleted and the versions of the consent it accepted with their times, so that two accounts of one address are never mixed (§3.12).

## Settled points

**S1. The domain,** in `crates/modules/identity/src/domain/deletion.rs`, pure:

- `DeletionTiming`: `In30Days` and `In24Hours`, codes `in_30_days` and `in_24_hours`; `due_at(now)` is now plus 30 days or 24 hours.
- `PendingDeletion { requested_at, due_at, warned_at: Option<OffsetDateTime> }`, a deletion not completed.
- `WARNING_NOTICE`, 24 hours: no account goes less than this after its warning left. `UNWARNED_GRACE`, 7 days: after it a due deletion goes ahead unwarned.
- `request(pending: Option<PendingDeletion>, due_at, now) -> PendingDeletion`: `requested_at` is `now` (R1); `warned_at` is kept only when a warned deletion was pending and the new `due_at` is not earlier than its own; otherwise it is empty, so the job warns again (§3.10).
- `warned_due(due_at, now)`: the later of `due_at` and `now + WARNING_NOTICE`, the time the warning names and the job writes (§3.11).
- `may_go(&PendingDeletion, now)`: its `due_at` has come, and it was warned or `UNWARNED_GRACE` has passed since `requested_at`. The job asks it to choose the rows, and the store asks it again on the locked row (§3.11).
- `RetentionDigest`, in `digests.rs`: 32 bytes, its `Debug` `RetentionDigest(******)`, since the digest of an address under a key that never changes finds its person for good.

`Account` gains `deletion_due_at: Option<OffsetDateTime>`, the `due_at` of the deletion pending, `None` when none is.

**S2. The routes' ports,** in `crates/modules/identity/src/ports/`:

```rust
/// deletion_store.rs: what the routes and the command write and read of a deletion.
#[async_trait]
pub trait DeletionStore: Send + Sync {
    /// One transaction: `live_asker`, the pending deletion read `FOR UPDATE`, `deletion::request`,
    /// the row written, every live session ended with `account_deletion`. `SessionEnded` when the
    /// person or the session is gone.
    async fn request(&self, asker: Asker, digest: RetentionDigest, due_at: OffsetDateTime, now: OffsetDateTime,
        lifetimes: SessionLifetimes) -> Result<Requested, IdentityError>;
    /// One transaction: `live_asker`, then the pending deletion deleted. Answers whether one was.
    async fn cancel(&self, asker: Asker, now: OffsetDateTime, lifetimes: SessionLifetimes)
        -> Result<bool, IdentityError>;
    /// The completed deletions under the digest, the oldest first, each with its consents kept.
    async fn retained(&self, digest: &RetentionDigest) -> Result<Vec<RetainedProof>, IdentityError>;
}

pub struct Requested { pub due_at: OffsetDateTime, pub apple_linked: bool }
pub struct RetainedProof { pub deleted_at: OffsetDateTime, pub consents: Vec<RetainedConsent> }
pub struct RetainedConsent { pub version: ConsentVersion, pub accepted_at: OffsetDateTime }

/// retention_digester.rs: the digest of an address under the retention key. It cannot fail.
pub trait RetentionDigester: Send + Sync {
    fn address(&self, address: &EmailAddress) -> RetentionDigest;
}
```

`request` and `cancel` take the session lifetimes as the other checked writes do, `live_asker` needs them, and the use cases hand them `SessionLifetimes::STANDARD`. `Revocation` gains `AccountDeletion`, the row's `account_deletion`, which BAR-28's migration allows already.

`DeletionFact` gains `DeletionAsked { user, due_at }`, `DeletionCancelled { user }` and `AccountDeleted { user }`, beside `PasskeyRemoved`.

**S3. The job's ports:**

```rust
/// purge_store.rs: what the job reads and writes. Pages are in keyset order, so that a row the
/// run could not finish is never read twice in one run.
#[async_trait]
pub trait PurgeStore: Send + Sync {
    /// Deletions not completed and not warned, by `(requested_at, user)` after the cursor, with
    /// the address to warn.
    async fn unwarned(&self, after: Option<(OffsetDateTime, UserId)>, limit: u16)
        -> Result<Vec<UnwarnedDeletion>, IdentityError>;
    /// Writes `warned_at` and `due_at` on the deletion only when its `requested_at` and
    /// `due_at` are still those read. Answers whether it did.
    async fn mark_warned(&self, warned: Warned) -> Result<bool, IdentityError>;
    /// Deletions that `may_go` at `now`, by `(due_at, user)` after the cursor.
    async fn due(&self, now: OffsetDateTime, after: Option<(OffsetDateTime, UserId)>, limit: u16)
        -> Result<Vec<DueDeletion>, IdentityError>;
    /// One transaction (S7): the person locked `FOR UPDATE SKIP LOCKED`, then their deletion
    /// `FOR UPDATE`, which a request and a cancel change only under the person's lock; `may_go`
    /// asked again, the consents copied, the user deleted, the deletion completed.
    async fn purge(&self, user: UserId, now: OffsetDateTime) -> Result<Purge, IdentityError>;
}

pub struct UnwarnedDeletion { pub user: UserId, pub address: EmailAddress, pub requested_at: OffsetDateTime, pub due_at: OffsetDateTime }
pub struct Warned { pub user: UserId, pub requested_at: OffsetDateTime, pub due_at: OffsetDateTime, pub new_due_at: OffsetDateTime, pub at: OffsetDateTime }
pub struct DueDeletion { pub user: UserId, pub due_at: OffsetDateTime, pub warned: bool }
pub enum Purge {
    /// Deleted; the address it had, for the last email, and whether it had been warned.
    Deleted { address: EmailAddress, warned: bool },
    /// Someone else holds the person, or the person is gone: the next run sees.
    Passed,
    /// Cancelled, made again or moved later since it was read.
    NotDue,
}

/// deletion_mailer.rs: sends an email and waits for the mail server's answer. A failure is
/// logged by the binary, by its code, and answers `Unavailable`.
#[async_trait]
pub trait DeletionMailer: Send + Sync {
    async fn send(&self, email: IdentityEmail) -> Result<(), IdentityError>;
}
```

**S4. The two emails,** `IdentityEmail::deletion_warning(to, due_at)` and `IdentityEmail::deletion_completed(to)`, of the kinds `deletion_warning` and `deletion_completed`. The time is `moment_in_bogota`'s. The warning:

> Subject: Tu cuenta de Barras se borrará
>
> Hola:
>
> Pediste borrar tu cuenta de Barras. La borraremos el {moment}, hora de Colombia, con todos sus datos.
>
> Si cambias de opinión, entra a Barras antes de esa fecha y elige conservar tu cuenta.
>
> Si no lo pediste tú, entra a Barras y conserva tu cuenta.

The last email names the address the account had, which is what finds its proof later, Apple's relay included (§3.12):

> Subject: Borramos tu cuenta de Barras
>
> Hola:
>
> Borramos tu cuenta de Barras, la de {address}, con todos sus datos.
>
> Solo guardamos la prueba de los consentimientos que aceptaste, como pide la ley. La encontramos por esta dirección de correo.
>
> Si quieres volver, puedes crear una cuenta nueva cuando quieras.

The texts are written with `\n` line breaks, as the other two are, and the tests assert them whole.

**S5. The use cases,** each in `application/` with its own input and output:

- `RequestDeletion`, of `asker`, `signed_in_at` and `timing`: `recent_sign_in::check`, then the person's account (`AccountStore::me`), then the digest of its address (R2), then `DeletionStore::request` with `timing.due_at(now)`, then `DeletionAsked` on the trail. It answers `AccountDeletion { due_at, apple_linked }`.
- `CancelDeletion`, of `asker`: `DeletionStore::cancel`, then `DeletionCancelled` on the trail only when a deletion was pending, then the account, which it answers. Cancelling twice answers the same account.
- `FindRetainedConsents`, of an address: its digest, then `DeletionStore::retained` (R8).
- `PurgeDueAccounts`, whose input carries `stopped`, a `&(dyn Fn() -> bool + Sync)` that the job reads from its cancellation token: the warning step, then the deletion step (§3.11), and a `PurgeReport` of how many were warned, not warned, deleted, deleted unwarned, passed over, not due and failed, and how many last emails failed, with the first 10 errors of the marks and purges that failed, which the job logs by their code and their sources. It answers `Err` only when a page cannot be read; an account that fails is counted, and the next one goes on.
  - Before each account it asks `stopped`, and the time budget of S6, and ends the run's work when either says so.
  - Warning: each `UnwarnedDeletion` gets `IdentityEmail::deletion_warning(address, warned_due(due_at, now))`, `now` read from the clock for that email, not at the run's start, so that no notice is shorter than 24 hours by the run's own time; once `DeletionMailer::send` answers `Ok`, `mark_warned` with what it read. A send that fails is counted, and its deletion waits for the next run.
  - An unwarned deletion past its 7 days goes only when this same run tried to warn it and the send failed. So a warning that left, whose mark then failed, is never followed by the deletion before its 24 hours unless a later send fails too, and a warning step cut by its budget or by `stopped` leaves the rest to a later run.
  - Deletion: each `DueDeletion` goes to `PurgeStore::purge`; on `Deleted`, `AccountDeleted` on the trail at once, with no wait between the answer and the line, then `IdentityEmail::deletion_completed(address)`, whose failure is counted apart and fails nothing.
- Signing in cancels nothing; the sign-ins only answer `deletion_due_at` in their account (§3.10).

**S6. A run's size.** Pages of 50, read in keyset order, one account at a time: a module has no runtime to run two at once, and 15 minutes between runs is room enough. The run reads the clock at its start; it starts no warning once 4 minutes have passed, and no deletion once 8 have (R7). An email takes at most about 31 seconds: three attempts of a 2-second connect and a 10-second deadline, with two waits of jitter between them (ADR-0040). So the last deletion and its email end before the 10 minutes of `STANDARD_DEADLINE`. The job is on `Every(15 minutes)` with `RetryPolicy::STANDARD`. It hands the use case its cancellation token's `is_cancelled` as `stopped`, so a deploy's SIGTERM or the deadline ends the run before its next account, and the runner's abort, 6 seconds later, finds at most one account in flight. A run cut inside a purge drops its transaction, which the tests of S15 hold. What an abort can still lose, as spec §3.11 accepts for a process that stops: the trail's line and the last email of an account whose commit had landed, and the mark of a warning that had left, which the next run sends again.

**S7. The deletion's statement timeout.** `purge` starts its transaction with `SET LOCAL statement_timeout = '30s'`, a ceiling for a pathological person; the pool's 5 seconds hold every other statement. What it takes is measured by an `int_` test of the Postgres adapter, `tests/int_purge_size.rs`, on a person at every limit: the shape of the largest person of `load_dashboard` (50 accounts and 50 investments of 50 movements each, 400 days of snapshots in three classes and four currencies), 5 passkeys, 50 sessions of 3,000 refresh tokens each, a chain a month long of rotations every 15 minutes, and 10,000 other people with an account, an investment and a session each, so that a missing index shows as a scan. A person has no cap on sessions, so this shape is a heavy one, not a bound: the 30 seconds are the bound. Task 6 runs the fill once as a spike before the assert is written. The test then fails unless the purge commits within 5 seconds, since a snapshot batch and a sign-in wait for its lock with their own 5, and prints what it took, which goes to the pull request's Evidence. If the spike comes near 5 seconds, the plan comes back here before the assert is fixed. (Since [BAR-118](BAR-118-faster-purge.md) the batch passes over the person instead of waiting, and the assert is of 10 seconds.)

**S8. A sign-in that meets the job** (§10). A sign-in either signs the person up anew or fails cleanly, never half:

- The reads of the user that a sign-in starts a session for take `FOR KEY SHARE`: `address_user`, the read of `address_user_or_new` after an insert that found the address held (when that read finds no one, the purge having deleted them meanwhile, it inserts once more and signs up a new user), `subject_user` joined to `barras.users` (`FOR KEY SHARE OF u`), and the passkey's sign-in, which reads its user so before it updates its passkey (R6).
- When the purge holds the person first, the read waits, then finds no one: the email code and Apple or Google sign up a new user, since every sign-in carries its consent's version; the passkey answers `PASSKEY_INVALID`, its passkey gone.
- When the sign-in holds the person first, the purge passes over them, and the next run finds the deletion still due: signing in cancels nothing.
- A refresh locks its session alone, never the person. One before the purge makes the purge's cascade wait, then delete the new token too; one after finds its session gone, `SESSION_ENDED`.
- An `int_` test runs each of the four each way round, with the purge holding its transaction open, as BAR-28's tests of two closes do.
- Any other write that meets the purge fails as an outage does (§3.20).

**S9. The retention key.** `API_RETENTION_KEY`, 32 bytes in standard base64, a `Secret` of `barras-api`. The crypto adapter's `RetentionDigests::new(key)` implements `RetentionDigester`: HMAC-SHA256 of the same message as the address's digest, under its own key. Outside `APP_ENV=local` the binary refuses `.env.example`'s key by its SHA-256, through `Environment::refuse`, as `API_HMAC_KEY`'s. The key never changes, since a new one makes every digest kept useless: `infra/` makes it with `random_bytes` under `prevent_destroy`, and `infra/README.md` tells the owner to keep a copy apart from the database's backups. `TestKeys` gains `retention_key`. The retention digest is the HMAC of the same message as the sign-in's digest, so under the same bytes the two are equal: the binary refuses an `API_RETENTION_KEY` whose fingerprint is `API_HMAC_KEY`'s, through `Environment::refuse`, in every `APP_ENV`.

**S10. `barras-api retained-consents`.** It reads `APP_ENV`, `API_DATABASE_URL` and `API_RETENTION_KEY` alone, and one line of its standard input, the address. It prints each account deleted under it, `deleted <time>`, then each consent kept, `  <version> accepted <time>`, the times in RFC 3339; with none, `nothing is kept for this address`. An address that is not valid fails it, exit 1, with a line that does not quote it. It logs nothing.

- Deployed, the address must never be an argument or a variable: `aws ecs run-task` takes no standard input, and its overrides are kept in CloudTrail.
- Staging holds no real person, so nothing needs it there. In production it needs a shell in a task: ECS Exec, whose sessions CloudTrail records, which is the trace of who ran it. Turning ECS Exec on is a choice about the AWS account, left to BAR-61, with the backup's restore steps.

**S11. The trail.** Each fact is one `info` line, `a deletion`, after its commit, with `fact` and the ids alone: `deletion_asked` with `user_id` and `due_at`, `deletion_cancelled` and `account_deleted` with `user_id`, and `passkey_removed` as it is. `barras-ingest` gets its own `LoggedDeletions`, in `apps/ingest/src/deletion_trail.rs`: no app may depend on another, and the logger is the binary's.

**S12. The types in `openapi.json`:** `DeletionRequest`, the body, with `timing`, a `DeletionTiming` of `in_30_days` or `in_24_hours`; `AccountDeletion`, the answer, with `dueAt` and `appleLinked`; and `Me`'s `deletionDueAt`, a date-time or `null`. The operations are `request_deletion` and `cancel_deletion`, tagged `identity`.

**S13. The variables and `infra/`.** `API_RETENTION_KEY` (S9); `INGEST_SMTP_URL`, a `Secret`, by the rule of `SmtpMailer`, and `INGEST_EMAIL_FROM`, by the rule of `API_EMAIL_FROM`. `.env.example` gains the three, the retention key a fresh one of its own. In `infra/staging` the ingest service takes the secret `smtp-url` that the api has and the email's sender, the api the new secret `retention-key`, and the execution role may read it. `barras-ingest` registers its mailer's metrics as `smtp`. The process tests hand each binary its new variables, and the e2e test of `.env.example` holds them.

**S14. The catalog test,** `crates/adapters/postgres/tests/int_cascade.rs`, after every migration. The deletion's path is `barras.users` and every table that a cascading foreign key ties to it, walked to the end: today identity's five tables, settings' two, capital's four and `refresh_tokens` through `sessions`. It fails when a foreign key from another table into the path does not cascade, and when a foreign key into the path has no index without a predicate whose first column is one of its own, by which the cascade finds the rows: so `investment_movements`' pair `(investment_id, user_id)` is served by its index on `(investment_id, occurred_at)`. `refresh_tokens.replaced_by`, a table's reference to itself, keeps `NO ACTION`, since a chain's tokens go with their session together, and gets its index.

**S15. Dropped at each wait.** `request`, `cancel` and `purge` each join BAR-109's and BAR-111's tests: dropped at each of its waits, on `same_thread_url()`, none leaves a transaction open or anything half written.

**S16. The rights of `barras-ingest`.** `roles.sql` revokes them on `barras.refresh_tokens` and `barras.passkeys` when each exists, as `barras_owner`, and keeps `sessions`. `crates/adapters/postgres/tests/int_roles.rs` runs the real file twice, before and after the migrations, which run as `barras_owner`, as in staging. The testkit gains `PostgresContainer::psql_script(script, env)`, which hands psql the script on its standard input with `ON_ERROR_STOP` and the passwords in its environment, since `--command` takes no `\getenv`. Then, as `barras_ingest`, reading either table answers SQLSTATE 42501 and reading `sessions` does not; `purge` deletes a person with passkeys and refresh tokens whole, since a cascade runs with the rights of the table's owner; and the snapshots' `record`, with its new `FOR KEY SHARE`, which asks for `UPDATE` on `barras.users`, still writes.

**S17. These reads and writes use the primary,** the job's pages included: each decides a write.

## Tasks

Each task ends green under `just lint`, `just test` and the `int_` and `e2e_` targets it touches, in one or two commits.

### Task 1: the domain

**Files:** Create `crates/modules/identity/src/domain/deletion.rs`. Modify `domain/{mod,digests,identity_email}.rs` and `lib.rs`.

1. Red, then green: `DeletionTiming` and its codes, `due_at` for each timing; `request` with nothing pending, with a warned deletion moved later, moved earlier and kept; `warned_due` before and after the 24 hours; `may_go` due and warned, due and unwarned within 7 days and past them, not due.
2. `RetentionDigest`, whose `Debug` shows no byte.
3. The two emails of S4, their texts asserted whole, the warning's time read in Bogotá across midnight UTC; `EmailKind` gains their codes.

### Task 2: the routes' ports and use cases

**Files:** Create `ports/{deletion_store,retention_digester}.rs` and `application/{request_deletion,cancel_deletion,find_retained_consents}.rs`. Modify `ports/deletion_trail.rs`, `ports/mod.rs`, `application/mod.rs`, `lib.rs`, `testing.rs` and `apps/api/src/deletion_trail.rs`, whose match must take the new facts.

1. The ports of S2, and fakes in `testing.rs` that apply `deletion::request` as the store will.
2. `RequestDeletion`: a sign-in older than 10 minutes answers `RECENT_SIGN_IN_REQUIRED` and reads nothing; an ended asker `SESSION_ENDED`; the trail records `DeletionAsked` after the store's success and nothing on a failure; the digest is the address's under the retention digester.
3. `CancelDeletion`: twice answers the same account; the trail records one `DeletionCancelled`.
4. `FindRetainedConsents`: the proof under its digest, nothing under another.
5. `LoggedDeletions` of `barras-api` writes the three new facts as S11 says, one test each.

### Task 3: the job's use case

**Files:** Create `ports/{purge_store,deletion_mailer}.rs` and `application/purge_due_accounts.rs`. Modify `ports/mod.rs`, `application/mod.rs`, `lib.rs` and `testing.rs`.

1. The ports of S3 and their fakes: a mailer that records and can fail by address, a store over a list of deletions.
2. The tests of spec §6 for `PurgeDueAccounts`: a warning once; the due time moved when the warning leaves late; nobody unwarned deleted before 7 days; a deletion changed while its email was leaving is not marked; a failure counted and the next account done; one last email per deleted account and none for a failure; a failed last email counted and the run `Ok`; `Passed` and `NotDue` counted apart; the time budget of S6 on a `FixedClock` the mailer advances; the warning's time read for each email; `stopped` asked before each account, so a run told to stop starts no other.

### Task 4: the retention digests

**Files:** Create `crates/adapters/crypto/src/retention.rs`. Modify `lib.rs`, `testing.rs` and its tests.

1. `RetentionDigests` over its own `HmacKey`: the same address gives the same digest, another key another, and neither equals the address's digest under `API_HMAC_KEY`.
2. `TestKeys.retention_key`.

### Task 5: the deletion's store

**Files:** Create a migration, `add_account_deletions`, and `crates/adapters/postgres/src/identity/deletion_repository.rs`. Modify `identity/mod.rs`, the identity account repository, `tests/int_identity.rs`, and, for `Account`'s new field, `crates/modules/identity/src/{domain/account,testing}.rs`.

1. The two tables of spec §3.11, with their comments.
2. `DeletionStore` on `DeletionRepository`, with `live_asker` first (S8 of BAR-28). Tests: a request ends every live session with `account_deletion`; a second one replaces the first as `deletion::request` says; a cancel removes it and a second cancel finds nothing; an ended asker and a person who is gone answer `SESSION_ENDED`; `apple_linked`.
3. `Account.deletion_due_at` (S1), read in every account the store answers, sign-ins included; the fakes answer it from their deletions.
4. The dropped-at-each-wait tests of `request` and `cancel` (S15).
5. `just db-prepare`.

### Task 6: the whole deletion

**Files:** Create a migration, `cascade_a_person_s_rows`, `tests/int_cascade.rs` and `tests/int_purge_size.rs`. Modify `deletion_repository.rs`, `capital/snapshot_repository.rs` and `tests/int_identity.rs`.

1. Red: the catalog test of S14 fails on today's schema; the migration makes it pass.
2. `PurgeStore` on `DeletionRepository`: a person with rows in every table is deleted whole and their consents kept; a request after the job answers `SESSION_ENDED` and the completed row stays; `Passed` while another transaction holds the person; `NotDue` after a cancel; the dropped-at-each-wait test of `purge`.
3. `FOR KEY SHARE` on the snapshots' `people`: a deletion and a snapshot batch at once, each way round, never fail the batch nor half delete.
4. A cancellation and the job at once: the deletion is either whole or not begun.
5. The measurement of S7: the fill run once as a spike, its figure reported, then the assert.
6. `just db-prepare`.

### Task 7: the sign-ins that meet the job

**Files:** Modify `account_repository.rs`, `passkey_repository.rs` and `tests/int_identity.rs`.

1. Red, then green: the four cases of S8, each way round, with the purge's transaction held open.
2. `just db-prepare`.

### Task 8: the routes and their wiring

**Files:** Create `crates/adapters/http/src/identity/dto/deletion.rs`. Modify `dto/me.rs`, `routes.rs` and its `IdentityUseCases`, `crates/adapters/http/src/tests/identity.rs`, `apps/api/src/{config,identity}.rs` and `apps/api/src/identity/tests.rs`, `.env.example`, `apps/api/tests/{e2e_identity,e2e_process,e2e_realtime,e2e_tls}.rs`, `crates/adapters/crypto/src/testing.rs` if `TestKeys` needs a helper, and `openapi.json`. `IdentityUseCases` gains two use cases, which `barras-api` must wire in the same commit to build.

1. `POST` and `DELETE /api/v1/me/deletion` as S12 says, with their codes; `Me.deletionDueAt`.
2. e2e through `TestClient` on fakes: each code, a body without `timing` or with another value, and the answer's shape.
3. `API_RETENTION_KEY` and its refusal outside `local` (S9); every environment the tests hand `barras-api` gains it, from `TestKeys`.
4. `IdentityPorts::wire` builds the deletion's store and the retention digests; `offline` answers `IDENTITY_UNAVAILABLE` from `Unwired`.
5. `just openapi`.

### Task 9: `barras-api`'s tests and the command

**Files:** Modify `apps/api/src/cli.rs` and `apps/api/tests/e2e_identity.rs`; create `apps/api/src/retained_consents.rs` and its process test.

1. The e2e tests of spec §6 against a Postgres container: every refresh token answers `SESSION_ENDED` after the request; signing in again shows `deletionDueAt` and cancelling clears it; the answers of a sign-in before proof are the same with and without a deletion pending.
2. `retained-consents`, run as a process test: an address with a deletion and one without; an address that is not valid quotes nothing.

### Task 10: `barras-ingest`

**Files:** Create `apps/ingest/src/{purge,deletion_mail,deletion_trail}.rs` and `apps/ingest/tests/e2e_purge.rs`. Modify `apps/ingest/{Cargo.toml,src/config.rs,src/lib.rs}`, the root `Cargo.toml`, `.env.example` and `apps/ingest/tests/e2e_process.rs`.

1. `INGEST_SMTP_URL` and `INGEST_EMAIL_FROM`.
2. The mailer's bridge: a failure logs `an email was not sent` with `email` and `code`, never an address.
3. The job of S6: `ACCOUNT_PURGE_FAILED` when an account failed, its two lines of counts.
4. `e2e_purge` against Postgres and Mailpit containers: a warning read back from Mailpit and its due time stored; a due person deleted whole, the last email naming the address, and the trail's line.
5. `just hakari`.

### Task 11: the rights and `infra/`

**Files:** Modify `infra/staging/sql/roles.sql`, `infra/staging/main.tf`, `infra/modules/secrets/main.tf`, `infra/staging/iam.tf`, `infra/README.md` and `crates/testkit/src/postgres.rs`; create `crates/adapters/postgres/tests/int_roles.rs`.

1. `psql_script` in the testkit.
2. Red: `int_roles` of S16 fails on today's `roles.sql`; the revokes make it pass.
3. The secret and the variables of S13; `just infra-check`.
4. The README: the retention key's copy, the roles task run again after the migrate.

### Task 12: the docs and the gate

**Files:** `crates/modules/identity/README.md`, `CLAUDE.md`, `docs/glossary.md`, `docs/schema/barras-schema.md`.

1. Each says what this plan changed: the routes, the job, the tables, the cascade, the variables, the command, the trail's facts, the sign-ins' locks.
2. `just verify` and `just test-int`.

## Merge Danger

- The cascade's migration validates each foreign key it makes again, which reads the table under a lock, and builds its indexes without `CONCURRENTLY`, which holds writes to the table while it runs. Both take moments at staging's size today; production starts after this.
- Staging boots neither binary until the owner applies `infra/` with the new secret and variables: `barras-api` refuses to start without `API_RETENTION_KEY`, and `barras-ingest` without `INGEST_SMTP_URL` and `INGEST_EMAIL_FROM`. Apply before the deploy that carries this.
- The roles task must run again after this deploy's migrate, or `barras_ingest` keeps its rights on `refresh_tokens` and `passkeys`.
- The binaries of today run on the new schema: they read none of the new tables, and a cascade only changes what a delete of a user does, which nothing does today.
- The retention key is made once and never changed; losing it makes every proof kept unreadable.

## Carried to later cards

- BAR-61: revoking the tokens Apple gave for a person deleted, the web page that asks for a deletion, the restore steps of a backup with the trail, how long the production logs are kept, and the way to run `retained-consents` in production (S10).
- BAR-60: how long the proof is kept, which the legal terms set.
- BAR-31: a push notice beside the warning.
- Billing: what happens to a subscription when its person is deleted.
