//! `RegisterPasskey`: the finish of a passkey's registration (BAR-95 plan R2, R4; BAR-28 plan R2).

use std::sync::Arc;

use barras_kernel::Clock;
use time::OffsetDateTime;

use crate::domain::ceremony::{CeremonyId, CeremonyKind};
use crate::domain::device_name::DeviceName;
use crate::domain::errors::IdentityError;
use crate::domain::identity_email::IdentityEmail;
use crate::domain::passkey::{RegisteredPasskey, RegistrationAnswer};
use crate::domain::recent_sign_in;
use crate::domain::session::{Asker, SessionLifetimes};
use crate::ports::{CeremonyStore, IdentityMailer, PasskeyStore, PasskeyVerifier};

/// The person and the session that ask, when their access token says they signed in, the ceremony
/// they answer, their platform's answer and the name of their device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegisterPasskeyInput {
    pub asker: Asker,
    pub signed_in_at: Option<OffsetDateTime>,
    pub ceremony_id: CeremonyId,
    pub answer: RegistrationAnswer,
    pub device_name: Option<DeviceName>,
}

/// Asks for a recent sign-in before any port, then holds a place in the queue of emails: a full
/// queue spends nothing, so the same ceremony works once it has room. Then the ceremony is spent
/// whatever follows, so that an answer is checked once. The ceremony must be a registration's of
/// this user. A credential held already, by anyone, is refused before the library reads the answer
/// (R4). The store, in the step that holds the passkey, refuses a session that has ended, then the
/// limit, and then the credential again, since another registration can land meanwhile (BAR-28
/// plan R1).
///
/// Once the passkey is held, an email tells the person, so that one they did not add is noticed. A
/// refused registration leaves the place free and emails no one.
pub struct RegisterPasskey {
    pub ceremonies: Arc<dyn CeremonyStore>,
    pub passkeys: Arc<dyn PasskeyStore>,
    pub verifier: Arc<dyn PasskeyVerifier>,
    pub mailer: Arc<dyn IdentityMailer>,
    pub clock: Arc<dyn Clock>,
}

impl RegisterPasskey {
    pub async fn execute(
        &self,
        input: RegisterPasskeyInput,
    ) -> Result<RegisteredPasskey, IdentityError> {
        // Read once: the sign-in's age and the passkey's time are judged at the same time.
        let now = self.clock.now();
        recent_sign_in::check(input.signed_in_at, now)?;
        let place = self.mailer.reserve()?;
        let ceremony = self
            .ceremonies
            .take(&input.ceremony_id)
            .await?
            .filter(|ceremony| ceremony.kind == CeremonyKind::Registration(input.asker.user))
            .ok_or(IdentityError::PasskeyInvalid)?;
        if self
            .passkeys
            .find(&input.answer.credential_id)
            .await?
            .is_some()
        {
            return Err(IdentityError::PasskeyAlreadyRegistered);
        }
        let passkey = self
            .verifier
            .finish_registration(&input.answer, &ceremony.state)?;
        let registration = self
            .passkeys
            .register(
                input.asker,
                &passkey,
                input.device_name.as_ref(),
                now,
                SessionLifetimes::STANDARD,
            )
            .await?;
        place.fill(IdentityEmail::passkey_added(
            registration.email,
            registration.passkey.created_at,
        ));
        Ok(registration.passkey)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use async_trait::async_trait;
    use barras_kernel::{AppError, UserId};
    use time::Duration;

    use super::*;
    use crate::application::StartPasskeyRegistrationInput;
    use crate::domain::email_address::EmailAddress;
    use crate::domain::identity_email::{EmailKind, IdentityEmail};
    use crate::domain::passkey::{
        CredentialId, HeldPasskey, NewPasskey, PasskeyId, PasskeyRecord, Registration,
        RegistrationContext, StoredPasskey,
    };
    use crate::domain::session::NewSession;
    use crate::ports::SignedUpOrIn;
    use crate::testing::{FakeDatabase, Fakes, PEER, TakeDown, credential};

    /// The id of a registration's ceremony that `asker` started just now.
    async fn started(fakes: &Fakes, asker: Asker) -> CeremonyId {
        fakes
            .start_passkey_registration()
            .execute(StartPasskeyRegistrationInput {
                user: asker.user,
                signed_in_at: Some(fakes.clock.now()),
                peer: PEER,
            })
            .await
            .unwrap()
            .ceremony_id
    }

    fn answer(byte: u8) -> RegistrationAnswer {
        RegistrationAnswer {
            credential_id: credential(byte),
            client_data: vec![1],
            attestation_object: vec![2],
        }
    }

    /// `asker`'s finish, signed in just now, of `ceremony_id` with a passkey of `credential(byte)`
    /// on a device without a name.
    fn input(
        fakes: &Fakes,
        asker: Asker,
        ceremony_id: &CeremonyId,
        byte: u8,
    ) -> RegisterPasskeyInput {
        RegisterPasskeyInput {
            asker,
            signed_in_at: Some(fakes.clock.now()),
            ceremony_id: ceremony_id.clone(),
            answer: answer(byte),
            device_name: None,
        }
    }

    /// `asker` closes the session of `lost`, one of the same person's.
    async fn close(fakes: &Fakes, asker: Asker, lost: Asker) {
        fakes
            .close_session()
            .execute(asker, lost.session)
            .await
            .unwrap();
    }

    async fn code_of(fakes: &Fakes, input: RegisterPasskeyInput) -> &'static str {
        fakes
            .register_passkey()
            .execute(input)
            .await
            .unwrap_err()
            .code()
    }

