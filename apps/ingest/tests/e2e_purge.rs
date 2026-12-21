//! The job that warns and deletes accounts, run in process against a Postgres and a Mailpit
//! container of each test's own and a clock the test sets (BAR-112 plan S6, Task 10): the warning
//! that reaches the mail server and the time it set, then the person deleted whole, their last
//! email and the trail's line. Which deletions a run reaches is the use case's tests', and what a
//! purge deletes the repository's.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // integration test crate: every item is test code

mod support;

use std::net::SocketAddr;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::{Duration as Wait, Instant};

use barras_adapter_http::testing::fetch;
use barras_adapter_jobs::Job;
use barras_adapter_postgres::{DatabaseUrl, Pools, migrate};
use barras_adapter_providers::{ProviderMetrics, SmtpMailer, SmtpSettings, SmtpUrl};
use barras_identity::domain::deletion::warned_due;
use barras_identity::domain::email_address::EmailAddress;
use barras_identity::domain::identity_email::IdentityEmail;
use barras_ingest::Dependencies;
use barras_ingest::purge::PurgeAccounts;
use barras_kernel::FixedClock;
use barras_testkit::{MailpitContainer, PostgresContainer};
use serde_json::{Value, json};
use time::macros::datetime;
use time::{Duration, OffsetDateTime};
use tokio_util::sync::CancellationToken;

use crate::support::logged;

/// The person who asks for their account's deletion, and one who does not.
const ANA: &str = "01900000-0000-7000-8000-0000000000a1";
const BOB: &str = "01900000-0000-7000-8000-0000000000b1";
const ANA_ADDRESS: &str = "ana@example.com";

/// When Ana asked, 24 hours ahead.
const ASKED_AT: OffsetDateTime = datetime!(2026-12-01 12:00 UTC);

/// How long a test waits for an email to reach Mailpit.
const PATIENCE: Wait = Wait::from_secs(10);

/// A database and a mail server of the test's own, and the job on them.
struct Purge {
    database: PostgresContainer,
    mailpit: MailpitContainer,
    clock: Arc<FixedClock>,
    job: PurgeAccounts,
}

impl Purge {
    /// With Ana, who holds a session, a refresh token, a passkey and the consents, and asked at
    /// `ASKED_AT` for her account's deletion in 24 hours; and Bob, who holds a session and asked
    /// nothing.
    async fn start() -> Self {
        let database = PostgresContainer::start().await;
        let mailpit = MailpitContainer::start().await;
        let url = DatabaseUrl::parse(database.url()).unwrap();
        migrate(&url).await.unwrap();
        let pools = Pools::new("e2e_purge", &url, &url, NonZeroU32::new(2).unwrap());
        let dependencies = Dependencies::new(pools.clone()).unwrap();
        let metrics = ProviderMetrics::register(dependencies.metrics.registry()).unwrap();
        let smtp_url = SmtpUrl::parse(mailpit.smtp_url()).unwrap();
        let mailer = SmtpMailer::new(
            &smtp_url,
            "no-reply@barras.test",
            SmtpSettings::default(),
            &metrics,
        )
        .unwrap();
        let clock = Arc::new(FixedClock::new(ASKED_AT));
        let job = PurgeAccounts::new(&pools, mailer, Arc::clone(&clock) as _);
        let purge = Self {
            database,
            mailpit,
            clock,
            job,
        };
        purge.person(ANA, ANA_ADDRESS);
        purge.person(BOB, "bob@example.com");
        purge.database.psql(&format!(
            "INSERT INTO barras.passkeys (id, user_id, credential_id, record, created_at) \
             VALUES (uuidv7(), '{ANA}', sha256('ana passkey'::bytea), '{{}}', now()); \
             INSERT INTO barras.refresh_tokens (sha256, session_id, created_at) \
             SELECT sha256('ana token'::bytea), id, now() FROM barras.sessions \
             WHERE user_id = '{ANA}'; \
             INSERT INTO barras.account_deletions \
                 (id, user_id, address_digest, requested_at, due_at) \
             VALUES (uuidv7(), '{ANA}', sha256('ana'::bytea), to_timestamp({}), to_timestamp({}))",
            ASKED_AT.unix_timestamp(),
            (ASKED_AT + Duration::hours(24)).unix_timestamp(),
        ));
        purge
    }

    /// A person with a session and every version of the consent accepted.
    fn person(&self, id: &str, address: &str) {
        self.database.psql(&format!(
            "INSERT INTO barras.users (id, email, role, created_at) \
             VALUES ('{id}', '{address}', 'trader', now()); \
             INSERT INTO barras.sessions (id, user_id, created_at, last_used_at) \
             VALUES (uuidv7(), '{id}', now(), now()); \
             INSERT INTO barras.user_consents (user_id, consent_version_id, accepted_at) \
             SELECT '{id}', id, now() FROM barras.consent_versions"
        ));
    }

    /// The job run once at the clock's time: what it gave, its raw log and its lines.
    async fn run(&self) -> (Result<(), String>, String, Vec<Value>) {
        let (run, lines) = logged(self.job.run(CancellationToken::new())).await;
        let text = lines
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        (run.map_err(|error| error.code().to_owned()), text, lines)
    }

