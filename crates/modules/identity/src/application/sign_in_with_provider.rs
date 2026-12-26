//! `SignInWithProvider`: signs a person up or in with the ID token Apple or Google gave the app
//! (BAR-16 plan R5, R6).

use std::net::IpAddr;
use std::sync::Arc;

use barras_kernel::Clock;

use crate::application::services::plan_or_lite::plan_or_lite;
use crate::domain::consent::ConsentVersion;
use crate::domain::device_name::DeviceName;
use crate::domain::errors::IdentityError;
use crate::domain::id_token::IdToken;
use crate::domain::nonce::Nonce;
use crate::domain::provider::Provider;
use crate::domain::session::NewSession;
use crate::domain::sign_in::SignedIn;
use crate::ports::{
    AccessTokenIssuer, AccountStore, ConsentCatalog, Digester, IdTokenVerifier, NonceStore, Plans,
    SecretSource, SignInLimits,
};

/// The provider's ID token, the nonce `IssueNonce` handed out for it, the consent the person
/// accepted in the app, and the name of the device when the app gives one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignInWithProviderInput {
    pub provider: Provider,
    pub id_token: IdToken,
    pub nonce: Nonce,
    pub consent: ConsentVersion,
    pub device_name: Option<DeviceName>,
    pub peer: IpAddr,
}

/// Verifies the token, spends its nonce, and signs its subject's user in, linking or creating
/// them as `linking::decide` says; then issues the session's first tokens.
pub struct SignInWithProvider {
    pub limits: Arc<dyn SignInLimits>,
    pub catalog: Arc<dyn ConsentCatalog>,
    pub secrets: Arc<dyn SecretSource>,
    pub digester: Arc<dyn Digester>,
    pub verifier: Arc<dyn IdTokenVerifier>,
    pub nonces: Arc<dyn NonceStore>,
    pub accounts: Arc<dyn AccountStore>,
    pub plans: Arc<dyn Plans>,
    pub issuer: Arc<dyn AccessTokenIssuer>,
    pub clock: Arc<dyn Clock>,
}