    /// The emails about a new passkey, without those of the codes that signed people in.
    fn passkey_emails(fakes: &Fakes) -> Vec<IdentityEmail> {
        let mut emails = fakes.mailer.sent();
        emails.retain(|email| email.kind() == EmailKind::PasskeyAdded);
        emails
    }

    #[tokio::test]
    async fn stores_the_libraries_passkey_for_the_ceremonys_user_and_answers_its_id_and_time() {
        let fakes = Fakes::default();
        let ana = fakes.asker("ana@example.com").await;
        let ceremony_id = started(&fakes, ana).await;
        fakes.clock.advance(Duration::minutes(1));

        let registered = fakes
            .register_passkey()
            .execute(input(&fakes, ana, &ceremony_id, 7))
            .await
            .unwrap();

        assert_eq!(registered.created_at, fakes.clock.now());
        let stored = fakes.database.find(&credential(7)).await.unwrap().unwrap();
        assert_eq!(stored.id, registered.id);
        assert_eq!(stored.user, ana.user);
        assert_eq!(
            stored.record.as_str(),
            format!("the record of {:?}", credential(7).as_bytes())
        );
    }

    #[tokio::test]
    async fn the_passkey_keeps_the_name_of_the_device_or_none() {
        let fakes = Fakes::default();
        let ana = fakes.asker("ana@example.com").await;
        let pixel = DeviceName::parse("Pixel 9").unwrap();

        for (byte, name) in [(1, Some(pixel)), (2, None)] {
            let ceremony_id = started(&fakes, ana).await;
            let named = RegisterPasskeyInput {
                device_name: name.clone(),
                ..input(&fakes, ana, &ceremony_id, byte)
            };
            let registered = fakes.register_passkey().execute(named).await.unwrap();

            let held = fakes.list_passkeys().execute(ana.user).await.unwrap();
            let kept = held.iter().find(|passkey| passkey.id == registered.id);
            assert_eq!(kept.unwrap().device_name, name);
        }
    }

    #[tokio::test]
    async fn a_new_passkey_is_told_once_to_the_persons_address_at_the_passkeys_time() {
        let fakes = Fakes::default();
        fakes.asker("bob@example.com").await;
        let ana = fakes.asker("ana@example.com").await;
        let ceremony_id = started(&fakes, ana).await;
        fakes.clock.advance(Duration::minutes(1));

        let registered = fakes
            .register_passkey()
            .execute(input(&fakes, ana, &ceremony_id, 7))
            .await
            .unwrap();

        let address = EmailAddress::parse("ana@example.com").unwrap();
        assert_eq!(
            passkey_emails(&fakes),
            [IdentityEmail::passkey_added(address, registered.created_at)]
        );
    }