    /// Ana's deletion as the table holds it: when it was warned, when it is due and when it was
    /// completed, each in seconds since the epoch, or `none` while null.
    fn ana_s_deletion(&self) -> String {
        self.database.psql(&format!(
            "SELECT extract(epoch FROM warned_at)::bigint || ' ' || \
                    extract(epoch FROM due_at)::bigint || ' ' || \
                    coalesce(extract(epoch FROM completed_at)::bigint::text, 'none') \
             FROM barras.account_deletions WHERE user_id = '{ANA}'"
        ))
    }

    /// How many rows of `id` each table of a person holds.
    fn rows_of(&self, id: &str) -> String {
        self.database.psql(&format!(
            "SELECT (SELECT count(*) FROM barras.users WHERE id = '{id}') || ' ' || \
                    (SELECT count(*) FROM barras.sessions WHERE user_id = '{id}') || ' ' || \
                    (SELECT count(*) FROM barras.refresh_tokens t \
                       JOIN barras.sessions s ON s.id = t.session_id \
                     WHERE s.user_id = '{id}') || ' ' || \
                    (SELECT count(*) FROM barras.passkeys WHERE user_id = '{id}') || ' ' || \
                    (SELECT count(*) FROM barras.user_consents WHERE user_id = '{id}')"
        ))
    }

    /// The email whose subject is `subject`, as Mailpit's API gives it, once it has arrived.
    async fn email_about(&self, subject: &str) -> Value {
        let api: SocketAddr = self
            .mailpit
            .api_url()
            .trim_start_matches("http://")
            .parse()
            .unwrap();
        let deadline = Instant::now() + PATIENCE;
        loop {
            let list = fetch(api, "/api/v1/messages").await.json();
            let held = list["messages"].as_array().into_iter().flatten();
            if let Some(email) = held.into_iter().find(|email| email["Subject"] == subject) {
                let id = email["ID"].as_str().unwrap();
                return fetch(api, &format!("/api/v1/message/{id}")).await.json();
            }
            assert!(Instant::now() < deadline, "no email in time: {list}");
            tokio::time::sleep(Wait::from_millis(100)).await;
        }
    }
}

/// An email's text as it was written, whatever line ends the mail server gave it.
fn written(email: &Value) -> String {
    email["Text"].as_str().unwrap().replace("\r\n", "\n")
}

fn address() -> EmailAddress {
    EmailAddress::parse(ANA_ADDRESS).unwrap()
}

/// The fields of the lines whose message is `message`.
fn fields(lines: &[Value], message: &str) -> Vec<Value> {
    let named = lines
        .iter()
        .filter(|line| line["fields"]["message"] == message);
    named.map(|line| line["fields"].clone()).collect()
}

#[tokio::test]
async fn a_deletion_not_warned_is_warned_by_email_and_its_due_time_stored() {
    let purge = Purge::start().await;
    let now = ASKED_AT + Duration::minutes(1);
    purge.clock.set(now);

    let (run, text, lines) = purge.run().await;

    run.unwrap();
    let due_at = warned_due(ASKED_AT + Duration::hours(24), now);
    let expected = IdentityEmail::deletion_warning(address(), due_at);
    let email = purge.email_about(expected.subject()).await;
    assert_eq!(email["From"]["Address"], "no-reply@barras.test");
    assert_eq!(email["To"][0]["Address"], ANA_ADDRESS);
    assert_eq!(written(&email).trim_end(), expected.text().trim_end());
    assert_eq!(
        purge.ana_s_deletion(),
        format!("{} {} none", now.unix_timestamp(), due_at.unix_timestamp())
    );
    let counts = fields(&lines, "the deletions not warned were warned");
    assert_eq!(counts[0]["warned"], 1, "{text}");
    assert!(!text.contains(ANA_ADDRESS), "{text}");
}

#[tokio::test]
async fn a_deletion_due_deletes_its_person_whole_sends_the_last_email_and_leaves_the_trail() {
    let purge = Purge::start().await;
    let warned_at = ASKED_AT + Duration::minutes(1);
    purge.clock.set(warned_at);
    purge.run().await.0.unwrap();
    let due_at = warned_due(ASKED_AT + Duration::hours(24), warned_at);
    assert_eq!(purge.rows_of(ANA), "1 1 1 1 1");
    let bob_s_rows = purge.rows_of(BOB);
    purge.clock.set(due_at);

    let (run, text, lines) = purge.run().await;

    run.unwrap();
    assert_eq!(purge.rows_of(ANA), "0 0 0 0 0");
    assert_eq!(purge.rows_of(BOB), bob_s_rows);
    let kept = purge.database.psql(&format!(
        "SELECT (SELECT count(*) FROM barras.retained_consents WHERE user_id = '{ANA}') \
              = (SELECT count(*) FROM barras.consent_versions)"
    ));
    assert_eq!(kept, "t");
    assert_eq!(
        purge.ana_s_deletion(),
        format!(
            "{} {} {}",
            warned_at.unix_timestamp(),
            due_at.unix_timestamp(),
            due_at.unix_timestamp()
        )
    );
    let last = IdentityEmail::deletion_completed(address());
    let email = purge.email_about(last.subject()).await;
    assert_eq!(email["To"][0]["Address"], ANA_ADDRESS);
    assert!(written(&email).contains(ANA_ADDRESS));
    assert_eq!(
        fields(&lines, "a deletion"),
        [json!({
            "message": "a deletion",
            "fact": "account_deleted",
            "user_id": ANA,
        })]
    );
    let counts = fields(&lines, "the accounts due were deleted");
    assert_eq!(counts[0]["deleted"], 1, "{text}");
    assert!(!text.contains(ANA_ADDRESS), "{text}");
}
