//! `StartPasskeyRegistration`: the options of a new passkey for a signed-in user (BAR-95 plan Q1,
//! Q2, R1).

use std::net::IpAddr;
use std::sync::Arc;

use barras_kernel::{Clock, UserId};
use time::OffsetDateTime;

use crate::domain::ceremony::{CEREMONY_LIFETIME, Ceremony, CeremonyKind};
use crate::domain::errors::IdentityError;
use crate::domain::passkey::{CeremonyStarted, check_limit};
use crate::domain::recent_sign_in;
use crate::ports::{CeremonyStore, PasskeyStore, PasskeyVerifier, SecretSource, SignInLimits};

/// The signed-in user, when their access token says they signed in, and the client they ask from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartPasskeyRegistrationInput {
    pub user: UserId,
    pub signed_in_at: Option<OffsetDateTime>,
    pub peer: IpAddr,
}

/// Asks for a recent sign-in before anything else, so that a stolen access token alone adds no
/// passkey. Then reads what the user holds, so that a user at the limit starts no ceremony and
/// the library excludes the passkeys the device has already, and keeps the ceremony, bound to the
/// user, for `CEREMONY_LIFETIME`.
pub struct StartPasskeyRegistration {
    pub limits: Arc<dyn SignInLimits>,
    pub passkeys: Arc<dyn PasskeyStore>,
    pub secrets: Arc<dyn SecretSource>,
    pub verifier: Arc<dyn PasskeyVerifier>,
    pub ceremonies: Arc<dyn CeremonyStore>,
    pub clock: Arc<dyn Clock>,
}

