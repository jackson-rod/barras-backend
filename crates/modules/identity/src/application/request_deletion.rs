//! `RequestDeletion`: the person asks for their account's deletion, in 30 days or in 24 hours
//! (BAR-97 spec §3.10).

use std::sync::Arc;

use barras_kernel::Clock;
use time::OffsetDateTime;

use crate::domain::deletion::DeletionTiming;
use crate::domain::errors::IdentityError;
use crate::domain::recent_sign_in;
use crate::domain::session::{Asker, SessionLifetimes};
use crate::ports::{AccountStore, DeletionFact, DeletionStore, DeletionTrail, RetentionDigester};

/// The person and the session that ask, when their access token says they signed in, and when
/// the account is to go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RequestDeletionInput {
    pub asker: Asker,
    pub signed_in_at: Option<OffsetDateTime>,
    pub timing: DeletionTiming,
}

/// The deletion asked for: when it is due, and whether the person signs in with Apple, whose page
/// on removing an app the app then shows (BAR-97 spec §3.12).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccountDeletion {
    pub due_at: OffsetDateTime,
    pub apple_linked: bool,
}

/// Asks for a recent sign-in before anything is read. The address is read and digested before
/// the store's one step, which finds a person deleted in between gone (BAR-112 plan R2), and ends
/// every live session of the person, the asker's own included. The trail is told once the store
/// has written, and never of a request that failed.
pub struct RequestDeletion {
    pub accounts: Arc<dyn AccountStore>,
    pub retention: Arc<dyn RetentionDigester>,
    pub deletions: Arc<dyn DeletionStore>,
    pub trail: Arc<dyn DeletionTrail>,
    pub clock: Arc<dyn Clock>,
}

impl RequestDeletion {
    pub async fn execute(
        &self,
        input: RequestDeletionInput,
    ) -> Result<AccountDeletion, IdentityError> {
        // Read once: the sign-in's age, the due time and the session are judged at the same time.
        let now = self.clock.now();
        recent_sign_in::check(input.signed_in_at, now)?;
        let account = self.accounts.me(input.asker.user).await?;
        let digest = self.retention.address(&account.email);
        let due_at = input.timing.due_at(now);
        let requested = self
            .deletions
            .request(input.asker, digest, due_at, now, SessionLifetimes::STANDARD)
            .await?;
        self.trail.record(DeletionFact::DeletionAsked {
            user: input.asker.user,
            due_at: requested.due_at,
        });
        Ok(AccountDeletion {
            due_at: requested.due_at,
            apple_linked: requested.apple_linked,
        })
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::{AppError, UserId};
    use time::Duration;

    use super::*;
    use crate::application::SignInWithProviderInput;
    use crate::domain::deletion::PendingDeletion;
    use crate::domain::email_address::EmailAddress;
    use crate::domain::id_token::IdToken;
    use crate::domain::provider::Provider;
    use crate::domain::provider_identity::ProviderIdentity;
    use crate::domain::session::Revocation;
    use crate::testing::{FakeIssuer, Fakes, PEER};

    /// `asker`, signed in just now, asks for the deletion `timing` says.
    async fn request(
        fakes: &Fakes,
        asker: Asker,
        timing: DeletionTiming,
    ) -> Result<AccountDeletion, &'static str> {
        request_signed_in_at(fakes, asker, Some(fakes.clock.now()), timing).await
    }

