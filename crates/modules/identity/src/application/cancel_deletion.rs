//! `CancelDeletion`: the person keeps their account (BAR-97 spec §3.10).

use std::sync::Arc;

use barras_kernel::Clock;

use crate::domain::errors::IdentityError;
use crate::domain::session::{Asker, SessionLifetimes};
use crate::domain::sign_in::Me;
use crate::ports::{AccountStore, DeletionFact, DeletionStore, DeletionTrail, Plans};

/// Cancels the deletion pending for the asker's person, if one is, then answers the account. With
/// none pending it answers the same, and the trail is told nothing. Signing in cancels nothing:
/// only this does.
pub struct CancelDeletion {
    pub deletions: Arc<dyn DeletionStore>,
    pub accounts: Arc<dyn AccountStore>,
    pub plans: Arc<dyn Plans>,
    pub trail: Arc<dyn DeletionTrail>,
    pub clock: Arc<dyn Clock>,
}

impl CancelDeletion {
    pub async fn execute(&self, asker: Asker) -> Result<Me, IdentityError> {
        let now = self.clock.now();
        let cancelled = self
            .deletions
            .cancel(asker, now, SessionLifetimes::STANDARD)
            .await?;
        if cancelled {
            self.trail
                .record(DeletionFact::DeletionCancelled { user: asker.user });
        }
        // Read after the write: a plan that cannot be read must not keep somebody from saving their
        // account. They get an error, and asking again answers the same.
        let account = self.accounts.me(asker.user).await?;
        let entitlements = self.plans.of(asker.user).await?;
        Ok(account.me(entitlements, now))
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::{AppError, Entitlements, Plan, UserId};

    use super::*;
    use crate::application::RequestDeletionInput;
    use crate::domain::deletion::DeletionTiming;
    use crate::testing::Fakes;

    async fn cancel(fakes: &Fakes, asker: Asker) -> Result<Me, &'static str> {
        let cancelled = fakes.cancel_deletion().execute(asker).await;
        cancelled.map_err(|error| error.code())
    }

    /// `asker` asks for the deletion in 30 days, which ends every session of the person.
    async fn ask(fakes: &Fakes, asker: Asker) {
        let input = RequestDeletionInput {
            asker,
            signed_in_at: Some(fakes.clock.now()),
            timing: DeletionTiming::In30Days,
        };
        fakes.request_deletion().execute(input).await.unwrap();
    }

    #[tokio::test]
    async fn cancelling_twice_answers_the_same_account_and_leaves_one_fact() {
        let fakes = Fakes::default();
        let asked = fakes.asker("ana@example.com").await;
        ask(&fakes, asked).await;
        let ana = fakes.asker("ana@example.com").await;
        let pending = fakes.get_me().execute(ana.user).await.unwrap();
        assert!(pending.deletion_due_at.is_some(), "pending");
        let me = Me {
            deletion_due_at: None,
            ..pending
        };

        assert_eq!(cancel(&fakes, ana).await, Ok(me.clone()));
        assert_eq!(fakes.database.pending_deletion(ana.user), None);
        let account = fakes.database.me(ana.user).await.unwrap();
        assert_eq!(account.deletion_due_at, None, "cancelled");
        assert_eq!(cancel(&fakes, ana).await, Ok(me), "the second time");

        let facts = fakes.trail.facts();
        let cancelled = DeletionFact::DeletionCancelled { user: ana.user };
        assert_eq!(facts.len(), 2, "{facts:?}");
        assert!(matches!(facts[0], DeletionFact::DeletionAsked { .. }));
        assert_eq!(facts[1], cancelled);
    }

    #[tokio::test]
    async fn an_ended_session_or_a_person_who_is_gone_cancels_nothing() {
        let fakes = Fakes::default();
        let asked = fakes.asker("ana@example.com").await;
        ask(&fakes, asked).await;
        let ana = fakes.asker("ana@example.com").await;
        let gone = Asker {
            user: UserId::generate(),
            session: ana.session,
        };

        // Asking ended the session that asked.
        for asker in [asked, gone] {
            assert_eq!(cancel(&fakes, asker).await, Err("SESSION_ENDED"));
        }

        assert!(fakes.database.pending_deletion(ana.user).is_some());
        assert_eq!(fakes.trail.facts().len(), 1);
    }

    #[tokio::test]
    async fn a_store_that_is_down_is_unavailable_and_cancels_nothing() {
        let fakes = Fakes::default();
        let asked = fakes.asker("ana@example.com").await;
        ask(&fakes, asked).await;
        let ana = fakes.asker("ana@example.com").await;

        for outage in [&fakes.database.outage, &fakes.database.deletion_outage] {
            outage.set(true);
            assert_eq!(cancel(&fakes, ana).await, Err("IDENTITY_UNAVAILABLE"));
            outage.set(false);
        }

        assert!(fakes.database.pending_deletion(ana.user).is_some());
        assert_eq!(fakes.trail.facts().len(), 1);
    }

    #[tokio::test]
    async fn the_account_is_on_its_plan() {
        let fakes = Fakes::default();
        let ana = fakes.asker("ana@example.com").await;
        let pro = Entitlements::new(Plan::Pro, None);
        fakes.plans.put(ana.user, pro);

        assert_eq!(cancel(&fakes, ana).await.unwrap().entitlements, pro);
    }

    #[tokio::test]
    async fn a_plan_that_cannot_be_read_is_unavailable_and_the_account_is_kept_all_the_same() {
        let fakes = Fakes::default();
        let asked = fakes.asker("ana@example.com").await;
        ask(&fakes, asked).await;
        let ana = fakes.asker("ana@example.com").await;
        fakes.plans.outage.set(true);

        assert_eq!(cancel(&fakes, ana).await, Err("IDENTITY_UNAVAILABLE"));

        assert_eq!(fakes.database.pending_deletion(ana.user), None);
    }
}
