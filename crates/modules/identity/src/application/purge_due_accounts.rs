//! `PurgeDueAccounts`: the job's run, which warns each deletion a day ahead and deletes those due
//! (BAR-112 plan S5, S6).

use std::collections::HashSet;
use std::ops::ControlFlow;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use barras_kernel::{Clock, UserId};
use time::{Duration, OffsetDateTime};

use crate::domain::deletion;
use crate::domain::errors::IdentityError;
use crate::domain::identity_email::IdentityEmail;
use crate::ports::{
    DeletionFact, DeletionMailer, DeletionTrail, DueDeletion, Purge, PurgeStore, UnwarnedDeletion,
    Warned,
};

/// A page of the job's reads: a run reads every page, one account at a time.
const PAGE: u16 = 50;

/// No warning starts once this much of a run has passed, and no deletion once `DELETIONS_TIME`
/// has, so that the last account and its email end within the job's deadline (BAR-112 plan S6).
const WARNINGS_TIME: Duration = Duration::minutes(4);
const DELETIONS_TIME: Duration = Duration::minutes(8);

/// A report keeps the errors of this many failed accounts, the first ones, for the job to log.
const FAILURES_KEPT: usize = 10;

/// Where a page ends in keyset order, the next page starting after it.
type Cursor = Option<(OffsetDateTime, UserId)>;

/// Warns each deletion not warned yet, then deletes each one due. One account that fails is
/// counted and the next one goes on; the run fails only when a page cannot be read.
pub struct PurgeDueAccounts {
    pub deletions: Arc<dyn PurgeStore>,
    pub mailer: Arc<dyn DeletionMailer>,
    pub trail: Arc<dyn DeletionTrail>,
    pub clock: Arc<dyn Clock>,
    pub failed_last: FailedPurges,
}

/// The accounts whose last purge failed, which the next run tries after every other: a purge that
/// always fails, each up to its statement timeout, would otherwise spend the time of every run
/// before the accounts behind it. It lives as long as the process, so the first run after a
/// restart learns them again.
#[derive(Debug, Default)]
pub struct FailedPurges(Mutex<HashSet<UserId>>);

impl FailedPurges {
    /// A panic elsewhere leaves the set whole: each change of it is one call.
    fn users(&self) -> MutexGuard<'_, HashSet<UserId>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub struct PurgeDueAccountsInput<'a> {
    /// Whether the job was told to stop, asked before each account.
    pub stopped: &'a (dyn Fn() -> bool + Sync),
}

/// How many accounts each step reached, and how each went. `deleted_unwarned` counts those of
/// `deleted` that went at the end of their 7 days without a warning; `not_due` counts too each
/// deletion not warned that the run passes over, since it tried to warn it and the email left, or
/// never reached it.
#[derive(Debug, Default)]
pub struct PurgeReport {
    pub warned: usize,
    pub not_warned: usize,
    pub deleted: usize,
    pub deleted_unwarned: usize,
    pub passed: usize,
    pub not_due: usize,
    pub failed: usize,
    pub last_emails_failed: usize,
    /// The errors of the marks and purges counted in `failed`, in their order, the first 10
    /// (`FAILURES_KEPT`) alone, for the job to log with their sources. A mail's failure is not
    /// among them: the mailer's bridge logs it.
    pub failures: Vec<IdentityError>,
}

impl PurgeDueAccounts {
    pub async fn execute(
        &self,
        input: PurgeDueAccountsInput<'_>,
    ) -> Result<PurgeReport, IdentityError> {
        let run = Run {
            started: self.clock.now(),
            stopped: input.stopped,
            clock: &*self.clock,
        };
        let mut report = PurgeReport::default();
        // Whose warning this run could not send. A deletion not warned goes at the end of its
        // 7 days only when the same run tried to warn it and failed, so that a warning that left,
        // its mark made or not, is never followed by its deletion before the 24 hours it named,
        // and one the run never reached waits for a later run.
        let mut unsent = HashSet::new();
        if self
            .warn(&run, &mut unsent, &mut report)
            .await?
            .is_continue()
        {
            self.delete(&run, &unsent, &mut report).await?;
        }
        Ok(report)
    }

