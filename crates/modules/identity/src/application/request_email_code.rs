//! `RequestEmailCode`: sends a sign-in code to an address (BAR-14 spec §3.2).

use std::net::IpAddr;
use std::sync::Arc;

use crate::domain::code::Code;
use crate::domain::consent::ConsentVersion;
use crate::domain::email_address::EmailAddress;
use crate::domain::errors::IdentityError;
use crate::domain::identity_email::IdentityEmail;
use crate::ports::{
    CodeChallenges, ConsentCatalog, Digester, IdentityMailer, SecretSource, SignInLimits,
};

/// What `RequestEmailCode` takes: the address, the consent the person accepted, and the
/// client's address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestEmailCodeInput {
    pub email: EmailAddress,
    pub consent: ConsentVersion,
    pub peer: IpAddr,
}

/// Stores a new code for the address, which replaces any before it, and queues its email.
/// It never reads the accounts, so its answer says nothing of whether the address has one.
pub struct RequestEmailCode {
    pub catalog: Arc<dyn ConsentCatalog>,
    pub limits: Arc<dyn SignInLimits>,
    pub digester: Arc<dyn Digester>,
    pub secrets: Arc<dyn SecretSource>,
    pub challenges: Arc<dyn CodeChallenges>,
    pub mailer: Arc<dyn IdentityMailer>,
}

