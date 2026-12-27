//! `SignInWithPasskey`: the finish of a sign-in with a passkey (BAR-95 plan R2, R6).

use std::sync::Arc;

use barras_kernel::Clock;

use crate::application::services::plan_or_lite::plan_or_lite;
use crate::domain::ceremony::{CeremonyId, CeremonyKind};
use crate::domain::device_name::DeviceName;
use crate::domain::errors::IdentityError;
use crate::domain::passkey::SignInAnswer;
use crate::domain::session::NewSession;
use crate::domain::sign_in::SignedIn;
use crate::ports::{
    AccessTokenIssuer, CeremonyStore, Digester, PasskeyCheck, PasskeyStore, PasskeyVerifier, Plans,
    SecretSource, SecurityEvent, SecurityEvents,
};

/// The ceremony the platform answers, its answer, and the name of the device when the app gives
/// one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignInWithPasskeyInput {
    pub ceremony_id: CeremonyId,
    pub answer: SignInAnswer,
    pub device_name: Option<DeviceName>,
}

/// Spends the ceremony whatever follows, so that an answer is checked once; it must be a
/// sign-in's. The passkey must be held by the user the answer names, and the library must accept
/// the answer against its record. Then one step stores the record the library changed, if any,
/// and starts the session; the account's consent is read as it stands, none recorded (R6). A
/// counter that did not advance is told to the security events alone (ADR-0046): the caller gets
/// `PasskeyInvalid`, as for any other answer refused.
pub struct SignInWithPasskey {
    pub secrets: Arc<dyn SecretSource>,
    pub digester: Arc<dyn Digester>,
    pub ceremonies: Arc<dyn CeremonyStore>,
    pub passkeys: Arc<dyn PasskeyStore>,
    pub verifier: Arc<dyn PasskeyVerifier>,
    pub plans: Arc<dyn Plans>,
    pub issuer: Arc<dyn AccessTokenIssuer>,
    pub events: Arc<dyn SecurityEvents>,
    pub clock: Arc<dyn Clock>,
}

impl SignInWithPasskey {
    pub async fn execute(&self, input: SignInWithPasskeyInput) -> Result<SignedIn, IdentityError> {
        // Drawn before the ceremony is spent, so that a failure to draw spends nothing.
        let refresh_token = self.secrets.refresh_token()?;
        // Read once: the session's start and the access token's are the same time.
        let now = self.clock.now();
        let ceremony = self
            .ceremonies
            .take(&input.ceremony_id)
            .await?
            .filter(|ceremony| ceremony.kind == CeremonyKind::SignIn)
            .ok_or(IdentityError::PasskeyInvalid)?;
        let answer = &input.answer;
        let passkey = self
            .passkeys
            .find(&answer.credential_id)
            .await?
            .filter(|passkey| passkey.user == answer.user_handle)
            .ok_or(IdentityError::PasskeyInvalid)?;
        let check = self
            .verifier
            .finish_sign_in(answer, &ceremony.state, &passkey.record)?;
        let changed = match check {
            PasskeyCheck::Verified(changed) => changed,
            PasskeyCheck::CounterRefused => {
                self.events.report(SecurityEvent::PasskeyCounterRefused {
                    passkey: passkey.id,
                });
                return Err(IdentityError::PasskeyInvalid);
            }
        };
        let session = NewSession {
            token: self.digester.token(&refresh_token),
            device_name: input.device_name,
        };
        let signed = self
            .passkeys
            .sign_in(&passkey, changed.as_ref(), session, now)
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
    use barras_kernel::{AppError, Entitlements, Plan, UserId};
    use time::Duration;

    use super::*;
    use crate::application::StartPasskeyRegistrationInput;
    use crate::domain::email_address::EmailAddress;
    use crate::domain::passkey::PasskeyRecord;
    use crate::domain::sign_in::ACCESS_TOKEN_LIFETIME;
    use crate::ports::PasskeyStore;
    use crate::testing::{FakeIssuer, Fakes, PEER, TakeDown, credential};

    fn address(text: &str) -> EmailAddress {
        EmailAddress::parse(text).unwrap()
    }

    /// A user signed up with an email code, who holds the passkey of `credential(7)`.
    async fn holder(fakes: &Fakes, email: &str) -> UserId {
        let user = fakes.sign_in(&address(email)).await.unwrap().user.id;
        fakes.hold_passkey(user, 7);
        user
    }

    async fn started(fakes: &Fakes) -> CeremonyId {
        fakes
            .start_passkey_sign_in()
            .execute(PEER)
            .await
            .unwrap()
            .ceremony_id
    }

    /// The platform's answer of the passkey of `credential(byte)`, for `user_handle`.
    fn input(ceremony_id: &CeremonyId, byte: u8, user_handle: UserId) -> SignInWithPasskeyInput {
        SignInWithPasskeyInput {
            ceremony_id: ceremony_id.clone(),
            answer: SignInAnswer {
                credential_id: credential(byte),
                client_data: vec![1],
                authenticator_data: vec![2],
                signature: vec![3],
                user_handle,
            },
            device_name: None,
        }
    }

    async fn code_of(fakes: &Fakes, input: SignInWithPasskeyInput) -> &'static str {
        fakes
            .sign_in_with_passkey()
            .execute(input)
            .await
            .unwrap_err()
            .code()
    }

