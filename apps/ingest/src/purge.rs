//! The job that warns and deletes accounts, `purge_accounts` (BAR-97 spec §3.11; BAR-112 plan S6):
//! identity's `PurgeDueAccounts` every 15 minutes, on the Postgres adapter's deletions, the mail
//! server of `INGEST_SMTP_URL` and the binary's trail. Its log counts what a run did; which
//! accounts went is the trail's, by id alone.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use barras_adapter_jobs::{Job, JobError, Schedule};
use barras_adapter_postgres::{DeletionRepository, Pools};
use barras_adapter_providers::SmtpMailer;
use barras_bootstrap::with_sources;
use barras_identity::application::{
    FailedPurges, PurgeDueAccounts, PurgeDueAccountsInput, PurgeReport,
};
use barras_kernel::{AppError, Clock};
use tokio_util::sync::CancellationToken;

use crate::deletion_mail::SmtpDeletionMailer;
use crate::deletion_trail::LoggedDeletions;

/// How often the job runs: an account due, or passed over because someone held its row, waits at
/// most this long (plan R5).
const EVERY: Duration = Duration::from_secs(15 * 60);

/// The code of a run in which an account could not be warned or deleted: the others went on, and
/// the run is tried again as any failed run is (plan R5).
const ACCOUNT_PURGE_FAILED: &str = "ACCOUNT_PURGE_FAILED";

/// Warns the people whose deletion is not warned yet, then deletes the accounts whose time has
/// come, on `Every(15 minutes)` with the standard retries and deadline.
pub struct PurgeAccounts {
    purge: PurgeDueAccounts,
}

impl PurgeAccounts {
    /// The job on the deletions of `pools`, the emails of `mailer` and the time of `clock`, with
    /// the binary's trail.
    pub fn new(pools: &Pools, mailer: SmtpMailer, clock: Arc<dyn Clock>) -> Self {
        Self::on(PurgeDueAccounts {
            deletions: Arc::new(DeletionRepository::new(pools)),
            mailer: Arc::new(SmtpDeletionMailer::new(mailer)),
            trail: Arc::new(LoggedDeletions),
            clock,
            failed_last: FailedPurges::default(),
        })
    }

    fn on(purge: PurgeDueAccounts) -> Self {
        Self { purge }
    }
}

#[async_trait]
impl Job for PurgeAccounts {
    fn name(&self) -> &'static str {
        "purge_accounts"
    }

    fn schedule(&self) -> Schedule {
        Schedule::Every(EVERY)
    }

    /// A cancellation, by the shutdown or the deadline, stops the run before its next account, so
    /// the runner's abort finds at most one in flight (plan S6).
    async fn run(&self, cancel: CancellationToken) -> Result<(), JobError> {
        let stopped = || cancel.is_cancelled();
        let input = PurgeDueAccountsInput { stopped: &stopped };
        let report = self
            .purge
            .execute(input)
            .await
            .map_err(|error| JobError::with_source(error.code(), error))?;
        log(&report);
        if report.failed > 0 {
            return Err(JobError::new(ACCOUNT_PURGE_FAILED));
        }
        Ok(())
    }
}

/// Two lines of counts, the warnings' and the deletions', then a warning for each failure the
/// report kept, with its sources, and one for the accounts deleted unwarned, by their number
/// alone. Never the report whole: its failures are written one by one.
fn log(report: &PurgeReport) {
    tracing::info!(
        warned = report.warned,
        not_warned = report.not_warned,
        not_due = report.not_due,
        "the deletions not warned were warned"
    );
    tracing::info!(
        deleted = report.deleted,
        deleted_unwarned = report.deleted_unwarned,
        passed = report.passed,
        failed = report.failed,
        last_emails_failed = report.last_emails_failed,
        "the accounts due were deleted"
    );
    for failure in &report.failures {
        tracing::warn!(
            code = failure.code(),
            error = %with_sources(failure),
            "an account could not be warned or deleted"
        );
    }
    if report.deleted_unwarned > 0 {
        tracing::warn!(
            deleted_unwarned = report.deleted_unwarned,
            "accounts were deleted without their warning, 7 days after they asked"
        );
    }
}

#[cfg(test)]
mod tests {
    use barras_adapter_jobs::{RetryPolicy, STANDARD_DEADLINE};
    use barras_identity::application::RequestDeletionInput;
    use barras_identity::domain::deletion::{DeletionTiming, UNWARNED_GRACE};
    use barras_identity::domain::email_address::EmailAddress;
    use barras_identity::testing::Fakes;
    use barras_kernel::UserId;
    use serde_json::{Value, json};

    use super::*;
    use crate::tests::support::logged;

    fn address(name: &str) -> EmailAddress {
        EmailAddress::parse(&format!("{name}@example.com")).unwrap()
    }

    /// `name` signs up and asks now for their account's deletion with `timing`.
    async fn ask(fakes: &Fakes, name: &str, timing: DeletionTiming) -> UserId {
        let asker = fakes.asker(address(name).as_str()).await;
        let input = RequestDeletionInput {
            asker,
            signed_in_at: Some(fakes.clock.now()),
            timing,
        };
        fakes.request_deletion().execute(input).await.unwrap();
        asker.user
    }