    async fn request_signed_in_at(
        fakes: &Fakes,
        asker: Asker,
        signed_in_at: Option<OffsetDateTime>,
        timing: DeletionTiming,
    ) -> Result<AccountDeletion, &'static str> {
        let input = RequestDeletionInput {
            asker,
            signed_in_at,
            timing,
        };
        let asked = fakes.request_deletion().execute(input).await;
        asked.map_err(|error| error.code())
    }

    /// How many live sessions `asker`'s person has, as the side menu lists them.
    async fn live_sessions(fakes: &Fakes, asker: Asker) -> usize {
        fakes.list_sessions().execute(asker).await.unwrap().len()
    }

    /// Signs `address` up with `provider`, and answers who asks from the session it starts.
    async fn provider_asker(fakes: &Fakes, provider: Provider, address: &str) -> Asker {
        fakes.verifier.vouch_for(ProviderIdentity {
            provider,
            subject: address.to_owned(),
            email: Some(address.to_owned()),
            email_verified: true,
            hosted_domain: None,
        });
        let nonce = fakes.issue_nonce().execute(PEER).await.unwrap().nonce;
        let input = SignInWithProviderInput {
            provider,
            id_token: IdToken::parse("eyJ.eyJ.sig").unwrap(),
            nonce,
            consent: fakes.consent(),
            device_name: None,
            peer: PEER,
        };
        let signed_in = fakes.sign_in_with_provider().execute(input).await.unwrap();
        FakeIssuer::asker(&signed_in.access_token)
    }

    #[tokio::test]
    async fn asks_under_the_retention_digest_of_the_address_and_ends_every_session_of_the_person() {
        let fakes = Fakes::default();
        fakes.asker("ana@example.com").await;
        let ana = fakes.asker("ana@example.com").await;
        let eva = fakes.asker("eva@example.com").await;
        let now = fakes.clock.now();

        let asked = request(&fakes, ana, DeletionTiming::In30Days).await;

        let due_at = now + Duration::days(30);
        let expected = AccountDeletion {
            due_at,
            apple_linked: false,
        };
        assert_eq!(asked, Ok(expected));
        let pending = PendingDeletion {
            requested_at: now,
            due_at,
            warned_at: None,
        };
        let address = EmailAddress::parse("ana@example.com").unwrap();
        let digest = fakes.retention.address(&address);
        assert_eq!(
            fakes.database.pending_deletion(ana.user),
            Some((pending, digest))
        );
        let fact = DeletionFact::DeletionAsked {
            user: ana.user,
            due_at,
        };
        assert_eq!(fakes.trail.facts(), [fact]);
        assert_eq!(live_sessions(&fakes, ana).await, 0, "the asker's included");
        assert_eq!(live_sessions(&fakes, eva).await, 1, "another person's");
        let ended = fakes.database.revocations_of(ana.user);
        assert_eq!(ended, [Revocation::AccountDeletion; 2]);
        let account = fakes.database.me(ana.user).await.unwrap();
        assert_eq!(account.deletion_due_at, Some(due_at));
    }

    #[tokio::test]
    async fn an_old_sign_in_is_refused_before_anything_is_read() {
        let fakes = Fakes::default();
        let ana = fakes.asker("ana@example.com").await;
        let stale = fakes.clock.now() - Duration::minutes(11);
        fakes.take_every_port_down();

        for signed_in_at in [Some(stale), None] {
            let refused =
                request_signed_in_at(&fakes, ana, signed_in_at, DeletionTiming::In30Days).await;
            assert_eq!(refused, Err("RECENT_SIGN_IN_REQUIRED"));
        }

        assert_eq!(fakes.database.pending_deletion(ana.user), None);
        assert_eq!(fakes.trail.facts(), []);
    }

    #[tokio::test]
    async fn an_ended_session_or_a_person_who_is_gone_asks_for_nothing() {
        let fakes = Fakes::default();
        let closed = fakes.asker("ana@example.com").await;
        let ana = fakes.asker("ana@example.com").await;
        let close = fakes.close_session();
        close.execute(ana, closed.session).await.unwrap();
        let gone = Asker {
            user: UserId::generate(),
            session: ana.session,
        };

        for asker in [closed, gone] {
            let refused = request(&fakes, asker, DeletionTiming::In30Days).await;
            assert_eq!(refused, Err("SESSION_ENDED"));
        }

        assert_eq!(fakes.database.pending_deletion(ana.user), None);
        assert_eq!(live_sessions(&fakes, ana).await, 1);
        let ended = fakes.database.revocations_of(ana.user);
        assert_eq!(ended, [Revocation::Closed], "its first reason kept");
        assert_eq!(fakes.trail.facts(), []);
    }

    #[tokio::test]
    async fn a_store_that_is_down_is_unavailable_and_leaves_no_fact() {
        let fakes = Fakes::default();
        let ana = fakes.asker("ana@example.com").await;

        // The first fails the account's read, the second the store's step after it.
        for outage in [&fakes.database.outage, &fakes.database.deletion_outage] {
            outage.set(true);
            let refused = request(&fakes, ana, DeletionTiming::In30Days).await;
            assert_eq!(refused, Err("IDENTITY_UNAVAILABLE"));
            outage.set(false);
        }

        assert_eq!(fakes.database.pending_deletion(ana.user), None);
        assert_eq!(fakes.trail.facts(), []);
    }

    #[tokio::test]
    async fn a_second_request_replaces_the_due_time_and_keeps_the_warning_only_if_not_earlier() {
        let fakes = Fakes::default();
        let first = fakes.asker("ana@example.com").await;
        request(&fakes, first, DeletionTiming::In24Hours)
            .await
            .unwrap();
        fakes.clock.advance(Duration::hours(1));
        let warned_at = fakes.clock.now();
        fakes.database.warn_deletion(first.user, warned_at);

        // Asking ended every session: the person signs in again to ask again.
        fakes.clock.advance(Duration::hours(1));
        let later = fakes.clock.now();
        let second = fakes.asker("ana@example.com").await;
        let asked = request(&fakes, second, DeletionTiming::In30Days).await;

        let due_later = later + Duration::days(30);
        assert_eq!(asked.map(|asked| asked.due_at), Ok(due_later));
        let kept = PendingDeletion {
            requested_at: later,
            due_at: due_later,
            warned_at: Some(warned_at),
        };
        let pending = fakes.database.pending_deletion(second.user);
        assert_eq!(pending.map(|(pending, _)| pending), Some(kept));

        fakes.clock.advance(Duration::hours(1));
        let latest = fakes.clock.now();
        let third = fakes.asker("ana@example.com").await;
        let asked = request(&fakes, third, DeletionTiming::In24Hours).await;

        let due_earlier = latest + Duration::hours(24);
        assert_eq!(asked.map(|asked| asked.due_at), Ok(due_earlier));
        let warned_again = PendingDeletion {
            requested_at: latest,
            due_at: due_earlier,
            warned_at: None,
        };
        let pending = fakes.database.pending_deletion(third.user);
        assert_eq!(pending.map(|(pending, _)| pending), Some(warned_again));
        let asked = |due_at| DeletionFact::DeletionAsked {
            user: first.user,
            due_at,
        };
        let first_due = later - Duration::hours(2) + Duration::hours(24);
        assert_eq!(
            fakes.trail.facts(),
            [asked(first_due), asked(due_later), asked(due_earlier)]
        );
    }

    #[tokio::test]
    async fn says_whether_the_person_signs_in_with_apple() {
        let fakes = Fakes::default();
        let apple = provider_asker(&fakes, Provider::Apple, "ana@example.com").await;
        let google = provider_asker(&fakes, Provider::Google, "eva@gmail.com").await;
        let email = fakes.asker("leo@example.com").await;

        for (asker, linked) in [(apple, true), (google, false), (email, false)] {
            let asked = request(&fakes, asker, DeletionTiming::In30Days).await;
            assert_eq!(asked.map(|asked| asked.apple_linked), Ok(linked));
        }
    }
}