impl StartPasskeyRegistration {
    pub async fn execute(
        &self,
        input: StartPasskeyRegistrationInput,
    ) -> Result<CeremonyStarted, IdentityError> {
        recent_sign_in::check(input.signed_in_at, self.clock.now())?;
        self.limits.sign_in(input.peer).await?;
        let context = self.passkeys.registration_context(input.user).await?;
        check_limit(context.credentials.len())?;
        let ceremony_id = self.secrets.ceremony()?;
        let (options, state) =
            self.verifier
                .start_registration(input.user, &context.email, &context.credentials)?;
        let ceremony = Ceremony {
            kind: CeremonyKind::Registration(input.user),
            state,
        };
        self.ceremonies
            .store(&ceremony_id, &ceremony, CEREMONY_LIFETIME)
            .await?;
        Ok(CeremonyStarted {
            ceremony_id,
            options,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration as Wait;

    use barras_kernel::AppError;
    use time::Duration;

    use super::*;
    use crate::domain::email_address::EmailAddress;
    use crate::testing::{Fakes, Limit, PEER, TakeDown, credential};

    fn address(text: &str) -> EmailAddress {
        EmailAddress::parse(text).unwrap()
    }

    /// A user signed in with an email code just now.
    async fn user(fakes: &Fakes, email: &str) -> UserId {
        fakes.sign_in(&address(email)).await.unwrap().user.id
    }

    fn input(fakes: &Fakes, user: UserId) -> StartPasskeyRegistrationInput {
        StartPasskeyRegistrationInput {
            user,
            signed_in_at: Some(fakes.clock.now()),
            peer: PEER,
        }
    }

    async fn start(
        fakes: &Fakes,
        input: StartPasskeyRegistrationInput,
    ) -> Result<CeremonyStarted, IdentityError> {
        fakes.start_passkey_registration().execute(input).await
    }

    #[tokio::test]
    async fn keeps_a_ceremony_of_the_user_under_the_id_it_answers_for_five_minutes() {
        let fakes = Fakes::default();
        let ana = user(&fakes, "ana@example.com").await;
        // Ten minutes old is recent still.
        let signed_in_ten_minutes_ago = StartPasskeyRegistrationInput {
            signed_in_at: Some(fakes.clock.now() - Duration::minutes(10)),
            ..input(&fakes, ana)
        };

        let started = start(&fakes, signed_in_ten_minutes_ago).await.unwrap();

        assert_eq!(started.options.as_str(), r#"{"ceremony":"registration"}"#);
        let held = fakes.ceremonies.holding(&started.ceremony_id).unwrap();
        assert_eq!(held.kind, CeremonyKind::Registration(ana));
        assert_eq!(held.state.as_str(), "registration state");
        fakes
            .clock
            .advance(Duration::minutes(5) - Duration::seconds(1));
        assert!(fakes.ceremonies.holding(&started.ceremony_id).is_some());
        fakes.clock.advance(Duration::seconds(1));
        assert!(fakes.ceremonies.holding(&started.ceremony_id).is_none());
    }

    #[tokio::test]
    async fn the_library_names_the_user_by_their_email_and_excludes_their_passkeys_alone() {
        let fakes = Fakes::default();
        let ana = user(&fakes, "ana@example.com").await;
        let bob = user(&fakes, "bob@example.com").await;
        fakes.hold_passkey(ana, 1).await;
        fakes.hold_passkey(ana, 2).await;
        fakes.hold_passkey(bob, 3).await;

        start(&fakes, input(&fakes, ana)).await.unwrap();

        let (user, email, mut excluded) = fakes.passkeys.registration_started_for().unwrap();
        excluded.sort_by(|a, b| a.as_bytes().cmp(b.as_bytes()));
        assert_eq!(user, ana);
        assert_eq!(email, address("ana@example.com"));
        assert_eq!(excluded, [credential(1), credential(2)]);
    }

    #[tokio::test]
    async fn a_user_with_four_passkeys_gets_options_and_one_with_five_reaches_the_limit() {
        let fakes = Fakes::default();
        let ana = user(&fakes, "ana@example.com").await;
        for byte in 1..=4 {
            fakes.hold_passkey(ana, byte).await;
        }
        assert!(start(&fakes, input(&fakes, ana)).await.is_ok());
        fakes.hold_passkey(ana, 5).await;
        let held_before = fakes.ceremonies.held();

        let error = start(&fakes, input(&fakes, ana)).await.unwrap_err();

        assert_eq!(error.code(), "PASSKEY_LIMIT_REACHED");
        assert_eq!(fakes.ceremonies.held(), held_before);
    }

    #[tokio::test]
    async fn a_limit_on_the_client_refuses_before_anything_is_read_drawn_or_stored() {
        let fakes = Fakes::default();
        let ana = user(&fakes, "ana@example.com").await;
        fakes
            .limits
            .refuse(Limit::SignInsFrom(PEER), Wait::from_secs(30));
        // Down too, so that a read or a draw before the limit would answer its own code.
        fakes.database.passkey_outage.set(true);
        fakes.secrets.outage.set(true);

        let error = start(&fakes, input(&fakes, ana)).await.unwrap_err();

        assert_eq!(error.code(), "RATE_LIMITED");
        assert_eq!(error.retry_after(), Some(Wait::from_secs(30)));
        assert_eq!(fakes.ceremonies.held(), 0);
    }

    #[tokio::test]
    async fn postgres_a_draw_or_the_library_failing_is_identity_unavailable_and_valkey_down_sign_in_unavailable()
     {
        let cases: [(TakeDown, &str); 5] = [
            (
                |fakes| fakes.database.passkey_outage.set(true),
                "IDENTITY_UNAVAILABLE",
            ),
            (
                |fakes| fakes.secrets.outage.set(true),
                "IDENTITY_UNAVAILABLE",
            ),
            (
                |fakes| fakes.passkeys.outage.set(true),
                "IDENTITY_UNAVAILABLE",
            ),
            (|fakes| fakes.limits.outage.set(true), "SIGN_IN_UNAVAILABLE"),
            (
                |fakes| fakes.ceremonies.outage.set(true),
                "SIGN_IN_UNAVAILABLE",
            ),
        ];
        for (take_down, code) in cases {
            let fakes = Fakes::default();
            let ana = user(&fakes, "ana@example.com").await;
            take_down(&fakes);

            let error = start(&fakes, input(&fakes, ana)).await.unwrap_err();

            assert_eq!(error.code(), code);
            assert_eq!(fakes.ceremonies.held(), 0);
        }
    }

    #[tokio::test]
    async fn a_sign_in_older_than_ten_minutes_calls_no_port() {
        let fakes = Fakes::default();
        let ana = user(&fakes, "ana@example.com").await;
        let stale = Some(fakes.clock.now() - Duration::minutes(10) - Duration::seconds(1));
        // Every port refuses or is down, so that any call would answer its own code.
        fakes
            .limits
            .refuse(Limit::SignInsFrom(PEER), Wait::from_secs(30));
        fakes.take_every_port_down();

        for signed_in_at in [stale, None] {
            let input = StartPasskeyRegistrationInput {
                signed_in_at,
                ..input(&fakes, ana)
            };

            let error = start(&fakes, input).await.unwrap_err();

            assert_eq!(error.code(), "RECENT_SIGN_IN_REQUIRED");
            assert_eq!(fakes.ceremonies.held(), 0);
        }
    }
}
