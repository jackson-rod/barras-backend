//! `StartPasskeySignIn`: the options of a sign-in with a passkey (BAR-95 plan R1, R2).

use std::net::IpAddr;
use std::sync::Arc;

use crate::domain::ceremony::{CEREMONY_LIFETIME, Ceremony, CeremonyKind};
use crate::domain::errors::IdentityError;
use crate::domain::passkey::CeremonyStarted;
use crate::ports::{CeremonyStore, PasskeyVerifier, SecretSource, SignInLimits};

/// Draws a ceremony id, asks the library for options that name no user, since a sign-in finds its
/// user by the passkey that answers, and keeps the ceremony for `CEREMONY_LIFETIME`, so that its
/// answer is checked once, and only within that time.
pub struct StartPasskeySignIn {
    pub limits: Arc<dyn SignInLimits>,
    pub secrets: Arc<dyn SecretSource>,
    pub verifier: Arc<dyn PasskeyVerifier>,
    pub ceremonies: Arc<dyn CeremonyStore>,
}

impl StartPasskeySignIn {
    pub async fn execute(&self, peer: IpAddr) -> Result<CeremonyStarted, IdentityError> {
        self.limits.sign_in(peer).await?;
        let ceremony_id = self.secrets.ceremony()?;
        let (options, state) = self.verifier.start_sign_in()?;
        let ceremony = Ceremony {
            kind: CeremonyKind::SignIn,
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

    use crate::domain::ceremony::CeremonyKind;
    use crate::testing::{Fakes, Limit, PEER};

    #[tokio::test]
    async fn keeps_a_sign_in_ceremony_under_the_id_it_answers_for_five_minutes() {
        let fakes = Fakes::default();

        let started = fakes.start_passkey_sign_in().execute(PEER).await.unwrap();

        assert_eq!(started.options.as_str(), r#"{"ceremony":"sign-in"}"#);
        let held = fakes.ceremonies.holding(&started.ceremony_id).unwrap();
        assert_eq!(held.kind, CeremonyKind::SignIn);
        assert_eq!(held.state.as_str(), "sign-in state");
        fakes
            .clock
            .advance(Duration::minutes(5) - Duration::seconds(1));
        assert!(fakes.ceremonies.holding(&started.ceremony_id).is_some());
        fakes.clock.advance(Duration::seconds(1));
        assert!(fakes.ceremonies.holding(&started.ceremony_id).is_none());
    }

    #[tokio::test]
    async fn a_limit_on_the_client_refuses_before_anything_is_drawn_or_stored() {
        let fakes = Fakes::default();
        fakes
            .limits
            .refuse(Limit::SignInsFrom(PEER), Wait::from_secs(30));
        // Down too, so that a draw before the limit would answer its own code.
        fakes.secrets.outage.set(true);

        let error = fakes
            .start_passkey_sign_in()
            .execute(PEER)
            .await
            .unwrap_err();

        assert_eq!(error.code(), "RATE_LIMITED");
        assert_eq!(error.retry_after(), Some(Wait::from_secs(30)));
        assert_eq!(fakes.ceremonies.held(), 0);
    }

    #[tokio::test]
    async fn a_failed_draw_or_library_is_identity_unavailable_and_valkey_down_sign_in_unavailable()
    {
        let draw_fails = Fakes::default();
        draw_fails.secrets.outage.set(true);
        let library_fails = Fakes::default();
        library_fails.passkeys.outage.set(true);
        let limits_down = Fakes::default();
        limits_down.limits.outage.set(true);
        let ceremonies_down = Fakes::default();
        ceremonies_down.ceremonies.outage.set(true);

        for (fakes, code) in [
            (draw_fails, "IDENTITY_UNAVAILABLE"),
            (library_fails, "IDENTITY_UNAVAILABLE"),
            (limits_down, "SIGN_IN_UNAVAILABLE"),
            (ceremonies_down, "SIGN_IN_UNAVAILABLE"),
        ] {
            let error = fakes
                .start_passkey_sign_in()
                .execute(PEER)
                .await
                .unwrap_err();

            assert_eq!(error.code(), code);
            assert_eq!(fakes.ceremonies.held(), 0);
        }
    }
}
