//! `VerifyEmailCode`: signs a person up or in with the code sent to their address (BAR-14
//! spec §3.2, §3.3).

use std::net::IpAddr;
use std::sync::Arc;

use barras_kernel::Clock;

use crate::application::services::plan_or_lite::plan_or_lite;
use crate::domain::code::Code;
use crate::domain::consent::ConsentVersion;
use crate::domain::device_name::DeviceName;
use crate::domain::email_address::EmailAddress;
use crate::domain::errors::IdentityError;
use crate::domain::session::NewSession;
use crate::domain::sign_in::SignedIn;
use crate::ports::{
    AccessTokenIssuer, AccountStore, Attempt, CodeChallenges, ConsentCatalog, Digester, Plans,
    SecretSource, SignInLimits,
};

/// What `VerifyEmailCode` takes: the address, the code typed, the name of the device when the app
/// gives one, and the client's address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifyEmailCodeInput {
    pub email: EmailAddress,
    pub code: Code,
    pub device_name: Option<DeviceName>,
    pub peer: IpAddr,
}

/// Spends one attempt of the address's code. A right code creates the account on the first
/// sign-in, starts a session, and answers its tokens. Every read that can fail comes before
/// the attempt, so that an outage spends no attempt (BAR-15 plan, R25). The sign-in's write
/// cannot: Postgres failing after a right code's attempt spends that code, and the person asks
/// for a new one (ADR-0039).
pub struct VerifyEmailCode {
    pub limits: Arc<dyn SignInLimits>,
    pub catalog: Arc<dyn ConsentCatalog>,
    pub secrets: Arc<dyn SecretSource>,
    pub digester: Arc<dyn Digester>,
    pub challenges: Arc<dyn CodeChallenges>,
    pub accounts: Arc<dyn AccountStore>,
    pub plans: Arc<dyn Plans>,
    pub issuer: Arc<dyn AccessTokenIssuer>,
    pub clock: Arc<dyn Clock>,
}

/// The consent a right code was asked with; a wrong code, or none live, is refused.
fn signed_consent(attempt: Attempt) -> Result<ConsentVersion, IdentityError> {
    match attempt {
        Attempt::Signed(consent) => Ok(consent),
        // The last wrong guess leaves no live code (BAR-15 plan, R22).
        Attempt::Wrong { attempts_left: 0 } | Attempt::NoChallenge => {
            Err(IdentityError::CodeExpired)
        }
        Attempt::Wrong { .. } => Err(IdentityError::CodeInvalid),
        Attempt::Locked { retry_after } => Err(IdentityError::RateLimited { retry_after }),
    }
}