    /// The job on `fakes`, run once with `cancel`: what it gave, the raw text it logged and its
    /// lines.
    async fn run_with(
        fakes: &Fakes,
        cancel: CancellationToken,
    ) -> (Result<(), JobError>, String, Vec<Value>) {
        let job = PurgeAccounts::on(fakes.purge_due_accounts());
        logged(job.run(cancel)).await
    }

    async fn run(fakes: &Fakes) -> (Result<(), JobError>, String, Vec<Value>) {
        run_with(fakes, CancellationToken::new()).await
    }

    /// The fields of the lines whose message is `message`.
    fn fields(lines: &[Value], message: &str) -> Vec<Value> {
        let named = lines
            .iter()
            .filter(|line| line["fields"]["message"] == message);
        named.map(|line| line["fields"].clone()).collect()
    }

    #[tokio::test]
    async fn the_job_purges_accounts_every_15_minutes_with_the_standard_retries_and_deadline() {
        let job = PurgeAccounts::on(Fakes::default().purge_due_accounts());

        assert_eq!(job.name(), "purge_accounts");
        assert_eq!(job.schedule(), Schedule::Every(Duration::from_secs(900)));
        assert_eq!(job.retry_policy(), RetryPolicy::STANDARD);
        assert_eq!(job.deadline(), STANDARD_DEADLINE);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_run_logs_its_two_lines_of_counts_and_never_an_address() {
        let fakes = Fakes::default();
        ask(&fakes, "ana", DeletionTiming::In24Hours).await;
        ask(&fakes, "bea", DeletionTiming::In30Days).await;

        let (run, text, lines) = run(&fakes).await;

        run.unwrap();
        assert_eq!(
            fields(&lines, "the deletions not warned were warned"),
            [json!({
                "message": "the deletions not warned were warned",
                "warned": 2,
                "not_warned": 0,
                "not_due": 0,
            })]
        );
        assert_eq!(
            fields(&lines, "the accounts due were deleted"),
            [json!({
                "message": "the accounts due were deleted",
                "deleted": 0,
                "deleted_unwarned": 0,
                "passed": 0,
                "failed": 0,
                "last_emails_failed": 0,
            })]
        );
        assert!(lines.iter().all(|line| line["level"] == "INFO"), "{text}");
        assert!(!text.contains("example.com"), "{text}");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn an_account_that_fails_fails_the_run_after_the_others_and_is_logged_with_its_sources() {
        let fakes = Fakes::default();
        let ana = ask(&fakes, "ana", DeletionTiming::In24Hours).await;
        ask(&fakes, "bea", DeletionTiming::In24Hours).await;
        fakes.database.fail_next_write_of(ana);

        let (run, text, lines) = run(&fakes).await;

        assert_eq!(run.unwrap_err().code(), "ACCOUNT_PURGE_FAILED");
        let counts = fields(&lines, "the accounts due were deleted");
        assert_eq!(counts[0]["failed"], 1, "{text}");
        let failures = fields(&lines, "an account could not be warned or deleted");
        assert_eq!(failures.len(), 1, "{text}");
        assert_eq!(failures[0]["code"], "IDENTITY_UNAVAILABLE");
        let error = failures[0]["error"].as_str().unwrap();
        assert!(error.ends_with(": the fake failed a write"), "{error}");
        assert!(!text.contains("example.com"), "{text}");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_run_the_store_cannot_start_fails_with_identitys_code_and_logs_no_counts() {
        let fakes = Fakes::default();
        fakes.database.deletion_outage.set(true);

        let (run, text, lines) = run(&fakes).await;

        let error = run.unwrap_err();
        assert_eq!(error.code(), "IDENTITY_UNAVAILABLE");
        assert!(
            with_sources(&error).ends_with("the fake is down"),
            "{error}"
        );
        assert!(lines.is_empty(), "{text}");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn the_accounts_deleted_unwarned_are_logged_at_warn_by_their_number_alone() {
        let fakes = Fakes::default();
        ask(&fakes, "ana", DeletionTiming::In24Hours).await;
        fakes.deletion_mailer.refuse(&address("ana"));
        fakes.clock.advance(UNWARNED_GRACE);

        let (run, text, lines) = run(&fakes).await;

        run.unwrap();
        assert_eq!(
            fields(
                &lines,
                "accounts were deleted without their warning, 7 days after they asked"
            ),
            [json!({
                "message": "accounts were deleted without their warning, 7 days after they asked",
                "deleted_unwarned": 1,
            })]
        );
        assert!(!text.contains("example.com"), "{text}");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_run_cancelled_before_it_starts_reaches_no_account() {
        let fakes = Fakes::default();
        let ana = ask(&fakes, "ana", DeletionTiming::In24Hours).await;
        let cancel = CancellationToken::new();
        cancel.cancel();

        let (run, _, _) = run_with(&fakes, cancel).await;

        run.unwrap();
        assert!(fakes.deletion_mailer.sent().is_empty());
        let pending = fakes.database.pending_deletion(ana).unwrap().0;
        assert_eq!(pending.warned_at, None);
    }
}