    async fn warn(
        &self,
        run: &Run<'_>,
        unsent: &mut HashSet<UserId>,
        report: &mut PurgeReport,
    ) -> Result<ControlFlow<()>, IdentityError> {
        let mut after = None;
        loop {
            let page = self.deletions.unwarned(after, PAGE).await?;
            for unwarned in &page {
                match run.next(WARNINGS_TIME) {
                    Next::Account(now) => self.warn_one(unwarned, now, unsent, report).await,
                    Next::EndStep => return Ok(ControlFlow::Continue(())),
                    Next::EndRun => return Ok(ControlFlow::Break(())),
                }
            }
            after = next_page(&page, |unwarned| (unwarned.requested_at, unwarned.user));
            if after.is_none() {
                return Ok(ControlFlow::Continue(()));
            }
        }
    }

    /// The warning leaves first and is marked after, so that a deletion is never marked warned
    /// without its email; a mark lost is a warning sent again by the next run.
    async fn warn_one(
        &self,
        unwarned: &UnwarnedDeletion,
        now: OffsetDateTime,
        unsent: &mut HashSet<UserId>,
        report: &mut PurgeReport,
    ) {
        let new_due_at = deletion::warned_due(unwarned.due_at, now);
        let email = IdentityEmail::deletion_warning(unwarned.address.clone(), new_due_at);
        if self.mailer.send(email).await.is_err() {
            unsent.insert(unwarned.user);
            report.not_warned += 1;
            return;
        }
        let mark = Warned {
            user: unwarned.user,
            requested_at: unwarned.requested_at,
            due_at: unwarned.due_at,
            new_due_at,
            at: now,
        };
        match self.deletions.mark_warned(mark).await {
            Ok(true) => report.warned += 1,
            Ok(false) => report.not_warned += 1,
            Err(error) => report.fail(error),
        }
    }

    async fn delete(
        &self,
        run: &Run<'_>,
        unsent: &HashSet<UserId>,
        report: &mut PurgeReport,
    ) -> Result<(), IdentityError> {
        let failed_last = self.failed_last.users().clone();
        let mut put_off = Vec::new();
        let mut after = None;
        loop {
            let page = self.deletions.due(self.clock.now(), after, PAGE).await?;
            after = next_page(&page, |due| (due.due_at, due.user));
            for due in page {
                if failed_last.contains(&due.user) {
                    put_off.push(due);
                } else if self.reach(&due, run, unsent, report).await.is_break() {
                    return Ok(());
                }
            }
            if after.is_none() {
                break;
            }
        }
        for due in &put_off {
            if self.reach(due, run, unsent, report).await.is_break() {
                break;
            }
        }
        Ok(())
    }

    /// Deletes the account of `due` when it may go, or breaks when the run starts no other.
    async fn reach(
        &self,
        due: &DueDeletion,
        run: &Run<'_>,
        unsent: &HashSet<UserId>,
        report: &mut PurgeReport,
    ) -> ControlFlow<()> {
        match run.next(DELETIONS_TIME) {
            Next::Account(_) if !due.warned && !unsent.contains(&due.user) => {
                report.not_due += 1;
            }
            Next::Account(now) => self.delete_one(due, now, report).await,
            Next::EndStep | Next::EndRun => return ControlFlow::Break(()),
        }
        ControlFlow::Continue(())
    }

    async fn delete_one(&self, due: &DueDeletion, now: OffsetDateTime, report: &mut PurgeReport) {
        let purge = self.deletions.purge(due.user, now).await;
        if purge.is_err() {
            self.failed_last.users().insert(due.user);
        } else {
            self.failed_last.users().remove(&due.user);
        }
        let (address, warned) = match purge {
            Ok(Purge::Deleted { address, warned }) => (address, warned),
            Ok(Purge::Passed) => return report.passed += 1,
            Ok(Purge::NotDue) => return report.not_due += 1,
            Err(error) => return report.fail(error),
        };
        // No await between the purge's answer and this line, so that only a process that stops
        // can lose it (BAR-112 plan S6).
        self.trail
            .record(DeletionFact::AccountDeleted { user: due.user });
        report.deleted += 1;
        if !warned {
            report.deleted_unwarned += 1;
        }
        let email = IdentityEmail::deletion_completed(address);
        if self.mailer.send(email).await.is_err() {
            report.last_emails_failed += 1;
        }
    }
}

impl PurgeReport {
    fn fail(&mut self, error: IdentityError) {
        self.failed += 1;
        if self.failures.len() < FAILURES_KEPT {
            self.failures.push(error);
        }
    }
}

/// What a run decides before each account.
enum Next {
    /// Go on with the account, at the time read for it.
    Account(OffsetDateTime),
    /// The step's time is over.
    EndStep,
    /// The job was told to stop.
    EndRun,
}

struct Run<'a> {
    started: OffsetDateTime,
    stopped: &'a (dyn Fn() -> bool + Sync),
    clock: &'a dyn Clock,
}

