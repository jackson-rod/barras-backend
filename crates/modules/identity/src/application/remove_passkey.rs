//! `RemovePasskey`: a live session deletes one of its person's passkeys (BAR-97 spec §3.5).

use std::sync::Arc;

use barras_kernel::Clock;
use time::OffsetDateTime;

use crate::domain::errors::IdentityError;
use crate::domain::passkey::PasskeyId;
use crate::domain::recent_sign_in;
use crate::domain::session::{Asker, SessionLifetimes};
use crate::ports::{DeletionFact, DeletionTrail, PasskeyStore};

/// The person and the session that ask, when their access token says they signed in, and the
/// passkey to delete.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RemovePasskeyInput {
    pub asker: Asker,
    pub signed_in_at: Option<OffsetDateTime>,
    pub passkey: PasskeyId,
}

/// Asks for a recent sign-in before the store, which refuses a session that has ended, then a
/// passkey the person does not hold (BAR-28 plan R1). The only passkey may go, since the email
/// code still signs its person in, and no session ends with it. The trail is told once the store
/// has deleted, and never of a passkey that stays.
pub struct RemovePasskey {
    pub passkeys: Arc<dyn PasskeyStore>,
    pub trail: Arc<dyn DeletionTrail>,
    pub clock: Arc<dyn Clock>,
}

