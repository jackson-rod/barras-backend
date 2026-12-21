//! `PruneDeviceTokens`: deletes the push tokens of the sessions no longer live (BAR-97 spec
//! §3.15; BAR-31 plan S3).

use std::sync::Arc;

use barras_kernel::Clock;

use crate::domain::errors::SettingsError;
use crate::ports::DeviceTokenStore;

/// Deletes the tokens of the sessions no longer live at the clock's time, and answers how many.
pub struct PruneDeviceTokens {
    pub tokens: Arc<dyn DeviceTokenStore>,
    pub clock: Arc<dyn Clock>,
}

impl PruneDeviceTokens {
    pub async fn execute(&self) -> Result<u64, SettingsError> {
        self.tokens.prune(self.clock.now()).await
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::{SessionId, UserId};

    use super::*;

    use crate::application::tests::assert_unavailable;
    use crate::domain::push_token::PushToken;
    use crate::testing::Fakes;

    #[tokio::test]
    async fn deletes_the_tokens_of_the_sessions_ended_and_answers_how_many() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let sessions = [SessionId::generate(), SessionId::generate()];
        for (n, session) in (1..).zip(sessions) {
            let token = PushToken::new(&format!("ExponentPushToken[token-{n}]")).unwrap();
            let now = fakes.clock.now();
            fakes
                .device_tokens
                .keep(user, session, &token, now)
                .await
                .unwrap();
        }
        fakes.device_tokens.end(sessions[0]);

        let pruned = fakes.prune_device_tokens().execute().await.unwrap();

        assert_eq!(pruned, 1);
        assert_eq!(fakes.device_tokens.kept(sessions[0]), None);
        assert!(fakes.device_tokens.kept(sessions[1]).is_some());
    }

    #[tokio::test]
    async fn the_store_failing_is_unavailable() {
        let fakes = Fakes::default();
        fakes.device_tokens.outage.set(true);

        assert_unavailable(fakes.prune_device_tokens().execute().await);
    }
}