    async fn record_of(fakes: &Fakes, byte: u8) -> String {
        let stored = fakes.database.find(&credential(byte)).await.unwrap();
        stored.unwrap().record.as_str().to_owned()
    }

    #[tokio::test]
    async fn signs_the_passkeys_user_in_with_the_consent_as_it_stands() {
        let fakes = Fakes::default();
        let ana = holder(&fakes, "ana@example.com").await;
        let accepted = fakes.consent();
        fakes.clock.advance(Duration::hours(1));
        fakes.catalog.publish("v2", fakes.clock.now());
        let ceremony_id = started(&fakes).await;

        let signed = fakes
            .sign_in_with_passkey()
            .execute(input(&ceremony_id, 7, ana))
            .await
            .unwrap();

        assert_eq!(signed.user.id, ana);
        assert!(!signed.new_user);
        assert_eq!(signed.user.consent_version, accepted);
        assert!(!signed.user.consent_current);
        assert!(FakeIssuer::issued_for(&signed.access_token, &signed.user));
        assert_eq!(
            FakeIssuer::signed_in_at(&signed.access_token),
            fakes.clock.now()
        );
        assert_eq!(
            signed.access_token.expires_at,
            fakes.clock.now() + ACCESS_TOKEN_LIFETIME
        );
        let refreshed = fakes.refresh_session().execute(signed.refresh_token).await;
        assert_eq!(refreshed.unwrap().user.id, ana);
    }

    #[tokio::test]
    async fn the_session_keeps_the_name_of_the_device_when_one_is_given() {
        let fakes = Fakes::default();
        let ana = holder(&fakes, "ana@example.com").await;
        let pixel = DeviceName::parse("Pixel 9 Pro").unwrap();
        let sign_in = fakes.sign_in_with_passkey();

        sign_in
            .execute(SignInWithPasskeyInput {
                device_name: Some(pixel.clone()),
                ..input(&started(&fakes).await, 7, ana)
            })
            .await
            .unwrap();
        sign_in
            .execute(input(&started(&fakes).await, 7, ana))
            .await
            .unwrap();

        // The first session is the sign-up's, with an email code and no name.
        assert_eq!(
            fakes.database.device_names_of(ana),
            [None, Some(pixel), None]
        );
    }

    #[tokio::test]
    async fn the_answer_is_checked_against_the_stored_record_which_changes_only_when_the_library_says()
     {
        let fakes = Fakes::default();
        let ana = holder(&fakes, "ana@example.com").await;
        let sign_in = fakes.sign_in_with_passkey();

        sign_in
            .execute(input(&started(&fakes).await, 7, ana))
            .await
            .unwrap();
        assert_eq!(
            fakes.passkeys.checked_against().unwrap().as_str(),
            "the record 7"
        );
        assert_eq!(record_of(&fakes, 7).await, "the record 7");

        fakes
            .passkeys
            .change_record_to(PasskeyRecord::new("a new record".to_owned()).unwrap());
        sign_in
            .execute(input(&started(&fakes).await, 7, ana))
            .await
            .unwrap();
        assert_eq!(record_of(&fakes, 7).await, "a new record");
    }

    #[tokio::test]
    async fn a_failed_draw_spends_no_ceremony() {
        let fakes = Fakes::default();
        let ana = holder(&fakes, "ana@example.com").await;
        let ceremony_id = started(&fakes).await;
        fakes.secrets.outage.set(true);

        let code = code_of(&fakes, input(&ceremony_id, 7, ana)).await;

        assert_eq!(code, "IDENTITY_UNAVAILABLE");
        assert!(fakes.ceremonies.holding(&ceremony_id).is_some());
        fakes.secrets.outage.set(false);
        let signed = fakes
            .sign_in_with_passkey()
            .execute(input(&ceremony_id, 7, ana))
            .await;
        assert_eq!(signed.unwrap().user.id, ana);
    }

    #[tokio::test]
    async fn a_ceremony_never_started_expired_or_a_registrations_is_invalid_and_starts_no_session()
    {
        let fakes = Fakes::default();
        let ana = holder(&fakes, "ana@example.com").await;
        let registration = fakes
            .start_passkey_registration()
            .execute(StartPasskeyRegistrationInput {
                user: ana,
                signed_in_at: Some(fakes.clock.now()),
                peer: PEER,
            })
            .await
            .unwrap()
            .ceremony_id;
        let never_started = CeremonyId::parse(&"x".repeat(43)).unwrap();
        let expired = started(&fakes).await;

        let code = code_of(&fakes, input(&registration, 7, ana)).await;

        assert_eq!(code, "PASSKEY_INVALID");
        assert_eq!(fakes.ceremonies.holding(&registration), None);
        fakes.clock.advance(Duration::minutes(5));
        for ceremony_id in [never_started, expired] {
            let code = code_of(&fakes, input(&ceremony_id, 7, ana)).await;

            assert_eq!(code, "PASSKEY_INVALID");
        }
        assert_eq!(fakes.database.sessions_of(ana), 1);
    }