impl RequestEmailCode {
    pub async fn execute(&self, input: RequestEmailCodeInput) -> Result<(), IdentityError> {
        if self.catalog.current().await?.version != input.consent {
            return Err(IdentityError::ConsentOutdated);
        }
        let address = self.digester.address(&input.email);
        let place = self.mailer.reserve()?;
        self.limits.code_request(input.peer, &address).await?;
        let code = self.secrets.code()?;
        let digest = self.digester.code(&address, &code);
        self.challenges
            .store(address, digest, input.consent, Code::LIFETIME)
            .await?;
        place.fill(IdentityEmail::code(input.email, &code));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;
    use std::time::Duration;

    use barras_kernel::{AppError, Clock};

    use super::*;
    use crate::application::VerifyEmailCodeInput;
    use crate::testing::{Fakes, Limit, PEER};

    fn ana() -> EmailAddress {
        EmailAddress::parse("ana@example.com").unwrap()
    }

    fn input(fakes: &Fakes, email: EmailAddress) -> RequestEmailCodeInput {
        RequestEmailCodeInput {
            email,
            consent: fakes.consent(),
            peer: PEER,
        }
    }

    #[tokio::test]
    async fn queues_a_code_whether_the_address_has_an_account_or_not() {
        let fakes = Fakes::default();
        let known = EmailAddress::parse("luis@example.com").unwrap();
        fakes.sign_in(&known).await.unwrap();

        fakes
            .request_email_code()
            .execute(input(&fakes, ana()))
            .await
            .unwrap();
        fakes
            .request_email_code()
            .execute(input(&fakes, known.clone()))
            .await
            .unwrap();

        let sent = fakes.mailer.sent();
        assert_eq!(sent.len(), 3);
        assert_eq!(sent[1].to(), &ana());
        assert_eq!(sent[2].to(), &known);
        assert_ne!(
            fakes.mailer.code_sent_to(&ana()),
            fakes.mailer.code_sent_to(&known)
        );
    }

    #[tokio::test]
    async fn an_older_consent_is_outdated_and_sends_nothing() {
        let fakes = Fakes::default();
        let older = fakes.consent();
        fakes.catalog.publish("v2", fakes.clock.now());

        let error = fakes
            .request_email_code()
            .execute(RequestEmailCodeInput {
                consent: older,
                ..input(&fakes, ana())
            })
            .await
            .unwrap_err();

        assert_eq!(error.code(), "CONSENT_OUTDATED");
        assert!(fakes.mailer.sent().is_empty());
    }

    #[tokio::test]
    async fn a_limit_on_the_client_refuses_every_address_from_it() {
        let fakes = Fakes::default();
        let other = Ipv4Addr::new(192, 0, 2, 7).into();
        fakes
            .limits
            .refuse(Limit::CodeRequestsFrom(PEER), Duration::from_secs(60));

        let error = fakes
            .request_email_code()
            .execute(input(&fakes, ana()))
            .await
            .unwrap_err();
        let from_another = fakes
            .request_email_code()
            .execute(RequestEmailCodeInput {
                peer: other,
                ..input(&fakes, ana())
            })
            .await;

        assert_eq!(error.code(), "RATE_LIMITED");
        assert_eq!(error.retry_after(), Some(Duration::from_secs(60)));
        assert!(from_another.is_ok());
        assert_eq!(fakes.mailer.sent().len(), 1);
    }

    #[tokio::test]
    async fn a_limit_on_the_address_leaves_the_others_from_the_same_client() {
        let fakes = Fakes::default();
        let digest = fakes.digester.address(&ana());
        fakes
            .limits
            .refuse(Limit::CodeRequestsFor(digest), Duration::from_secs(3_600));

        let error = fakes
            .request_email_code()
            .execute(input(&fakes, ana()))
            .await
            .unwrap_err();
        let luis = EmailAddress::parse("luis@example.com").unwrap();
        let another_address = fakes
            .request_email_code()
            .execute(input(&fakes, luis))
            .await;

        assert_eq!(error.code(), "RATE_LIMITED");
        assert_eq!(error.retry_after(), Some(Duration::from_secs(3_600)));
        assert!(another_address.is_ok());
    }

    #[tokio::test]
    async fn a_full_queue_or_a_store_that_is_down_is_sign_in_unavailable() {
        let fakes = Fakes::default();

        fakes.mailer.outage.set(true);
        let queue_full = fakes
            .request_email_code()
            .execute(input(&fakes, ana()))
            .await;
        fakes.mailer.outage.set(false);
        fakes.challenges.outage.set(true);
        let challenges_down = fakes
            .request_email_code()
            .execute(input(&fakes, ana()))
            .await;
        fakes.challenges.outage.set(false);
        fakes.limits.outage.set(true);
        let limits_down = fakes
            .request_email_code()
            .execute(input(&fakes, ana()))
            .await;

        assert_eq!(queue_full.unwrap_err().code(), "SIGN_IN_UNAVAILABLE");
        assert_eq!(challenges_down.unwrap_err().code(), "SIGN_IN_UNAVAILABLE");
        assert_eq!(limits_down.unwrap_err().code(), "SIGN_IN_UNAVAILABLE");
        assert!(fakes.mailer.sent().is_empty());
    }

    #[tokio::test]
    async fn a_full_queue_keeps_the_code_before_it_and_reaches_no_limit() {
        let fakes = Fakes::default();
        fakes
            .request_email_code()
            .execute(input(&fakes, ana()))
            .await
            .unwrap();
        let first = fakes.mailer.code_sent_to(&ana()).unwrap();

        fakes.mailer.outage.set(true);
        // A limit reached would answer RATE_LIMITED: the full queue answers first.
        let digest = fakes.digester.address(&ana());
        fakes
            .limits
            .refuse(Limit::CodeRequestsFor(digest), Duration::from_secs(60));
        let resend = fakes
            .request_email_code()
            .execute(input(&fakes, ana()))
            .await;
        fakes.mailer.outage.set(false);
        let verified = fakes
            .verify_email_code()
            .execute(VerifyEmailCodeInput {
                email: ana(),
                code: first,
                device_name: None,
                peer: PEER,
            })
            .await;

        assert_eq!(resend.unwrap_err().code(), "SIGN_IN_UNAVAILABLE");
        assert!(verified.is_ok());
    }

    #[tokio::test]
    async fn a_catalog_that_is_down_is_unavailable() {
        let fakes = Fakes::default();
        fakes.catalog.outage.set(true);

        let error = fakes
            .request_email_code()
            .execute(input(&fakes, ana()))
            .await
            .unwrap_err();

        assert_eq!(error.code(), "IDENTITY_UNAVAILABLE");
    }
}