    #[tokio::test]
    async fn the_email_never_holds_the_name_of_the_device() {
        let name = "https://barras.example/entrar";
        let fakes = Fakes::default();
        let ana = fakes.asker("ana@example.com").await;
        let ceremony_id = started(&fakes, ana).await;
        let named = RegisterPasskeyInput {
            device_name: Some(DeviceName::parse(name).unwrap()),
            ..input(&fakes, ana, &ceremony_id, 7)
        };

        fakes.register_passkey().execute(named).await.unwrap();

        let [email] = &passkey_emails(&fakes)[..] else {
            panic!("one email about the passkey");
        };
        for written in [email.subject(), email.text()] {
            assert!(!written.contains(name), "{written}");
            assert!(!written.contains("://"), "{written}");
        }
    }

    #[tokio::test]
    async fn a_full_queue_of_emails_spends_nothing_and_the_same_ceremony_then_works() {
        let fakes = Fakes::default();
        let ana = fakes.asker("ana@example.com").await;
        let ceremony_id = started(&fakes, ana).await;

        fakes.mailer.outage.set(true);
        let code = code_of(&fakes, input(&fakes, ana, &ceremony_id, 7)).await;
        assert_eq!(code, "SIGN_IN_UNAVAILABLE");
        assert!(fakes.database.find(&credential(7)).await.unwrap().is_none());

        fakes.mailer.outage.set(false);
        let finished = fakes
            .register_passkey()
            .execute(input(&fakes, ana, &ceremony_id, 7))
            .await;
        assert!(finished.is_ok());
        assert_eq!(passkey_emails(&fakes).len(), 1);
    }