impl Run<'_> {
    fn next(&self, budget: Duration) -> Next {
        if (self.stopped)() {
            return Next::EndRun;
        }
        let now = self.clock.now();
        if now - self.started >= budget {
            return Next::EndStep;
        }
        Next::Account(now)
    }
}

/// The cursor after a full page, or `None` when the page was the last.
fn next_page<T>(page: &[T], key: impl Fn(&T) -> (OffsetDateTime, UserId)) -> Cursor {
    if page.len() < usize::from(PAGE) {
        return None;
    }
    page.last().map(key)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::error::Error;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use barras_kernel::AppError;

    use super::*;
    use crate::application::RequestDeletionInput;
    use crate::domain::consent::ConsentVersion;
    use crate::domain::deletion::{DeletionTiming, PendingDeletion, UNWARNED_GRACE};
    use crate::domain::email_address::EmailAddress;
    use crate::testing::{FIRST_CONSENT, FailedWrite, Fakes};

    const UNAVAILABLE: &str = IdentityError::UNAVAILABLE;

    fn never() -> bool {
        false
    }

    async fn run(fakes: &Fakes) -> Result<Counted, &'static str> {
        run_until(fakes, &never).await
    }

    async fn run_until(
        fakes: &Fakes,
        stopped: &(dyn Fn() -> bool + Sync),
    ) -> Result<Counted, &'static str> {
        let report = execute(fakes, stopped).await;
        report.map(Counted::from).map_err(|error| error.code())
    }

    async fn execute(
        fakes: &Fakes,
        stopped: &(dyn Fn() -> bool + Sync),
    ) -> Result<PurgeReport, IdentityError> {
        let input = PurgeDueAccountsInput { stopped };
        fakes.purge_due_accounts().execute(input).await
    }

    /// A report as the tests compare it: `IdentityError` has no `PartialEq`, so each failure is
    /// its code.
    #[derive(Debug, Default, PartialEq)]
    struct Counted {
        warned: usize,
        not_warned: usize,
        deleted: usize,
        deleted_unwarned: usize,
        passed: usize,
        not_due: usize,
        failed: usize,
        last_emails_failed: usize,
        failures: Vec<&'static str>,
    }

    impl From<PurgeReport> for Counted {
        fn from(report: PurgeReport) -> Self {
            let PurgeReport {
                warned,
                not_warned,
                deleted,
                deleted_unwarned,
                passed,
                not_due,
                failed,
                last_emails_failed,
                failures,
            } = report;
            Self {
                warned,
                not_warned,
                deleted,
                deleted_unwarned,
                passed,
                not_due,
                failed,
                last_emails_failed,
                failures: failures.iter().map(AppError::code).collect(),
            }
        }
    }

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

    /// `name`'s deletion in 24 hours, asked now and warned at once, as a run before would have.
    async fn ask_warned(fakes: &Fakes, name: &str) -> UserId {
        let user = ask(fakes, name, DeletionTiming::In24Hours).await;
        fakes.database.warn_deletion(user, fakes.clock.now());
        user
    }

    fn pending(fakes: &Fakes, user: UserId) -> Option<PendingDeletion> {
        fakes
            .database
            .pending_deletion(user)
            .map(|(pending, _)| pending)
    }

    fn warning(name: &str, due_at: OffsetDateTime) -> IdentityEmail {
        IdentityEmail::deletion_warning(address(name), due_at)
    }

    fn last_email(name: &str) -> IdentityEmail {
        IdentityEmail::deletion_completed(address(name))
    }

    /// The users the trail was told are deleted, in its order.
    fn deleted(fakes: &Fakes) -> Vec<UserId> {
        let facts = fakes.trail.facts().into_iter();
        let deleted = facts.filter_map(|fact| match fact {
            DeletionFact::AccountDeleted { user } => Some(user),
            _ => None,
        });
        deleted.collect()
    }

    fn report(fill: impl FnOnce(&mut Counted)) -> Counted {
        let mut report = Counted::default();
        fill(&mut report);
        report
    }

    #[tokio::test]
    async fn a_deletion_is_warned_once_and_keeps_its_time_when_the_notice_fits() {
        let fakes = Fakes::default();
        let asked_at = fakes.clock.now();
        let ana = ask(&fakes, "ana", DeletionTiming::In30Days).await;
        let due_at = asked_at + Duration::days(30);

        assert_eq!(run(&fakes).await, Ok(report(|r| r.warned = 1)));
        assert_eq!(run(&fakes).await, Ok(Counted::default()), "the second run");

        assert_eq!(fakes.deletion_mailer.sent(), vec![warning("ana", due_at)]);
        let warned = PendingDeletion {
            requested_at: asked_at,
            due_at,
            warned_at: Some(asked_at),
        };
        assert_eq!(pending(&fakes, ana), Some(warned));
    }

    #[tokio::test]
    async fn a_warning_that_leaves_late_moves_the_deletion_to_24_hours_after_it() {
        let fakes = Fakes::default();
        let ana = ask(&fakes, "ana", DeletionTiming::In24Hours).await;
        fakes.clock.advance(Duration::hours(23));
        let late = fakes.clock.now();

        assert_eq!(run(&fakes).await, Ok(report(|r| r.warned = 1)));

        let moved = late + Duration::hours(24);
        assert_eq!(fakes.deletion_mailer.sent(), vec![warning("ana", moved)]);
        let warned = pending(&fakes, ana).unwrap();
        assert_eq!((warned.due_at, warned.warned_at), (moved, Some(late)));
    }

    #[tokio::test]
    async fn each_warning_names_24_hours_from_the_time_read_for_its_own_email() {
        let fakes = Fakes::default();
        ask(&fakes, "ana", DeletionTiming::In24Hours).await;
        fakes.clock.advance(Duration::minutes(1));
        let bea = ask(&fakes, "bea", DeletionTiming::In24Hours).await;
        fakes.clock.advance(Duration::hours(23));
        let start = fakes.clock.now();
        fakes.deletion_mailer.take(Duration::minutes(3));

        assert_eq!(run(&fakes).await, Ok(report(|r| r.warned = 2)));

        let second = start + Duration::minutes(3);
        let expected = vec![
            warning("ana", start + Duration::hours(24)),
            warning("bea", second + Duration::hours(24)),
        ];
        assert_eq!(fakes.deletion_mailer.sent(), expected);
        let warned = pending(&fakes, bea).unwrap();
        assert_eq!(warned.due_at, second + Duration::hours(24));
        assert_eq!(warned.warned_at, Some(second));
    }

    #[tokio::test]
    async fn nobody_unwarned_is_deleted_before_7_days_from_their_request() {
        let fakes = Fakes::default();
        let asked_at = fakes.clock.now();
        let ana = ask(&fakes, "ana", DeletionTiming::In24Hours).await;
        fakes.deletion_mailer.refuse(&address("ana"));
        let grace_over = asked_at + UNWARNED_GRACE;
        fakes.clock.set(grace_over - Duration::seconds(1));

        let refused = report(|r| r.not_warned = 1);
        assert_eq!(run(&fakes).await, Ok(refused));
        assert!(pending(&fakes, ana).is_some(), "kept within the 7 days");

        fakes.clock.set(grace_over);
        let deleted_unwarned = report(|r| {
            r.not_warned = 1;
            r.deleted = 1;
            r.deleted_unwarned = 1;
            r.last_emails_failed = 1;
        });
        assert_eq!(run(&fakes).await, Ok(deleted_unwarned));
        assert_eq!(pending(&fakes, ana), None);
        assert_eq!(deleted(&fakes), vec![ana]);
    }

    #[tokio::test]
    async fn a_warning_whose_deletion_was_made_again_while_it_left_marks_nothing() {
        let fakes = Fakes::default();
        let ana = ask(&fakes, "ana", DeletionTiming::In30Days).await;
        let made_again = PendingDeletion {
            requested_at: fakes.clock.now() + Duration::hours(1),
            due_at: fakes.clock.now() + Duration::hours(25),
            warned_at: None,
        };
        fakes.database.change_meanwhile(ana, Some(made_again));

        assert_eq!(run(&fakes).await, Ok(report(|r| r.not_warned = 1)));

        assert_eq!(fakes.deletion_mailer.sent().len(), 1, "the warning left");
        assert_eq!(pending(&fakes, ana), Some(made_again));
        let warned_again = run(&fakes).await.unwrap();
        assert_eq!(warned_again, report(|r| r.warned = 1), "the next run");
    }

    #[tokio::test]
    async fn a_warning_whose_deletion_was_cancelled_while_it_left_brings_nothing_back() {
        let fakes = Fakes::default();
        let ana = ask(&fakes, "ana", DeletionTiming::In30Days).await;
        fakes.database.change_meanwhile(ana, None);

        assert_eq!(run(&fakes).await, Ok(report(|r| r.not_warned = 1)));

        assert_eq!(pending(&fakes, ana), None);
    }

    #[tokio::test]
    async fn a_warning_whose_mark_fails_is_counted_and_the_next_one_is_warned() {
        let fakes = Fakes::default();
        let ana = ask(&fakes, "ana", DeletionTiming::In30Days).await;
        fakes.clock.advance(Duration::minutes(1));
        let bea = ask(&fakes, "bea", DeletionTiming::In30Days).await;
        fakes.database.fail_next_write_of(ana);

        let counted = report(|r| {
            r.warned = 1;
            r.failed = 1;
            r.failures = vec![UNAVAILABLE];
        });
        assert_eq!(run(&fakes).await, Ok(counted));

        assert_eq!(pending(&fakes, ana).unwrap().warned_at, None);
        assert!(pending(&fakes, bea).unwrap().warned_at.is_some());
    }

    #[tokio::test]
    async fn a_failed_purge_is_counted_and_the_next_account_is_deleted_with_its_last_email() {
        let fakes = Fakes::default();
        let ana = ask_warned(&fakes, "ana").await;
        let bea = ask_warned(&fakes, "bea").await;
        fakes.clock.advance(Duration::hours(24));
        fakes.database.fail_next_write_of(ana);

        let counted = report(|r| {
            r.deleted = 1;
            r.failed = 1;
            r.failures = vec![UNAVAILABLE];
        });
        assert_eq!(run(&fakes).await, Ok(counted));

        assert!(pending(&fakes, ana).is_some(), "the failed one waits");
        assert_eq!(deleted(&fakes), vec![bea]);
        assert_eq!(fakes.deletion_mailer.sent(), vec![last_email("bea")]);
    }

    #[tokio::test]
    async fn the_accounts_whose_purge_failed_go_after_the_others_in_the_next_run() {
        let fakes = Fakes::default();
        let users = people(&fakes, 3, DeletionTiming::In24Hours).await;
        for user in &users {
            fakes.database.warn_deletion(*user, fakes.clock.now());
        }
        fakes.clock.advance(Duration::days(2));
        let purge = fakes.purge_due_accounts();
        // Each run has the time of two accounts, and the purges of the first two always fail.
        for _ in 0..2 {
            fakes.database.fail_next_write_of(users[0]);
            fakes.database.fail_next_write_of(users[1]);
            let (asked, stop) = stop_at(3);
            let stopped = || stop(&asked);
            let input = PurgeDueAccountsInput { stopped: &stopped };
            purge.execute(input).await.unwrap();
        }
        assert_eq!(deleted(&fakes), vec![users[2]]);

        // One that no longer fails goes too.
        let input = PurgeDueAccountsInput { stopped: &never };
        let report = purge.execute(input).await.unwrap();

        assert_eq!((report.deleted, report.failed), (1, 1));
    }

    #[tokio::test]
    async fn a_refused_last_email_is_counted_and_the_run_still_succeeds() {
        let fakes = Fakes::default();
        let ana = ask_warned(&fakes, "ana").await;
        fakes.clock.advance(Duration::hours(24));
        fakes.deletion_mailer.refuse(&address("ana"));

        let counted = report(|r| {
            r.deleted = 1;
            r.last_emails_failed = 1;
        });
        assert_eq!(run(&fakes).await, Ok(counted));

        assert_eq!(
            deleted(&fakes),
            vec![ana],
            "the trail heard of it all the same"
        );
        assert_eq!(pending(&fakes, ana), None);
    }

    #[tokio::test]
    async fn held_people_are_passed_over_and_deletions_changed_since_read_are_not_due() {
        let fakes = Fakes::default();
        let ana = ask_warned(&fakes, "ana").await;
        let bea = ask_warned(&fakes, "bea").await;
        let cid = ask_warned(&fakes, "cid").await;
        fakes.clock.advance(Duration::hours(24));
        let moved = PendingDeletion {
            due_at: fakes.clock.now() + Duration::days(1),
            ..pending(&fakes, cid).unwrap()
        };
        fakes.database.hold_person(ana);
        fakes.database.change_meanwhile(bea, None);
        fakes.database.change_meanwhile(cid, Some(moved));

        let counted = report(|r| {
            r.passed = 1;
            r.not_due = 2;
        });
        assert_eq!(run(&fakes).await, Ok(counted));

        assert!(pending(&fakes, ana).is_some(), "the held one waits");
        assert_eq!(pending(&fakes, cid), Some(moved));
        assert_eq!(deleted(&fakes), vec![]);
        assert_eq!(fakes.deletion_mailer.sent(), vec![]);
    }

    #[tokio::test]
    async fn a_person_already_deleted_is_passed_over() {
        let fakes = Fakes::default();
        let ana = ask_warned(&fakes, "ana").await;
        let due_at = fakes.clock.now() + Duration::hours(24);

        let first = fakes.database.purge(ana, due_at).await.unwrap();
        let again = fakes.database.purge(ana, due_at).await.unwrap();

        assert!(matches!(first, Purge::Deleted { warned: true, .. }));
        assert_eq!(again, Purge::Passed);
    }

    #[tokio::test]
    async fn a_deleted_account_leaves_no_session_and_its_consents_under_its_address() {
        let fakes = Fakes::default();
        let ana = ask_warned(&fakes, "ana").await;
        let accepted_at = fakes.clock.now();
        fakes.clock.advance(Duration::hours(24));
        let deleted_at = fakes.clock.now();

        assert_eq!(run(&fakes).await, Ok(report(|r| r.deleted = 1)));

        assert_eq!(fakes.database.sessions_of(ana), 0);
        let proofs = fakes.find_retained_consents();
        let proof = proofs
            .execute(&address("ana"))
            .await
            .unwrap()
            .pop()
            .unwrap();
        assert_eq!(proof.deleted_at, deleted_at);
        let versions: Vec<(ConsentVersion, OffsetDateTime)> = proof
            .consents
            .into_iter()
            .map(|consent| (consent.version, consent.accepted_at))
            .collect();
        let first = ConsentVersion::parse(FIRST_CONSENT).unwrap();
        assert_eq!(versions, vec![(first, accepted_at)]);
    }

    /// `count` people, each asking a minute after the one before, so that the pages read them in
    /// that order.
    async fn people(fakes: &Fakes, count: usize, timing: DeletionTiming) -> Vec<UserId> {
        let mut users = Vec::new();
        for index in 0..count {
            users.push(ask(fakes, &format!("p{index}"), timing).await);
            fakes.clock.advance(Duration::minutes(1));
        }
        users
    }

    #[tokio::test]
    async fn every_page_of_warnings_is_read_and_each_warned_once_past_a_failure() {
        let fakes = Fakes::default();
        let users = people(&fakes, 51, DeletionTiming::In30Days).await;
        fakes.database.fail_next_write_of(users[0]);

        let counted = report(|r| {
            r.warned = 50;
            r.failed = 1;
            r.failures = vec![UNAVAILABLE];
        });
        assert_eq!(run(&fakes).await, Ok(counted));

        let sent = fakes.deletion_mailer.sent();
        let addresses: HashSet<&EmailAddress> = sent.iter().map(IdentityEmail::to).collect();
        assert_eq!((sent.len(), addresses.len()), (51, 51), "each once");
    }

    #[tokio::test]
    async fn every_page_of_deletions_is_read_and_each_tried_once_past_a_failure() {
        let fakes = Fakes::default();
        let users = people(&fakes, 51, DeletionTiming::In24Hours).await;
        for user in &users {
            fakes.database.warn_deletion(*user, fakes.clock.now());
        }
        fakes.clock.advance(Duration::days(2));
        fakes.database.fail_next_write_of(users[0]);

        let counted = report(|r| {
            r.deleted = 50;
            r.failed = 1;
            r.failures = vec![UNAVAILABLE];
        });
        assert_eq!(run(&fakes).await, Ok(counted));
        assert_eq!(deleted(&fakes), users[1..].to_vec());
    }

    #[tokio::test]
    async fn an_unwarned_deletion_past_its_7_days_goes_when_its_warning_failed_in_the_run() {
        let fakes = Fakes::default();
        let asked_at = fakes.clock.now();
        let ana = ask(&fakes, "ana", DeletionTiming::In24Hours).await;
        fakes.clock.set(asked_at + UNWARNED_GRACE);
        fakes.deletion_mailer.refuse(&address("ana"));

        let deleted_unwarned = report(|r| {
            r.not_warned = 1;
            r.deleted = 1;
            r.deleted_unwarned = 1;
            r.last_emails_failed = 1;
        });
        assert_eq!(run(&fakes).await, Ok(deleted_unwarned));

        assert_eq!(pending(&fakes, ana), None);
        assert_eq!(deleted(&fakes), vec![ana]);
    }

    #[tokio::test]
    async fn an_unwarned_deletion_whose_warning_left_waits_even_when_its_mark_fails() {
        let fakes = Fakes::default();
        let asked_at = fakes.clock.now();
        let ana = ask(&fakes, "ana", DeletionTiming::In24Hours).await;
        let grace_over = asked_at + UNWARNED_GRACE;
        fakes.clock.set(grace_over);
        fakes.database.fail_next_write_of(ana);

        let kept = report(|r| {
            r.not_due = 1;
            r.failed = 1;
            r.failures = vec![UNAVAILABLE];
        });
        assert_eq!(run(&fakes).await, Ok(kept));

        let promised = grace_over + Duration::hours(24);
        let sent = fakes.deletion_mailer.sent();
        assert_eq!(sent, vec![warning("ana", promised)], "no last email");
        assert_eq!(pending(&fakes, ana).unwrap().warned_at, None);
        assert_eq!(deleted(&fakes), vec![]);
    }

    #[tokio::test]
    async fn an_unwarned_deletion_the_warnings_did_not_reach_waits_for_a_later_run() {
        let fakes = Fakes::default();
        people(&fakes, 4, DeletionTiming::In30Days).await;
        let asked_at = fakes.clock.now();
        let ana = ask(&fakes, "ana", DeletionTiming::In24Hours).await;
        fakes.clock.set(asked_at + UNWARNED_GRACE);
        fakes.deletion_mailer.take(Duration::minutes(1));

        let left = report(|r| {
            r.warned = 4;
            r.not_due = 1;
        });
        assert_eq!(run(&fakes).await, Ok(left));

        assert_eq!(pending(&fakes, ana).unwrap().warned_at, None);
        assert_eq!(deleted(&fakes), vec![]);
        let to_ana = fakes.deletion_mailer.sent();
        let to_ana = to_ana.iter().filter(|email| *email.to() == address("ana"));
        assert_eq!(to_ana.count(), 0, "neither a warning nor a last email");
    }

    /// The user whose write the fake failed behind `error`.
    fn failed_user(error: &IdentityError) -> Option<UserId> {
        let failed = error.source()?.downcast_ref::<FailedWrite>()?;
        Some(failed.0)
    }

    #[tokio::test]
    async fn a_run_keeps_the_first_10_failures_in_their_order_and_counts_them_all() {
        let fakes = Fakes::default();
        let users = people(&fakes, 12, DeletionTiming::In24Hours).await;
        for user in &users {
            fakes.database.warn_deletion(*user, fakes.clock.now());
            fakes.database.fail_next_write_of(*user);
        }
        fakes.clock.advance(Duration::days(2));

        let report = execute(&fakes, &never).await.unwrap();

        assert_eq!(report.failed, 12);
        let failed: Vec<Option<UserId>> = report.failures.iter().map(failed_user).collect();
        let first: Vec<Option<UserId>> = users[..10].iter().copied().map(Some).collect();
        assert_eq!(failed, first);
        let codes = Counted::from(report).failures;
        assert_eq!(codes, vec![UNAVAILABLE; 10]);
    }

    #[tokio::test]
    async fn a_run_starts_no_warning_after_4_minutes_and_no_deletion_after_8() {
        let fakes = Fakes::default();
        for index in 0..6 {
            ask_warned(&fakes, &format!("due{index}")).await;
        }
        fakes.clock.advance(Duration::hours(25));
        for index in 0..6 {
            ask(&fakes, &format!("far{index}"), DeletionTiming::In30Days).await;
        }
        fakes.deletion_mailer.take(Duration::minutes(1));

        let counted = report(|r| {
            r.warned = 4;
            r.deleted = 4;
        });
        assert_eq!(run(&fakes).await, Ok(counted));
        assert_eq!(fakes.deletion_mailer.sent().len(), 8);
    }

    /// A `stopped` that says so from its `call`-th question on, and counts the questions.
    fn stop_at(call: usize) -> (AtomicUsize, impl Fn(&AtomicUsize) -> bool) {
        (AtomicUsize::new(0), move |asked: &AtomicUsize| {
            asked.fetch_add(1, Ordering::SeqCst) + 1 >= call
        })
    }

    #[tokio::test]
    async fn a_run_told_to_stop_while_warning_starts_no_other_account() {
        let fakes = Fakes::default();
        let dan = ask_warned(&fakes, "dan").await;
        fakes.clock.advance(Duration::hours(24));
        people(&fakes, 3, DeletionTiming::In30Days).await;
        let (asked, stop) = stop_at(3);

        let stopped = || stop(&asked);
        let counted = run_until(&fakes, &stopped).await;

        assert_eq!(counted, Ok(report(|r| r.warned = 2)));
        assert_eq!(asked.load(Ordering::SeqCst), 3, "asked before each account");
        assert!(pending(&fakes, dan).is_some(), "no deletion started");
    }

    #[tokio::test]
    async fn a_run_told_to_stop_while_deleting_starts_no_other_account() {
        let fakes = Fakes::default();
        for index in 0..3 {
            ask_warned(&fakes, &format!("due{index}")).await;
        }
        fakes.clock.advance(Duration::hours(24));
        let (asked, stop) = stop_at(2);

        let stopped = || stop(&asked);
        let counted = run_until(&fakes, &stopped).await;

        assert_eq!(counted, Ok(report(|r| r.deleted = 1)));
        assert_eq!(asked.load(Ordering::SeqCst), 2, "asked before each account");
    }

    #[tokio::test]
    async fn a_page_of_warnings_that_cannot_be_read_fails_the_run() {
        let fakes = Fakes::default();
        ask(&fakes, "ana", DeletionTiming::In30Days).await;
        fakes.database.deletion_outage.set(true);

        assert_eq!(run(&fakes).await, Err("IDENTITY_UNAVAILABLE"));
        assert_eq!(fakes.deletion_mailer.sent(), vec![]);
    }

    #[tokio::test]
    async fn a_page_of_deletions_that_cannot_be_read_fails_the_run_after_the_warnings() {
        let fakes = Fakes::default();
        ask(&fakes, "ana", DeletionTiming::In30Days).await;
        fakes.database.due_outage.set(true);

        assert_eq!(run(&fakes).await, Err("IDENTITY_UNAVAILABLE"));
        assert_eq!(fakes.deletion_mailer.sent().len(), 1, "the warning left");
    }

    fn sendable<T: Send>(_: T) {}

    #[test]
    fn a_run_is_a_future_the_job_can_move_between_threads() {
        let fakes = Fakes::default();
        let use_case = fakes.purge_due_accounts();
        sendable(use_case.execute(PurgeDueAccountsInput { stopped: &never }));
    }
}
