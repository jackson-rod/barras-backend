//! `ListPasskeys`: the passkeys a person holds (BAR-97 spec §3.5).

use std::sync::Arc;

use barras_kernel::UserId;

use crate::domain::errors::IdentityError;
use crate::domain::passkey::HeldPasskey;
use crate::ports::PasskeyStore;

/// Lists the person's passkeys, the oldest first. It checks no session: one that has ended since
/// its access token was issued still reads the list, as it does the sessions' (ADR-0047).
pub struct ListPasskeys {
    pub passkeys: Arc<dyn PasskeyStore>,
}

impl ListPasskeys {
    pub async fn execute(&self, user: UserId) -> Result<Vec<HeldPasskey>, IdentityError> {
        self.passkeys.held(user).await
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::{AppError, Clock};
    use time::Duration;

    use super::*;
    use crate::domain::digests::TokenHash;
    use crate::domain::passkey::PasskeyId;
    use crate::testing::{Fakes, credential, unnamed};

    async fn list(fakes: &Fakes, user: UserId) -> Vec<HeldPasskey> {
        fakes.list_passkeys().execute(user).await.unwrap()
    }

    #[tokio::test]
    async fn lists_the_person_s_passkeys_the_oldest_first_then_by_id() {
        let fakes = Fakes::default();
        let ana = fakes.asker("ana@example.com").await.user;
        let eva = fakes.asker("eva@example.com").await.user;
        let oldest = fakes.hold_passkey(ana, 1);
        fakes.clock.advance(Duration::MINUTE);
        fakes.hold_passkey(eva, 2);
        let mut together = [
            fakes.hold_passkey(ana, 3),
            fakes.hold_passkey(ana, 4),
            fakes.hold_passkey(ana, 5),
        ];
        together.sort();

        let listed: Vec<PasskeyId> = list(&fakes, ana).await.iter().map(|held| held.id).collect();

        assert_eq!(listed, [&[oldest], &together[..]].concat());
    }

    #[tokio::test]
    async fn a_passkey_has_no_last_use_until_it_signs_its_person_in() {
        let fakes = Fakes::default();
        let ana = fakes.asker("ana@example.com").await.user;
        fakes.hold_passkey(ana, 1);
        let created_at = fakes.clock.now();
        let stored = fakes.database.find(&credential(1)).await.unwrap().unwrap();
        let never_used = HeldPasskey {
            id: stored.id,
            device_name: None,
            created_at,
            last_used_at: None,
        };
        let before = list(&fakes, ana).await;

        fakes.clock.advance(Duration::HOUR);
        let now = fakes.clock.now();
        let session = unnamed(TokenHash::from_bytes([1; 32]));
        fakes
            .database
            .sign_in(&stored, None, session, now)
            .await
            .unwrap();

        let used = HeldPasskey {
            last_used_at: Some(now),
            ..never_used.clone()
        };
        assert_eq!(before, [never_used]);
        assert_eq!(list(&fakes, ana).await, [used]);
    }

    #[tokio::test]
    async fn a_person_without_passkeys_has_an_empty_list() {
        let fakes = Fakes::default();
        let ana = fakes.asker("ana@example.com").await;

        assert_eq!(list(&fakes, ana.user).await, []);
    }

    #[tokio::test]
    async fn a_store_that_is_down_is_unavailable() {
        let fakes = Fakes::default();
        let ana = fakes.asker("ana@example.com").await;
        fakes.database.passkey_outage.set(true);

        let refused = fakes.list_passkeys().execute(ana.user).await;

        assert_eq!(refused.unwrap_err().code(), "IDENTITY_UNAVAILABLE");
    }
}