    #[tokio::test]
    async fn a_ceremony_never_started_or_expired_is_invalid() {
        let fakes = Fakes::default();
        let ana = fakes.asker("ana@example.com").await;
        let never_started = CeremonyId::parse(&"x".repeat(43)).unwrap();
        let expired = started(&fakes, ana).await;
        fakes.clock.advance(Duration::minutes(5));

        for ceremony_id in [never_started, expired] {
            let input = RegisterPasskeyInput {
                signed_in_at: Some(fakes.clock.now()),
                ..input(&fakes, ana, &ceremony_id, 7)
            };

            assert_eq!(code_of(&fakes, input).await, "PASSKEY_INVALID");
        }
        assert!(fakes.database.find(&credential(7)).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn a_sign_ins_ceremony_is_invalid() {
        let fakes = Fakes::default();
        let ana = fakes.asker("ana@example.com").await;
        let sign_in = fakes
            .start_passkey_sign_in()
            .execute(PEER)
            .await
            .unwrap()
            .ceremony_id;

        let code = code_of(&fakes, input(&fakes, ana, &sign_in, 7)).await;

        assert_eq!(code, "PASSKEY_INVALID");
        assert!(fakes.database.find(&credential(7)).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn another_users_ceremony_is_invalid_and_spent() {
        let fakes = Fakes::default();
        let ana = fakes.asker("ana@example.com").await;
        let bob = fakes.asker("bob@example.com").await;
        let bobs = started(&fakes, bob).await;

        let code = code_of(&fakes, input(&fakes, ana, &bobs, 7)).await;

        assert_eq!(code, "PASSKEY_INVALID");
        assert!(fakes.database.find(&credential(7)).await.unwrap().is_none());
        let code = code_of(&fakes, input(&fakes, bob, &bobs, 7)).await;
        assert_eq!(code, "PASSKEY_INVALID");
    }

    #[tokio::test]
    async fn an_answer_the_library_refuses_is_invalid() {
        let fakes = Fakes::default();
        let ana = fakes.asker("ana@example.com").await;
        let ceremony_id = started(&fakes, ana).await;
        fakes.passkeys.refuse();

        let code = code_of(&fakes, input(&fakes, ana, &ceremony_id, 7)).await;

        assert_eq!(code, "PASSKEY_INVALID");
        assert!(fakes.database.find(&credential(7)).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn a_ceremony_is_spent_by_its_first_finish_whatever_it_answered() {
        let fakes = Fakes::default();
        let ana = fakes.asker("ana@example.com").await;
        let failed = started(&fakes, ana).await;
        let succeeded = started(&fakes, ana).await;
        fakes.passkeys.outage.set(true);
        assert_eq!(
            code_of(&fakes, input(&fakes, ana, &failed, 7)).await,
            "IDENTITY_UNAVAILABLE"
        );
        fakes.passkeys.outage.set(false);
        let register = fakes.register_passkey();
        register
            .execute(input(&fakes, ana, &succeeded, 8))
            .await
            .unwrap();

        for (ceremony_id, byte) in [(failed, 7), (succeeded, 9)] {
            let code = code_of(&fakes, input(&fakes, ana, &ceremony_id, byte)).await;

            assert_eq!(code, "PASSKEY_INVALID");
        }
    }

    #[tokio::test]
    async fn a_credential_registered_already_to_anyone_is_refused_before_the_library_reads_it() {
        let fakes = Fakes::default();
        let ana = fakes.asker("ana@example.com").await;
        let bob = fakes.asker("bob@example.com").await;
        fakes.hold_passkey(ana.user, 1);
        fakes.hold_passkey(bob.user, 2);
        // The library refuses every answer, so that reading this one would answer its own code.
        fakes.passkeys.refuse();

        for byte in [1, 2] {
            let ceremony_id = started(&fakes, ana).await;

            let code = code_of(&fakes, input(&fakes, ana, &ceremony_id, byte)).await;

            assert_eq!(code, "PASSKEY_ALREADY_REGISTERED");
        }
    }

    #[tokio::test]
    async fn two_registrations_that_end_at_once_past_the_limit_refuse_the_second() {
        let fakes = Fakes::default();
        let ana = fakes.asker("ana@example.com").await;
        for byte in 1..=4 {
            fakes.hold_passkey(ana.user, byte);
        }
        let first = started(&fakes, ana).await;
        let second = started(&fakes, ana).await;
        let register = fakes.register_passkey();
        register
            .execute(input(&fakes, ana, &first, 5))
            .await
            .unwrap();

        let code = code_of(&fakes, input(&fakes, ana, &second, 6)).await;

        assert_eq!(code, "PASSKEY_LIMIT_REACHED");
        assert!(fakes.database.find(&credential(6)).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn a_session_closed_between_the_options_and_the_end_registers_no_passkey() {
        let fakes = Fakes::default();
        let lost = fakes.asker("ana@example.com").await;
        let ceremony_id = started(&fakes, lost).await;
        let ana = fakes.asker("ana@example.com").await;
        close(&fakes, ana, lost).await;

        let code = code_of(&fakes, input(&fakes, lost, &ceremony_id, 7)).await;

        assert_eq!(code, "SESSION_ENDED");
        assert!(fakes.database.find(&credential(7)).await.unwrap().is_none());
        assert!(passkey_emails(&fakes).is_empty());
        // The ceremony is spent, for a live session of the same person too.
        let code = code_of(&fakes, input(&fakes, ana, &ceremony_id, 7)).await;
        assert_eq!(code, "PASSKEY_INVALID");
    }

    #[tokio::test]
    async fn the_sign_in_is_judged_first_then_the_session_and_then_the_limit() {
        let fakes = Fakes::default();
        let lost = fakes.asker("ana@example.com").await;
        let ana = fakes.asker("ana@example.com").await;
        let mut ceremonies = Vec::new();
        for _ in 0..3 {
            ceremonies.push(started(&fakes, ana).await);
        }
        for byte in 1..=5 {
            fakes.hold_passkey(ana.user, byte);
        }
        close(&fakes, ana, lost).await;
        let stale = fakes.clock.now() - Duration::minutes(11);
        let end = |asker, ceremony: usize| input(&fakes, asker, &ceremonies[ceremony], 6);

        let too_old = RegisterPasskeyInput {
            signed_in_at: Some(stale),
            ..end(lost, 0)
        };
        assert_eq!(code_of(&fakes, too_old).await, "RECENT_SIGN_IN_REQUIRED");
        assert_eq!(code_of(&fakes, end(lost, 1)).await, "SESSION_ENDED");
        assert_eq!(code_of(&fakes, end(ana, 2)).await, "PASSKEY_LIMIT_REACHED");
        assert!(passkey_emails(&fakes).is_empty());
    }

    /// The store as two registrations of one credential meet it: the other lands between this
    /// one's read and its write, so the read finds nothing and the write finds it.
    struct RacedStore(Arc<FakeDatabase>);

    #[async_trait]
    impl PasskeyStore for RacedStore {
        async fn registration_context(
            &self,
            user: UserId,
        ) -> Result<RegistrationContext, IdentityError> {
            self.0.registration_context(user).await
        }

        async fn find(&self, _: &CredentialId) -> Result<Option<StoredPasskey>, IdentityError> {
            Ok(None)
        }

        async fn held(&self, user: UserId) -> Result<Vec<HeldPasskey>, IdentityError> {
            self.0.held(user).await
        }

        async fn register(
            &self,
            asker: Asker,
            passkey: &NewPasskey,
            device_name: Option<&DeviceName>,
            at: OffsetDateTime,
            lifetimes: SessionLifetimes,
        ) -> Result<Registration, IdentityError> {
            self.0
                .register(asker, passkey, device_name, at, lifetimes)
                .await
        }

        async fn remove(
            &self,
            asker: Asker,
            passkey: PasskeyId,
            at: OffsetDateTime,
            lifetimes: SessionLifetimes,
        ) -> Result<(), IdentityError> {
            self.0.remove(asker, passkey, at, lifetimes).await
        }

        async fn sign_in(
            &self,
            passkey: &StoredPasskey,
            changed: Option<&PasskeyRecord>,
            session: NewSession,
            at: OffsetDateTime,
        ) -> Result<SignedUpOrIn, IdentityError> {
            self.0.sign_in(passkey, changed, session, at).await
        }
    }

    #[tokio::test]
    async fn a_credential_another_registration_stored_meanwhile_is_registered_already() {
        let fakes = Fakes::default();
        let ana = fakes.asker("ana@example.com").await;
        let bob = fakes.asker("bob@example.com").await;
        let ceremony_id = started(&fakes, ana).await;
        fakes.hold_passkey(bob.user, 7);
        let raced = RegisterPasskey {
            passkeys: Arc::new(RacedStore(fakes.database.clone())),
            ..fakes.register_passkey()
        };

        let error = raced
            .execute(input(&fakes, ana, &ceremony_id, 7))
            .await
            .unwrap_err();

        assert_eq!(error.code(), "PASSKEY_ALREADY_REGISTERED");
        let stored = fakes.database.find(&credential(7)).await.unwrap().unwrap();
        assert_eq!(stored.user, bob.user);
        assert!(passkey_emails(&fakes).is_empty());
    }

    #[tokio::test]
    async fn a_store_that_goes_down_before_the_write_is_unavailable_and_tells_no_one() {
        let fakes = Fakes::default();
        let ana = fakes.asker("ana@example.com").await;
        let ceremony_id = started(&fakes, ana).await;
        fakes.database.passkey_outage.set(true);
        // Its read never meets the outage, so the write is the first to.
        let down = RegisterPasskey {
            passkeys: Arc::new(RacedStore(fakes.database.clone())),
            ..fakes.register_passkey()
        };

        let error = down
            .execute(input(&fakes, ana, &ceremony_id, 7))
            .await
            .unwrap_err();

        assert_eq!(error.code(), "IDENTITY_UNAVAILABLE");
        assert!(passkey_emails(&fakes).is_empty());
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
            let ana = fakes.asker("ana@example.com").await;
            let ceremony_id = started(&fakes, ana).await;
            take_down(&fakes);

            assert_eq!(
                code_of(&fakes, input(&fakes, ana, &ceremony_id, 7)).await,
                code
            );
            assert!(passkey_emails(&fakes).is_empty());
        }
    }

    #[tokio::test]
    async fn a_sign_in_older_than_ten_minutes_calls_no_port() {
        let fakes = Fakes::default();
        let ana = fakes.asker("ana@example.com").await;
        let ceremony_id = started(&fakes, ana).await;
        let stale = Some(fakes.clock.now() - Duration::minutes(10) - Duration::seconds(1));
        fakes.take_every_port_down();

        for signed_in_at in [stale, None] {
            let input = RegisterPasskeyInput {
                signed_in_at,
                ..input(&fakes, ana, &ceremony_id, 7)
            };

            assert_eq!(code_of(&fakes, input).await, "RECENT_SIGN_IN_REQUIRED");
            assert!(fakes.ceremonies.holding(&ceremony_id).is_some());
        }
    }

    #[tokio::test]
    async fn a_sign_in_ten_minutes_old_is_recent_still() {
        let fakes = Fakes::default();
        let ana = fakes.asker("ana@example.com").await;
        let ceremony_id = started(&fakes, ana).await;
        let input = RegisterPasskeyInput {
            signed_in_at: Some(fakes.clock.now() - Duration::minutes(10)),
            ..input(&fakes, ana, &ceremony_id, 7)
        };

        assert!(fakes.register_passkey().execute(input).await.is_ok());
    }
}