    #[tokio::test]
    async fn an_unknown_passkey_another_users_handle_or_a_refused_answer_is_invalid_and_starts_no_session()
     {
        let fakes = Fakes::default();
        let ana = holder(&fakes, "ana@example.com").await;
        let bob = fakes
            .sign_in(&address("bob@example.com"))
            .await
            .unwrap()
            .user
            .id;

        let unknown = code_of(&fakes, input(&started(&fakes).await, 9, ana)).await;
        let bobs_handle = code_of(&fakes, input(&started(&fakes).await, 7, bob)).await;
        fakes.passkeys.refuse();
        let refused = code_of(&fakes, input(&started(&fakes).await, 7, ana)).await;

        assert_eq!([unknown, bobs_handle, refused], ["PASSKEY_INVALID"; 3]);
        assert_eq!(fakes.events.reported(), []);
        assert_eq!(fakes.database.sessions_of(ana), 1);
        assert_eq!(fakes.database.sessions_of(bob), 1);
    }

    #[tokio::test]
    async fn a_counter_that_did_not_advance_is_reported_once_and_answered_as_any_refusal() {
        let fakes = Fakes::default();
        let ana = holder(&fakes, "ana@example.com").await;
        let held = fakes.database.find(&credential(7)).await.unwrap().unwrap();
        fakes.passkeys.refuse_counters();

        let code = code_of(&fakes, input(&started(&fakes).await, 7, ana)).await;

        assert_eq!(code, "PASSKEY_INVALID");
        assert_eq!(
            fakes.events.reported(),
            [SecurityEvent::PasskeyCounterRefused { passkey: held.id }]
        );
        assert_eq!(fakes.database.sessions_of(ana), 1);
        assert_eq!(record_of(&fakes, 7).await, "the record 7");
    }

    #[tokio::test]
    async fn valkey_down_is_sign_in_unavailable_and_postgres_or_the_library_identity_unavailable() {
        let cases: [(TakeDown, &str); 3] = [
            (
                |fakes| fakes.ceremonies.outage.set(true),
                "SIGN_IN_UNAVAILABLE",
            ),
            (
                |fakes| fakes.database.passkey_outage.set(true),
                "IDENTITY_UNAVAILABLE",
            ),
            (
                |fakes| fakes.passkeys.outage.set(true),
                "IDENTITY_UNAVAILABLE",
            ),
        ];
        for (take_down, code) in cases {
            let fakes = Fakes::default();
            let ana = holder(&fakes, "ana@example.com").await;
            let ceremony_id = started(&fakes).await;
            take_down(&fakes);

            assert_eq!(code_of(&fakes, input(&ceremony_id, 7, ana)).await, code);
        }
    }

    #[tokio::test]
    async fn the_account_and_its_token_are_on_the_persons_plan() {
        let fakes = Fakes::default();
        let user = holder(&fakes, "ana@example.com").await;
        let ceremony_id = started(&fakes).await;
        let pro = Entitlements::new(Plan::Pro, None);
        fakes.plans.put(user, pro);

        let signed = fakes
            .sign_in_with_passkey()
            .execute(input(&ceremony_id, 7, user))
            .await
            .unwrap();

        assert_eq!(signed.user.entitlements, pro);
        assert!(FakeIssuer::issued_for(&signed.access_token, &signed.user));
        assert_eq!(fakes.plans.unread(), 0);
    }

    // What it presented is spent by then, so a refusal could sign the person out.
    #[tokio::test]
    async fn a_plan_that_cannot_be_read_goes_on_with_lite_and_is_reported() {
        let fakes = Fakes::default();
        let user = holder(&fakes, "ana@example.com").await;
        let ceremony_id = started(&fakes).await;
        fakes.plans.put(user, Entitlements::new(Plan::Pro, None));
        fakes.plans.outage.set(true);

        let signed = fakes
            .sign_in_with_passkey()
            .execute(input(&ceremony_id, 7, user))
            .await
            .unwrap();

        assert_eq!(signed.user.entitlements, Entitlements::lite());
        assert!(FakeIssuer::issued_for(&signed.access_token, &signed.user));
        assert_eq!(fakes.plans.unread(), 1);
        fakes.plans.outage.set(false);
        let refreshed = fakes.refresh_session().execute(signed.refresh_token).await;
        assert_eq!(refreshed.unwrap().user.entitlements.plan(), Plan::Pro);
    }
}