impl VerifyEmailCode {
    pub async fn execute(&self, input: VerifyEmailCodeInput) -> Result<SignedIn, IdentityError> {
        self.limits.verify(input.peer).await?;
        let current = self.catalog.current().await?.version;
        let refresh_token = self.secrets.refresh_token()?;
        let address = self.digester.address(&input.email);
        let code = self.digester.code(&address, &input.code);
        let consent = signed_consent(
            self.challenges
                .attempt(address, code, Code::GUESSES)
                .await?,
        )?;
        if consent != current {
            return Err(IdentityError::ConsentOutdated);
        }
        let now = self.clock.now();
        let signed = self
            .accounts
            .sign_up_or_in(
                &input.email,
                &consent,
                NewSession {
                    token: self.digester.token(&refresh_token),
                    device_name: input.device_name,
                },
                now,
            )
            .await?;
        let entitlements = plan_or_lite(&*self.plans, signed.account.id).await;
        let user = signed.account.me(entitlements, now);
        let access_token = self.issuer.issue(
            user.id,
            signed.session,
            user.role,
            user.entitlements,
            now,
            now,
        )?;
        Ok(SignedIn {
            access_token,
            refresh_token,
            new_user: signed.new_user,
            user,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;
    use std::time::Duration as StdDuration;

    use barras_kernel::{AppError, Entitlements, Plan};
    use time::Duration;

    use super::*;
    use crate::application::RequestEmailCodeInput;
    use crate::domain::sign_in::ACCESS_TOKEN_LIFETIME;
    use crate::testing::{FakeIssuer, Fakes, Limit, PEER};

    fn ana() -> EmailAddress {
        EmailAddress::parse("ana@example.com").unwrap()
    }

    async fn request(fakes: &Fakes) -> Code {
        fakes
            .request_email_code()
            .execute(RequestEmailCodeInput {
                email: ana(),
                consent: fakes.consent(),
                peer: PEER,
            })
            .await
            .unwrap();
        fakes.mailer.code_sent_to(&ana()).unwrap()
    }

    async fn verify(fakes: &Fakes, code: &Code) -> Result<SignedIn, IdentityError> {
        verify_from(fakes, code, PEER).await
    }

    async fn verify_from(
        fakes: &Fakes,
        code: &Code,
        peer: IpAddr,
    ) -> Result<SignedIn, IdentityError> {
        fakes
            .verify_email_code()
            .execute(VerifyEmailCodeInput {
                email: ana(),
                code: code.clone(),
                device_name: None,
                peer,
            })
            .await
    }

    fn wrong() -> Code {
        Code::parse("999999").unwrap()
    }

    fn code_of(result: Result<SignedIn, IdentityError>) -> &'static str {
        result.unwrap_err().code()
    }

    #[tokio::test]
    async fn the_first_sign_in_creates_the_account_and_the_next_finds_it() {
        let fakes = Fakes::default();
        let start = fakes.clock.now();

        let first = verify(&fakes, &request(&fakes).await).await.unwrap();
        fakes.clock.advance(Duration::minutes(1));
        let second = verify(&fakes, &request(&fakes).await).await.unwrap();

        assert!(first.new_user);
        assert_eq!(first.user.email, ana());
        assert_eq!(first.user.entitlements, Entitlements::lite());
        assert!(first.user.consent_current);
        assert_eq!(first.access_token.expires_at, start + ACCESS_TOKEN_LIFETIME);
        assert!(FakeIssuer::issued_for(&first.access_token, &first.user));
        assert!(!second.new_user);
        assert_eq!(second.user.id, first.user.id);
        assert_eq!(second.user.created_at, first.user.created_at);
        assert_ne!(second.refresh_token, first.refresh_token);
        assert_ne!(second.access_token, first.access_token);
    }

    #[tokio::test]
    async fn the_session_keeps_the_name_of_the_device_when_one_is_given() {
        let fakes = Fakes::default();
        let pixel = DeviceName::parse("Pixel 9 Pro").unwrap();

        let code = request(&fakes).await;
        let named = fakes
            .verify_email_code()
            .execute(VerifyEmailCodeInput {
                email: ana(),
                code,
                device_name: Some(pixel.clone()),
                peer: PEER,
            })
            .await
            .unwrap();
        verify(&fakes, &request(&fakes).await).await.unwrap();

        assert_eq!(
            fakes.database.device_names_of(named.user.id),
            [Some(pixel), None]
        );
    }

    #[tokio::test]
    async fn a_wrong_code_is_invalid_while_attempts_are_left() {
        let fakes = Fakes::default();
        let code = request(&fakes).await;

        for _ in 1..Code::GUESSES.per_code {
            assert_eq!(code_of(verify(&fakes, &wrong()).await), "CODE_INVALID");
        }

        assert!(verify(&fakes, &code).await.is_ok());
    }

    #[tokio::test]
    async fn the_last_wrong_guess_leaves_no_code() {
        let fakes = Fakes::default();
        let code = request(&fakes).await;
        for _ in 1..Code::GUESSES.per_code {
            verify(&fakes, &wrong()).await.unwrap_err();
        }

        assert_eq!(code_of(verify(&fakes, &wrong()).await), "CODE_EXPIRED");
        assert_eq!(code_of(verify(&fakes, &code).await), "CODE_EXPIRED");
    }

    #[tokio::test]
    async fn no_live_code_is_expired() {
        let fakes = Fakes::default();
        assert_eq!(code_of(verify(&fakes, &wrong()).await), "CODE_EXPIRED");

        let used = request(&fakes).await;
        verify(&fakes, &used).await.unwrap();
        assert_eq!(code_of(verify(&fakes, &used).await), "CODE_EXPIRED");

        let late = request(&fakes).await;
        fakes.clock.advance(Code::LIFETIME);
        assert_eq!(code_of(verify(&fakes, &late).await), "CODE_EXPIRED");
    }

    #[tokio::test]
    async fn a_new_request_replaces_the_code_and_its_attempts() {
        let fakes = Fakes::default();
        let replaced = request(&fakes).await;
        for _ in 1..Code::GUESSES.per_code {
            verify(&fakes, &wrong()).await.unwrap_err();
        }

        let code = request(&fakes).await;

        assert_eq!(code_of(verify(&fakes, &replaced).await), "CODE_INVALID");
        for _ in 2..Code::GUESSES.per_code {
            verify(&fakes, &wrong()).await.unwrap_err();
        }
        assert!(verify(&fakes, &code).await.is_ok());
    }

    #[tokio::test]
    async fn ten_wrong_guesses_a_day_lock_the_address_until_the_next() {
        let fakes = Fakes::default();
        fakes.clock.advance(Duration::DAY - Duration::minutes(5));
        for _ in 0..2 {
            request(&fakes).await;
            for _ in 0..Code::GUESSES.per_code {
                verify(&fakes, &wrong()).await.unwrap_err();
            }
        }
        assert_eq!(code_of(verify(&fakes, &wrong()).await), "CODE_EXPIRED");
        let code = request(&fakes).await;
        fakes.clock.advance(Duration::minutes(3));

        for _ in 0..Code::GUESSES.per_code {
            let error = verify(&fakes, &code).await.unwrap_err();
            assert_eq!(error.code(), "RATE_LIMITED");
            assert_eq!(error.retry_after(), Some(StdDuration::from_secs(120)));
        }

        fakes.clock.advance(Duration::minutes(2));
        assert!(verify(&fakes, &code).await.is_ok());
    }

    #[tokio::test]
    async fn guesses_with_no_live_code_count_for_nothing() {
        let fakes = Fakes::default();
        for _ in 0..2 * Code::GUESSES.wrong_per_window {
            assert_eq!(code_of(verify(&fakes, &wrong()).await), "CODE_EXPIRED");
        }

        let code = request(&fakes).await;

        assert_eq!(code_of(verify(&fakes, &wrong()).await), "CODE_INVALID");
        assert!(verify(&fakes, &code).await.is_ok());
    }

    #[tokio::test]
    async fn a_consent_published_after_the_request_is_outdated() {
        let fakes = Fakes::default();
        let code = request(&fakes).await;
        fakes.catalog.publish("v2", fakes.clock.now());

        assert_eq!(code_of(verify(&fakes, &code).await), "CONSENT_OUTDATED");
    }

    #[tokio::test]
    async fn a_refused_client_spends_no_attempt() {
        let fakes = Fakes::default();
        let code = request(&fakes).await;
        fakes
            .limits
            .refuse(Limit::VerifiesFrom(PEER), StdDuration::from_secs(60));

        for _ in 0..Code::GUESSES.per_code {
            let error = verify(&fakes, &wrong()).await.unwrap_err();
            assert_eq!(error.code(), "RATE_LIMITED");
            assert_eq!(error.retry_after(), Some(StdDuration::from_secs(60)));
        }

        let other = Ipv4Addr::new(192, 0, 2, 7).into();
        assert!(verify_from(&fakes, &code, other).await.is_ok());
    }

    #[tokio::test]
    async fn an_outage_before_the_attempt_spends_none() {
        let fakes = Fakes::default();
        let code = request(&fakes).await;

        fakes.catalog.outage.set(true);
        assert_eq!(code_of(verify(&fakes, &code).await), "IDENTITY_UNAVAILABLE");
        fakes.catalog.outage.set(false);
        fakes.limits.outage.set(true);
        assert_eq!(code_of(verify(&fakes, &code).await), "SIGN_IN_UNAVAILABLE");
        fakes.limits.outage.set(false);
        fakes.challenges.outage.set(true);
        assert_eq!(code_of(verify(&fakes, &code).await), "SIGN_IN_UNAVAILABLE");
        fakes.challenges.outage.set(false);

        assert!(verify(&fakes, &code).await.is_ok());
    }

    #[tokio::test]
    async fn an_account_store_that_is_down_is_unavailable_and_the_right_code_is_spent() {
        let fakes = Fakes::default();
        let code = request(&fakes).await;
        fakes.database.outage.set(true);
        let down = verify(&fakes, &code).await;
        fakes.database.outage.set(false);

        // The sign-in's write follows the attempt, and no transaction spans Valkey and Postgres.
        assert_eq!(code_of(down), "IDENTITY_UNAVAILABLE");
        assert_eq!(code_of(verify(&fakes, &code).await), "CODE_EXPIRED");
    }

    #[tokio::test]
    async fn the_account_and_its_token_are_on_the_persons_plan() {
        let fakes = Fakes::default();
        let ana = EmailAddress::parse("ana@example.com").unwrap();
        let user = fakes.sign_in(&ana).await.unwrap().user.id;
        let pro = Entitlements::new(Plan::Pro, None);
        fakes.plans.put(user, pro);

        let signed = fakes.sign_in(&ana).await.unwrap();

        assert_eq!(signed.user.entitlements, pro);
        assert!(FakeIssuer::issued_for(&signed.access_token, &signed.user));
        assert_eq!(fakes.plans.unread(), 0);
    }

    // What it presented is spent by then, so a refusal could sign the person out.
    #[tokio::test]
    async fn a_plan_that_cannot_be_read_goes_on_with_lite_and_is_reported() {
        let fakes = Fakes::default();
        let ana = EmailAddress::parse("ana@example.com").unwrap();
        let user = fakes.sign_in(&ana).await.unwrap().user.id;
        fakes.plans.put(user, Entitlements::new(Plan::Pro, None));
        fakes.plans.outage.set(true);

        let signed = fakes.sign_in(&ana).await.unwrap();

        assert_eq!(signed.user.entitlements, Entitlements::lite());
        assert!(FakeIssuer::issued_for(&signed.access_token, &signed.user));
        assert_eq!(fakes.plans.unread(), 1);
        fakes.plans.outage.set(false);
        let refreshed = fakes.refresh_session().execute(signed.refresh_token).await;
        assert_eq!(refreshed.unwrap().user.entitlements.plan(), Plan::Pro);
    }
}
