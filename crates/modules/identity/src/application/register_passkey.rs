//! `RegisterPasskey`: the finish of a passkey's registration (BAR-95 plan R2, R4).

use std::sync::Arc;

use barras_kernel::{Clock, UserId};
use time::OffsetDateTime;

use crate::domain::ceremony::{CeremonyId, CeremonyKind};
use crate::domain::errors::IdentityError;
use crate::domain::passkey::{RegisteredPasskey, RegistrationAnswer};
use crate::domain::recent_sign_in;
use crate::ports::{CeremonyStore, PasskeyStore, PasskeyVerifier};

/// The signed-in user, when their access token says they signed in, the ceremony they answer and
/// their platform's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegisterPasskeyInput {
    pub user: UserId,
    pub signed_in_at: Option<OffsetDateTime>,
    pub ceremony_id: CeremonyId,
    pub answer: RegistrationAnswer,
}

/// Asks for a recent sign-in before any port, then spends the ceremony whatever follows, so that
/// an answer is checked once. The ceremony must be a registration's of this user. A credential
/// held already, by anyone, is refused before the library reads the answer (R4); the store
/// refuses it again, and the limit, in the step that holds the passkey, since another
/// registration can land meanwhile.
pub struct RegisterPasskey {
    pub ceremonies: Arc<dyn CeremonyStore>,
    pub passkeys: Arc<dyn PasskeyStore>,
    pub verifier: Arc<dyn PasskeyVerifier>,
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
        let ceremony = self
            .ceremonies
            .take(&input.ceremony_id)
            .await?
            .filter(|ceremony| ceremony.kind == CeremonyKind::Registration(input.user))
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
        self.passkeys.register(input.user, &passkey, now).await
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use async_trait::async_trait;
    use barras_kernel::AppError;
    use time::Duration;

    use super::*;
    use crate::application::StartPasskeyRegistrationInput;
    use crate::domain::email_address::EmailAddress;
    use crate::domain::passkey::{
        CredentialId, NewPasskey, PasskeyRecord, RegistrationContext, StoredPasskey,
    };
    use crate::domain::session::NewSession;
    use crate::ports::SignedUpOrIn;
    use crate::testing::{FakeDatabase, Fakes, PEER, TakeDown, credential};

    fn address(text: &str) -> EmailAddress {
        EmailAddress::parse(text).unwrap()
    }

    /// A user signed in with an email code just now.
    async fn user(fakes: &Fakes, email: &str) -> UserId {
        fakes.sign_in(&address(email)).await.unwrap().user.id
    }

    /// The id of a registration's ceremony that `user` started just now.
    async fn started(fakes: &Fakes, user: UserId) -> CeremonyId {
        fakes
            .start_passkey_registration()
            .execute(StartPasskeyRegistrationInput {
                user,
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

    /// `user`'s finish, signed in just now, of `ceremony_id` with a passkey of `credential(byte)`.
    fn input(
        fakes: &Fakes,
        user: UserId,
        ceremony_id: &CeremonyId,
        byte: u8,
    ) -> RegisterPasskeyInput {
        RegisterPasskeyInput {
            user,
            signed_in_at: Some(fakes.clock.now()),
            ceremony_id: ceremony_id.clone(),
            answer: answer(byte),
        }
    }

    async fn code_of(fakes: &Fakes, input: RegisterPasskeyInput) -> &'static str {
        fakes
            .register_passkey()
            .execute(input)
            .await
            .unwrap_err()
            .code()
    }

    #[tokio::test]
    async fn stores_the_libraries_passkey_for_the_ceremonys_user_and_answers_its_id_and_time() {
        let fakes = Fakes::default();
        let ana = user(&fakes, "ana@example.com").await;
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
        assert_eq!(stored.user, ana);
        assert_eq!(
            stored.record.as_str(),
            format!("the record of {:?}", credential(7).as_bytes())
        );
    }

    #[tokio::test]
    async fn a_ceremony_never_started_or_expired_is_invalid() {
        let fakes = Fakes::default();
        let ana = user(&fakes, "ana@example.com").await;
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
        let ana = user(&fakes, "ana@example.com").await;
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
        let ana = user(&fakes, "ana@example.com").await;
        let bob = user(&fakes, "bob@example.com").await;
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
        let ana = user(&fakes, "ana@example.com").await;
        let ceremony_id = started(&fakes, ana).await;
        fakes.passkeys.refuse();

        let code = code_of(&fakes, input(&fakes, ana, &ceremony_id, 7)).await;

        assert_eq!(code, "PASSKEY_INVALID");
        assert!(fakes.database.find(&credential(7)).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn a_ceremony_is_spent_by_its_first_finish_whatever_it_answered() {
        let fakes = Fakes::default();
        let ana = user(&fakes, "ana@example.com").await;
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
        let ana = user(&fakes, "ana@example.com").await;
        let bob = user(&fakes, "bob@example.com").await;
        fakes.hold_passkey(ana, 1).await;
        fakes.hold_passkey(bob, 2).await;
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
        let ana = user(&fakes, "ana@example.com").await;
        for byte in 1..=4 {
            fakes.hold_passkey(ana, byte).await;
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

        async fn register(
            &self,
            user: UserId,
            passkey: &NewPasskey,
            at: OffsetDateTime,
        ) -> Result<RegisteredPasskey, IdentityError> {
            self.0.register(user, passkey, at).await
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
        let ana = user(&fakes, "ana@example.com").await;
        let bob = user(&fakes, "bob@example.com").await;
        let ceremony_id = started(&fakes, ana).await;
        fakes.hold_passkey(bob, 7).await;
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
        assert_eq!(stored.user, bob);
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
            let ana = user(&fakes, "ana@example.com").await;
            let ceremony_id = started(&fakes, ana).await;
            take_down(&fakes);

            assert_eq!(
                code_of(&fakes, input(&fakes, ana, &ceremony_id, 7)).await,
                code
            );
        }
    }

    #[tokio::test]
    async fn a_sign_in_older_than_ten_minutes_calls_no_port() {
        let fakes = Fakes::default();
        let ana = user(&fakes, "ana@example.com").await;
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
        let ana = user(&fakes, "ana@example.com").await;
        let ceremony_id = started(&fakes, ana).await;
        let input = RegisterPasskeyInput {
            signed_in_at: Some(fakes.clock.now() - Duration::minutes(10)),
            ..input(&fakes, ana, &ceremony_id, 7)
        };

        assert!(fakes.register_passkey().execute(input).await.is_ok());
    }
}