impl SignInWithProvider {
    pub async fn execute(&self, input: SignInWithProviderInput) -> Result<SignedIn, IdentityError> {
        self.limits.sign_in(input.peer).await?;
        if input.consent != self.catalog.current().await?.version {
            return Err(IdentityError::ConsentOutdated);
        }
        // Drawn before the nonce is spent, so that a failure to draw spends nothing.
        let refresh_token = self.secrets.refresh_token()?;
        // Read once: the token's expiry and the access token's are judged at the same time.
        let now = self.clock.now();
        let nonce = self.digester.nonce(&input.nonce);
        let identity = self
            .verifier
            .verify(input.provider, &input.id_token, &nonce, now)?;
        // Spent after every check that can fail, so that a token only a replay could use again
        // is refused; a nonce no longer kept was spent, or has expired.
        if !self.nonces.consume(&nonce).await? {
            return Err(IdentityError::IdTokenInvalid);
        }
        let signed = self
            .accounts
            .sign_in_with_provider(
                &identity,
                &input.consent,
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
    use std::time::Duration as StdDuration;

    use barras_kernel::{AppError, Entitlements, Plan};

    use super::*;
    use crate::domain::email_address::EmailAddress;
    use crate::domain::provider_identity::ProviderIdentity;
    use crate::domain::sign_in::ACCESS_TOKEN_LIFETIME;
    use crate::testing::{FakeIssuer, Fakes, Limit, PEER};

    fn identity(provider: Provider, email: Option<&str>) -> ProviderIdentity {
        ProviderIdentity {
            provider,
            subject: "001234.abcdef".to_owned(),
            email: email.map(str::to_owned),
            email_verified: email.is_some(),
            hosted_domain: None,
        }
    }

    fn apple(email: Option<&str>) -> ProviderIdentity {
        identity(Provider::Apple, email)
    }

    fn address(text: &str) -> EmailAddress {
        EmailAddress::parse(text).unwrap()
    }

    /// A nonce the fakes keep, as the app gets one before it asks the provider for a token.
    async fn nonce(fakes: &Fakes) -> Nonce {
        fakes.issue_nonce().execute(PEER).await.unwrap().nonce
    }

    fn input(fakes: &Fakes, nonce: &Nonce) -> SignInWithProviderInput {
        SignInWithProviderInput {
            provider: Provider::Apple,
            id_token: IdToken::parse("eyJ.eyJ.sig").unwrap(),
            nonce: nonce.clone(),
            consent: fakes.consent(),
            device_name: None,
            peer: PEER,
        }
    }

    async fn sign_in(fakes: &Fakes, nonce: &Nonce) -> Result<SignedIn, IdentityError> {
        fakes
            .sign_in_with_provider()
            .execute(input(fakes, nonce))
            .await
    }

    /// Signs `identity` in with a nonce of its own.
    async fn sign_in_as(
        fakes: &Fakes,
        identity: ProviderIdentity,
    ) -> Result<SignedIn, IdentityError> {
        fakes.verifier.vouch_for(identity);
        let nonce = nonce(fakes).await;
        sign_in(fakes, &nonce).await
    }

    fn held(fakes: &Fakes, nonce: &Nonce) -> bool {
        fakes.nonces.holds(&fakes.digester.nonce(nonce))
    }

    fn code_of(result: Result<SignedIn, IdentityError>) -> &'static str {
        result.unwrap_err().code()
    }

    #[tokio::test]
    async fn a_new_subject_signs_up_on_lite_with_the_consent_and_spends_the_nonce() {
        let fakes = Fakes::default();
        fakes
            .verifier
            .vouch_for(apple(Some("x7k2@privaterelay.appleid.com")));
        let nonce = nonce(&fakes).await;

        let signed = sign_in(&fakes, &nonce).await.unwrap();

        assert!(signed.new_user);
        assert_eq!(signed.user.email, address("x7k2@privaterelay.appleid.com"));
        assert_eq!(signed.user.entitlements, Entitlements::lite());
        assert!(signed.user.consent_current);
        assert_eq!(
            signed.access_token.expires_at,
            fakes.clock.now() + ACCESS_TOKEN_LIFETIME
        );
        assert!(FakeIssuer::issued_for(&signed.access_token, &signed.user));
        assert!(!held(&fakes, &nonce));
        let refreshed = fakes
            .refresh_session()
            .execute(signed.refresh_token)
            .await
            .unwrap();
        assert_eq!(refreshed.user.id, signed.user.id);
    }

    #[tokio::test]
    async fn the_session_keeps_the_name_of_the_device_when_one_is_given() {
        let fakes = Fakes::default();
        let pixel = DeviceName::parse("Pixel 9 Pro").unwrap();
        fakes.verifier.vouch_for(apple(Some("ana@gmail.com")));
        let first = nonce(&fakes).await;
        let second = nonce(&fakes).await;

        let named = fakes
            .sign_in_with_provider()
            .execute(SignInWithProviderInput {
                device_name: Some(pixel.clone()),
                ..input(&fakes, &first)
            })
            .await
            .unwrap();
        sign_in(&fakes, &second).await.unwrap();

        assert_eq!(
            fakes.database.device_names_of(named.user.id),
            [Some(pixel), None]
        );
    }

    #[tokio::test]
    async fn a_known_subject_signs_its_user_in_without_an_address() {
        let fakes = Fakes::default();
        let first = sign_in_as(&fakes, apple(Some("ana@example.com")))
            .await
            .unwrap();

        // Apple names the address in the first token alone.
        let again = sign_in_as(&fakes, apple(None)).await.unwrap();

        assert!(!again.new_user);
        assert_eq!(again.user.id, first.user.id);
    }

    #[tokio::test]
    async fn a_linkable_address_links_the_user_who_holds_it() {
        let fakes = Fakes::default();
        let by_code = fakes.sign_in(&address("ana@example.com")).await.unwrap();

        let linked = sign_in_as(&fakes, apple(Some("ana@example.com")))
            .await
            .unwrap();
        let by_subject = sign_in_as(&fakes, apple(None)).await.unwrap();

        assert!(!linked.new_user);
        assert_eq!(linked.user.id, by_code.user.id);
        assert_eq!(by_subject.user.id, by_code.user.id);
    }

    #[tokio::test]
    async fn an_unknown_subject_without_a_linkable_address_is_refused_and_creates_nothing() {
        let fakes = Fakes::default();
        // Google is not authoritative for another provider's address outside a Workspace.
        let google = identity(Provider::Google, Some("ana@example.com"));
        let unverified = ProviderIdentity {
            email_verified: false,
            ..apple(Some("ana@example.com"))
        };

        assert_eq!(
            code_of(sign_in_as(&fakes, google.clone()).await),
            "EMAIL_NOT_VERIFIED"
        );
        assert_eq!(
            code_of(sign_in_as(&fakes, unverified.clone()).await),
            "EMAIL_NOT_VERIFIED"
        );
        assert_eq!(
            code_of(sign_in_as(&fakes, apple(None)).await),
            "EMAIL_NOT_VERIFIED"
        );
        let by_code = fakes.sign_in(&address("ana@example.com")).await.unwrap();
        assert!(by_code.new_user);

        // A user who holds the address changes nothing: the provider does not vouch for it.
        assert_eq!(
            code_of(sign_in_as(&fakes, google).await),
            "EMAIL_NOT_VERIFIED"
        );
        assert_eq!(
            code_of(sign_in_as(&fakes, unverified).await),
            "EMAIL_NOT_VERIFIED"
        );
        assert_eq!(
            code_of(sign_in_as(&fakes, apple(None)).await),
            "EMAIL_NOT_VERIFIED"
        );
    }

    #[tokio::test]
    async fn a_refused_client_reads_nothing_and_spends_no_nonce() {
        let fakes = Fakes::default();
        fakes.verifier.vouch_for(apple(Some("ana@example.com")));
        let nonce = nonce(&fakes).await;
        fakes
            .limits
            .refuse(Limit::SignInsFrom(PEER), StdDuration::from_secs(60));
        fakes.catalog.outage.set(true);
        fakes.verifier.outage.set(true);

        let error = sign_in(&fakes, &nonce).await.unwrap_err();

        assert_eq!(error.code(), "RATE_LIMITED");
        assert_eq!(error.retry_after(), Some(StdDuration::from_secs(60)));
        assert!(held(&fakes, &nonce));
    }

    #[tokio::test]
    async fn an_outdated_consent_spends_no_nonce() {
        let fakes = Fakes::default();
        fakes.verifier.vouch_for(apple(Some("ana@example.com")));
        let nonce = nonce(&fakes).await;
        let accepted = input(&fakes, &nonce);
        fakes.catalog.publish("v2", fakes.clock.now());

        let outdated = fakes.sign_in_with_provider().execute(accepted).await;

        assert_eq!(code_of(outdated), "CONSENT_OUTDATED");
        assert!(held(&fakes, &nonce));
        assert!(sign_in(&fakes, &nonce).await.is_ok());
    }

    #[tokio::test]
    async fn an_outage_before_the_nonce_is_spent_spends_none() {
        let fakes = Fakes::default();
        fakes.verifier.vouch_for(apple(Some("ana@example.com")));
        let nonce = nonce(&fakes).await;

        fakes.limits.outage.set(true);
        assert_eq!(
            code_of(sign_in(&fakes, &nonce).await),
            "SIGN_IN_UNAVAILABLE"
        );
        fakes.limits.outage.set(false);
        fakes.catalog.outage.set(true);
        assert_eq!(
            code_of(sign_in(&fakes, &nonce).await),
            "IDENTITY_UNAVAILABLE"
        );
        fakes.catalog.outage.set(false);
        // A key set not loaded yet.
        fakes.verifier.outage.set(true);
        assert_eq!(
            code_of(sign_in(&fakes, &nonce).await),
            "SIGN_IN_UNAVAILABLE"
        );
        fakes.verifier.outage.set(false);
        fakes.nonces.outage.set(true);
        assert_eq!(
            code_of(sign_in(&fakes, &nonce).await),
            "SIGN_IN_UNAVAILABLE"
        );
        fakes.nonces.outage.set(false);

        assert!(held(&fakes, &nonce));
        assert!(sign_in(&fakes, &nonce).await.is_ok());
    }

    #[tokio::test]
    async fn a_failed_draw_reads_no_token_and_spends_no_nonce() {
        let fakes = Fakes::default();
        fakes.verifier.vouch_for(apple(Some("ana@example.com")));
        let nonce = nonce(&fakes).await;
        fakes.secrets.outage.set(true);
        // Down too, so that a token read before the draw would answer its own code.
        fakes.verifier.outage.set(true);

        assert_eq!(
            code_of(sign_in(&fakes, &nonce).await),
            "IDENTITY_UNAVAILABLE"
        );
        assert!(held(&fakes, &nonce));

        fakes.secrets.outage.set(false);
        fakes.verifier.outage.set(false);
        assert!(sign_in(&fakes, &nonce).await.unwrap().new_user);
    }

    #[tokio::test]
    async fn a_refused_token_spends_no_nonce() {
        let fakes = Fakes::default();
        let nonce = nonce(&fakes).await;
        fakes.verifier.refuse();

        assert_eq!(code_of(sign_in(&fakes, &nonce).await), "ID_TOKEN_INVALID");
        assert!(held(&fakes, &nonce));
    }

    #[tokio::test]
    async fn a_nonce_signs_in_once_and_only_while_it_is_kept() {
        let fakes = Fakes::default();
        fakes.verifier.vouch_for(apple(Some("ana@example.com")));
        let spent = nonce(&fakes).await;
        assert!(sign_in(&fakes, &spent).await.is_ok());
        let expired = nonce(&fakes).await;
        fakes.clock.advance(Nonce::LIFETIME);
        let never_issued = Nonce::parse(&"A".repeat(43)).unwrap();

        assert_eq!(code_of(sign_in(&fakes, &spent).await), "ID_TOKEN_INVALID");
        assert_eq!(code_of(sign_in(&fakes, &expired).await), "ID_TOKEN_INVALID");
        assert_eq!(
            code_of(sign_in(&fakes, &never_issued).await),
            "ID_TOKEN_INVALID"
        );
    }

    #[tokio::test]
    async fn an_account_store_that_is_down_is_unavailable_and_the_nonce_is_spent() {
        let fakes = Fakes::default();
        fakes.verifier.vouch_for(apple(Some("ana@example.com")));
        let nonce = nonce(&fakes).await;
        fakes.database.outage.set(true);
        let down = sign_in(&fakes, &nonce).await;
        fakes.database.outage.set(false);

        // The sign-in's write follows the nonce's spend, and no transaction spans Valkey and
        // Postgres: the app asks for a new nonce and a new token.
        assert_eq!(code_of(down), "IDENTITY_UNAVAILABLE");
        assert_eq!(code_of(sign_in(&fakes, &nonce).await), "ID_TOKEN_INVALID");
    }

    #[tokio::test]
    async fn the_account_and_its_token_are_on_the_persons_plan() {
        let fakes = Fakes::default();
        let ana = apple(Some("ana@example.com"));
        let user = sign_in_as(&fakes, ana.clone()).await.unwrap().user.id;
        let pro = Entitlements::new(Plan::Pro, None);
        fakes.plans.put(user, pro);

        let signed = sign_in_as(&fakes, ana).await.unwrap();

        assert_eq!(signed.user.entitlements, pro);
        assert!(FakeIssuer::issued_for(&signed.access_token, &signed.user));
        assert_eq!(fakes.plans.unread(), 0);
    }

    // What it presented is spent by then, so a refusal could sign the person out.
    #[tokio::test]
    async fn a_plan_that_cannot_be_read_goes_on_with_lite_and_is_reported() {
        let fakes = Fakes::default();
        let ana = apple(Some("ana@example.com"));
        let user = sign_in_as(&fakes, ana.clone()).await.unwrap().user.id;
        fakes.plans.put(user, Entitlements::new(Plan::Pro, None));
        fakes.plans.outage.set(true);

        let signed = sign_in_as(&fakes, ana).await.unwrap();

        assert_eq!(signed.user.entitlements, Entitlements::lite());
        assert!(FakeIssuer::issued_for(&signed.access_token, &signed.user));
        assert_eq!(fakes.plans.unread(), 1);
        fakes.plans.outage.set(false);
        let refreshed = fakes.refresh_session().execute(signed.refresh_token).await;
        assert_eq!(refreshed.unwrap().user.entitlements.plan(), Plan::Pro);
    }
}
