//! `RefreshSession`: trades a refresh token for new tokens (BAR-14 spec §3.5).

use std::sync::Arc;

use barras_kernel::Clock;

use crate::application::services::plan_or_lite::plan_or_lite;
use crate::domain::errors::IdentityError;
use crate::domain::refresh_token::RefreshToken;
use crate::domain::session::SessionLifetimes;
use crate::domain::sign_in::SignedIn;
use crate::ports::{
    AccessTokenIssuer, Digester, Plans, Refreshed, SecretSource, SecurityEvent, SecurityEvents,
    SessionStore,
};

/// Rotates the refresh token as `rotation::decide` says, then answers a new access token with
/// the account as it stands, read in the rotation's own step: after the step that spends the
/// token, only signing is left to fail (BAR-15 plan, R26). Any end of the session, a reuse
/// included, is `SessionEnded`, so that the answer says nothing of why. A reuse is told to the
/// security events alone (ADR-0046).
pub struct RefreshSession {
    pub secrets: Arc<dyn SecretSource>,
    pub digester: Arc<dyn Digester>,
    pub sessions: Arc<dyn SessionStore>,
    pub plans: Arc<dyn Plans>,
    pub issuer: Arc<dyn AccessTokenIssuer>,
    pub events: Arc<dyn SecurityEvents>,
    pub clock: Arc<dyn Clock>,
}