impl RemovePasskey {
    pub async fn execute(&self, input: RemovePasskeyInput) -> Result<(), IdentityError> {
        // Read once: the sign-in's age and the session are judged at the same time.
        let now = self.clock.now();
        recent_sign_in::check(input.signed_in_at, now)?;
        let RemovePasskeyInput { asker, passkey, .. } = input;
        self.passkeys
            .remove(asker, passkey, now, SessionLifetimes::STANDARD)
            .await?;
        self.trail.record(DeletionFact::PasskeyRemoved {
            user: asker.user,
            passkey,
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::{AppError, UserId};
    use time::Duration;

    use super::*;
    use crate::domain::email_address::EmailAddress;
    use crate::testing::{FakeIssuer, Fakes};

    /// `asker`, signed in just now, removes `passkey`.
    async fn remove(fakes: &Fakes, asker: Asker, passkey: PasskeyId) -> Result<(), &'static str> {
        remove_signed_in_at(fakes, asker, Some(fakes.clock.now()), passkey).await
    }

    async fn remove_signed_in_at(
        fakes: &Fakes,
        asker: Asker,
        signed_in_at: Option<OffsetDateTime>,
        passkey: PasskeyId,
    ) -> Result<(), &'static str> {
        let input = RemovePasskeyInput {
            asker,
            signed_in_at,
            passkey,
        };
        let removed = fakes.remove_passkey().execute(input).await;
        removed.map_err(|error| error.code())
    }

    /// The ids of the passkeys `user` holds.
    async fn held(fakes: &Fakes, user: UserId) -> Vec<PasskeyId> {
        let held = fakes.list_passkeys().execute(user).await.unwrap();
        held.iter().map(|passkey| passkey.id).collect()
    }

    #[tokio::test]
    async fn removes_one_passkey_once_and_leaves_one_fact() {
        let fakes = Fakes::default();
        let ana = fakes.asker("ana@example.com").await;
        let lost = fakes.hold_passkey(ana.user, 1);
        let kept = fakes.hold_passkey(ana.user, 2);

        assert_eq!(remove(&fakes, ana, lost).await, Ok(()));
        assert_eq!(held(&fakes, ana.user).await, [kept]);
        assert_eq!(
            remove(&fakes, ana, lost).await,
            Err("PASSKEY_NOT_FOUND"),
            "the second time"
        );

        let fact = DeletionFact::PasskeyRemoved {
            user: ana.user,
            passkey: lost,
        };
        assert_eq!(fakes.trail.facts(), [fact]);
    }

    #[tokio::test]
    async fn the_only_passkey_goes_and_no_session_ends_with_it() {
        let fakes = Fakes::default();
        let address = EmailAddress::parse("ana@example.com").unwrap();
        let other = fakes.sign_in(&address).await.unwrap();
        let asking = fakes.sign_in(&address).await.unwrap();
        let asker = FakeIssuer::asker(&asking.access_token);
        let only = fakes.hold_passkey(asker.user, 1);

        assert_eq!(remove(&fakes, asker, only).await, Ok(()));

        assert_eq!(held(&fakes, asker.user).await, []);
        for signed_in in [other, asking] {
            let refreshed = fakes
                .refresh_session()
                .execute(signed_in.refresh_token)
                .await;
            assert!(refreshed.is_ok());
        }
    }

    #[tokio::test]
    async fn a_passkey_the_person_does_not_hold_is_not_found() {
        let fakes = Fakes::default();
        let ana = fakes.asker("ana@example.com").await;
        let eva = fakes.asker("eva@example.com").await;
        let hers = fakes.hold_passkey(ana.user, 1);
        let eva_s = fakes.hold_passkey(eva.user, 2);

        for passkey in [eva_s, PasskeyId::generate()] {
            let refused = remove(&fakes, ana, passkey).await;
            assert_eq!(refused, Err("PASSKEY_NOT_FOUND"));
        }

        assert_eq!(held(&fakes, ana.user).await, [hers]);
        assert_eq!(held(&fakes, eva.user).await, [eva_s]);
        assert_eq!(fakes.trail.facts(), []);
    }

    #[tokio::test]
    async fn an_old_sign_in_is_told_before_an_ended_session_and_that_before_the_passkey() {
        let fakes = Fakes::default();
        let closed = fakes.asker("ana@example.com").await;
        let ana = fakes.asker("ana@example.com").await;
        let close = fakes.close_session();
        close.execute(ana, closed.session).await.unwrap();
        let passkey = fakes.hold_passkey(ana.user, 1);
        let unknown = PasskeyId::generate();
        let stale = fakes.clock.now() - Duration::minutes(11);

        for signed_in_at in [Some(stale), None] {
            for (asker, passkey) in [(closed, unknown), (ana, passkey)] {
                let refused = remove_signed_in_at(&fakes, asker, signed_in_at, passkey).await;
                assert_eq!(refused, Err("RECENT_SIGN_IN_REQUIRED"));
            }
        }
        for target in [passkey, unknown] {
            let refused = remove(&fakes, closed, target).await;
            assert_eq!(refused, Err("SESSION_ENDED"));
        }

        assert_eq!(held(&fakes, ana.user).await, [passkey]);
        assert_eq!(fakes.trail.facts(), []);
    }

    #[tokio::test]
    async fn a_session_that_is_not_a_live_one_of_the_asker_removes_nothing() {
        let fakes = Fakes::default();
        let idle = fakes.asker("ana@example.com").await;
        fakes.clock.advance(SessionLifetimes::STANDARD.idle);
        let ana = fakes.asker("ana@example.com").await;
        let eva = fakes.asker("eva@example.com").await;
        let passkey = fakes.hold_passkey(ana.user, 1);
        let borrowed = Asker {
            user: ana.user,
            session: eva.session,
        };
        let gone = Asker {
            user: UserId::generate(),
            session: ana.session,
        };

        for asker in [idle, borrowed, gone] {
            let refused = remove(&fakes, asker, passkey).await;
            assert_eq!(refused, Err("SESSION_ENDED"));
        }

        assert_eq!(held(&fakes, ana.user).await, [passkey]);
        assert_eq!(fakes.trail.facts(), []);
    }

    #[tokio::test]
    async fn a_store_that_is_down_is_unavailable_and_leaves_no_fact() {
        let fakes = Fakes::default();
        let ana = fakes.asker("ana@example.com").await;
        let passkey = fakes.hold_passkey(ana.user, 1);
        fakes.database.passkey_outage.set(true);

        let refused = remove(&fakes, ana, passkey).await;

        assert_eq!(refused, Err("IDENTITY_UNAVAILABLE"));
        assert_eq!(fakes.trail.facts(), []);
    }
}
