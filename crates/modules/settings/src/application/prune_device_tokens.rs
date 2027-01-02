//! `PruneDeviceTokens`: deletes the push tokens of the sessions no longer live (BAR-97 spec
//! §3.15; BAR-31 plan S3), and the tickets too old to have a receipt (BAR-57 plan R11).

use std::sync::Arc;

use barras_kernel::Clock;

use crate::domain::errors::SettingsError;
use crate::domain::push_ticket::KEPT_FOR;
use crate::ports::{DeviceTokenStore, PushTicketStore};

/// Deletes the tokens of the sessions no longer live at the clock's time, and forgets the tickets whose
/// receipt the push service no longer keeps: `ReadPushReceipts` does too, but only where that service is
/// configured.
pub struct PruneDeviceTokens {
    pub tokens: Arc<dyn DeviceTokenStore>,
    pub tickets: Arc<dyn PushTicketStore>,
    pub clock: Arc<dyn Clock>,
}

/// How many of each were deleted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PruneDeviceTokensOutput {
    pub tokens: u64,
    pub tickets: u64,
}

impl PruneDeviceTokens {
    pub async fn execute(&self) -> Result<PruneDeviceTokensOutput, SettingsError> {
        let now = self.clock.now();
        Ok(PruneDeviceTokensOutput {
            tokens: self.tokens.prune(now).await?,
            tickets: self.tickets.prune(now - KEPT_FOR).await?,
        })
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::{SessionId, UserId};
    use time::Duration;

    use super::*;

    use crate::application::tests::assert_unavailable;
    use crate::domain::push_ticket::{PushTicket, PushTicketId};
    use crate::domain::push_token::PushToken;
    use crate::testing::Fakes;

    #[tokio::test]
    async fn deletes_the_tokens_of_the_sessions_ended_and_the_old_tickets_and_answers_how_many() {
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

        let sent = |n: u8, age| PushTicket {
            id: PushTicketId::new(&format!("ticket-{n}")).unwrap(),
            session: sessions[1],
            sent_at: fakes.clock.now() - age,
        };
        let fresh = sent(2, Duration::hours(23));
        let old = sent(1, Duration::hours(24));
        fakes.tickets.keep(&[old, fresh.clone()]).await.unwrap();

        let pruned = fakes.prune_device_tokens().execute().await.unwrap();

        let (tokens, tickets) = (1, 1);
        assert_eq!(pruned, PruneDeviceTokensOutput { tokens, tickets });
        assert_eq!(fakes.tickets.kept(), [fresh]);
        assert_eq!(fakes.device_tokens.kept(sessions[0]), None);
        assert!(fakes.device_tokens.kept(sessions[1]).is_some());
    }

    #[tokio::test]
    async fn the_store_failing_is_unavailable() {
        let fakes = Fakes::default();
        fakes.tickets.outage.set(true);
        assert_unavailable(fakes.prune_device_tokens().execute().await);

        fakes.device_tokens.outage.set(true);
        assert_unavailable(fakes.prune_device_tokens().execute().await);
    }
}