impl RefreshSession {
    pub async fn execute(&self, presented: RefreshToken) -> Result<SignedIn, IdentityError> {
        let refresh_token = self.secrets.refresh_token()?;
        let now = self.clock.now();
        let refreshed = self
            .sessions
            .rotate(
                self.digester.token(&presented),
                self.digester.token(&refresh_token),
                now,
                SessionLifetimes::STANDARD,
            )
            .await?;
        let rotated = match refreshed {
            Refreshed::Rotated(rotated) => rotated,
            Refreshed::Reused(session) => {
                self.events
                    .report(SecurityEvent::RefreshTokenReused { session });
                return Err(IdentityError::SessionEnded);
            }
            Refreshed::Refused => return Err(IdentityError::SessionEnded),
        };
        let entitlements = plan_or_lite(&*self.plans, rotated.account.id).await;
        let user = rotated.account.me(entitlements, now);
        let access_token = self.issuer.issue(
            user.id,
            rotated.session,
            user.role,
            user.entitlements,
            rotated.created_at,
            now,
        )?;
        Ok(SignedIn {
            access_token,
            refresh_token,
            new_user: false,
            user,
        })
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::{AppError, Entitlements, Plan};
    use time::Duration;

    use super::*;
    use crate::domain::email_address::EmailAddress;
    use crate::domain::rotation::GRACE;
    use crate::domain::sign_in::ACCESS_TOKEN_LIFETIME;
    use crate::testing::{FakeIssuer, Fakes};

    async fn signed_in(fakes: &Fakes) -> SignedIn {
        fakes
            .sign_in(&EmailAddress::parse("ana@example.com").unwrap())
            .await
            .unwrap()
    }

    async fn refresh(fakes: &Fakes, token: &RefreshToken) -> Result<SignedIn, IdentityError> {
        fakes.refresh_session().execute(token.clone()).await
    }

    fn ended(result: Result<SignedIn, IdentityError>) -> bool {
        result.is_err_and(|error| error.code() == "SESSION_ENDED")
    }

    /// The event of a reuse in the session that `signed_in` started.
    fn reuse_in(signed_in: &SignedIn) -> SecurityEvent {
        SecurityEvent::RefreshTokenReused {
            session: FakeIssuer::asker(&signed_in.access_token).session,
        }
    }

    #[tokio::test]
    async fn rotates_the_token_and_answers_the_account() {
        let fakes = Fakes::default();
        let first = signed_in(&fakes).await;
        fakes.clock.advance(Duration::minutes(20));

        let second = refresh(&fakes, &first.refresh_token).await.unwrap();

        assert_ne!(second.refresh_token, first.refresh_token);
        assert!(!second.new_user);
        assert_eq!(second.user, first.user);
        assert!(FakeIssuer::issued_for(&second.access_token, &second.user));
        assert_eq!(
            second.access_token.expires_at,
            fakes.clock.now() + ACCESS_TOKEN_LIFETIME
        );
        assert!(refresh(&fakes, &second.refresh_token).await.is_ok());
    }

    #[tokio::test]
    async fn every_refresh_carries_the_start_of_the_session_not_its_own_time() {
        let fakes = Fakes::default();
        let signed_in_at = fakes.clock.now();
        let first = signed_in(&fakes).await;
        fakes.clock.advance(Duration::minutes(20));
        let second = refresh(&fakes, &first.refresh_token).await.unwrap();
        fakes.clock.advance(Duration::minutes(20));

        let third = refresh(&fakes, &second.refresh_token).await.unwrap();

        assert_eq!(FakeIssuer::signed_in_at(&first.access_token), signed_in_at);
        assert_eq!(FakeIssuer::signed_in_at(&second.access_token), signed_in_at);
        assert_eq!(FakeIssuer::signed_in_at(&third.access_token), signed_in_at);
        assert_eq!(
            third.access_token.expires_at,
            fakes.clock.now() + ACCESS_TOKEN_LIFETIME
        );
    }

    #[tokio::test]
    async fn an_unknown_token_has_no_session() {
        let fakes = Fakes::default();
        signed_in(&fakes).await;

        assert!(ended(
            refresh(&fakes, &RefreshToken::parse(&"A".repeat(43)).unwrap()).await
        ));
        assert_eq!(fakes.events.reported(), []);
    }

    #[tokio::test]
    async fn a_reuse_after_the_grace_revokes_the_session_and_is_reported_once() {
        let fakes = Fakes::default();
        let first = signed_in(&fakes).await;
        let second = refresh(&fakes, &first.refresh_token).await.unwrap();
        fakes.clock.advance(GRACE);

        assert!(ended(refresh(&fakes, &first.refresh_token).await));
        assert_eq!(fakes.events.reported(), [reuse_in(&first)]);
        // The session has ended by now, so none of these is a reuse of its own.
        assert!(ended(refresh(&fakes, &first.refresh_token).await));
        assert!(ended(refresh(&fakes, &second.refresh_token).await));
        assert_eq!(fakes.events.reported(), [reuse_in(&first)]);
    }

    #[tokio::test]
    async fn a_reuse_after_the_successor_was_used_revokes_the_session_and_is_reported() {
        let fakes = Fakes::default();
        let first = signed_in(&fakes).await;
        let second = refresh(&fakes, &first.refresh_token).await.unwrap();
        let third = refresh(&fakes, &second.refresh_token).await.unwrap();

        assert!(ended(refresh(&fakes, &first.refresh_token).await));
        assert!(ended(refresh(&fakes, &third.refresh_token).await));
        assert_eq!(fakes.events.reported(), [reuse_in(&first)]);
    }

    #[tokio::test]
    async fn a_retry_within_the_grace_rotates_once_more_and_retires_the_lost_answer() {
        let fakes = Fakes::default();
        let first = signed_in(&fakes).await;
        let lost = refresh(&fakes, &first.refresh_token).await.unwrap();
        fakes.clock.advance(GRACE - Duration::seconds(1));

        let retried = refresh(&fakes, &first.refresh_token).await.unwrap();

        assert_ne!(retried.refresh_token, lost.refresh_token);
        assert!(refresh(&fakes, &retried.refresh_token).await.is_ok());
        assert_eq!(fakes.events.reported(), []);
        assert!(ended(refresh(&fakes, &lost.refresh_token).await));
        assert_eq!(fakes.events.reported(), [reuse_in(&first)]);
    }

    #[tokio::test]
    async fn a_second_retry_of_the_same_token_revokes_the_session() {
        let fakes = Fakes::default();
        let first = signed_in(&fakes).await;
        refresh(&fakes, &first.refresh_token).await.unwrap();
        let retried = refresh(&fakes, &first.refresh_token).await.unwrap();

        assert!(ended(refresh(&fakes, &first.refresh_token).await));
        assert!(ended(refresh(&fakes, &retried.refresh_token).await));
        assert_eq!(fakes.events.reported(), [reuse_in(&first)]);
    }

    #[tokio::test]
    async fn a_replaced_token_of_a_session_that_has_ended_is_refused_and_reports_nothing() {
        let expired = Fakes::default();
        let first = signed_in(&expired).await;
        refresh(&expired, &first.refresh_token).await.unwrap();
        expired.clock.advance(SessionLifetimes::STANDARD.idle);

        assert!(ended(refresh(&expired, &first.refresh_token).await));
        assert_eq!(expired.events.reported(), []);

        let signed_out = Fakes::default();
        let first = signed_in(&signed_out).await;
        let second = refresh(&signed_out, &first.refresh_token).await.unwrap();
        let sign_out = signed_out.sign_out();
        sign_out.execute(second.refresh_token).await.unwrap();
        signed_out.clock.advance(GRACE);

        assert!(ended(refresh(&signed_out, &first.refresh_token).await));
        assert_eq!(signed_out.events.reported(), []);
    }

    #[tokio::test]
    async fn a_session_unused_for_its_idle_lifetime_has_ended() {
        let fakes = Fakes::default();
        let first = signed_in(&fakes).await;
        fakes.clock.advance(SessionLifetimes::STANDARD.idle);

        assert!(ended(refresh(&fakes, &first.refresh_token).await));
    }

    #[tokio::test]
    async fn a_session_refreshed_often_still_ends_at_its_absolute_lifetime() {
        let fakes = Fakes::default();
        let mut token = signed_in(&fakes).await.refresh_token;
        for _ in 0..3 {
            fakes.clock.advance(Duration::days(29));
            token = refresh(&fakes, &token).await.unwrap().refresh_token;
        }

        fakes.clock.advance(Duration::days(3));

        assert!(ended(refresh(&fakes, &token).await));
    }

    #[tokio::test]
    async fn a_store_that_is_down_is_unavailable_and_spends_nothing() {
        let fakes = Fakes::default();
        let first = signed_in(&fakes).await;

        fakes.database.outage.set(true);
        let tries = [
            refresh(&fakes, &first.refresh_token).await,
            refresh(&fakes, &first.refresh_token).await,
        ];
        fakes.database.outage.set(false);
        fakes.clock.advance(GRACE + Duration::seconds(1));

        for down in tries {
            assert_eq!(down.unwrap_err().code(), "IDENTITY_UNAVAILABLE");
        }
        assert!(refresh(&fakes, &first.refresh_token).await.is_ok());
    }

    #[tokio::test]
    async fn the_account_and_its_token_are_on_the_persons_plan() {
        let fakes = Fakes::default();
        let first = signed_in(&fakes).await;
        let user = first.user.id;
        let pro = Entitlements::new(Plan::Pro, None);
        fakes.plans.put(user, pro);

        let signed = refresh(&fakes, &first.refresh_token).await.unwrap();

        assert_eq!(signed.user.entitlements, pro);
        assert!(FakeIssuer::issued_for(&signed.access_token, &signed.user));
        assert_eq!(fakes.plans.unread(), 0);
    }

    // What it presented is spent by then, so a refusal could sign the person out.
    #[tokio::test]
    async fn a_plan_that_cannot_be_read_goes_on_with_lite_and_is_reported() {
        let fakes = Fakes::default();
        let first = signed_in(&fakes).await;
        let user = first.user.id;
        fakes.plans.put(user, Entitlements::new(Plan::Pro, None));
        fakes.plans.outage.set(true);

        let signed = refresh(&fakes, &first.refresh_token).await.unwrap();

        assert_eq!(signed.user.entitlements, Entitlements::lite());
        assert!(FakeIssuer::issued_for(&signed.access_token, &signed.user));
        assert_eq!(fakes.plans.unread(), 1);
        fakes.plans.outage.set(false);
        let refreshed = fakes.refresh_session().execute(signed.refresh_token).await;
        assert_eq!(refreshed.unwrap().user.entitlements.plan(), Plan::Pro);
    }
}
