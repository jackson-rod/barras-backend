//! `PushSender`, the push service that carries a notification to a phone (BAR-97 spec §3.16;
//! BAR-31 plan S2).

use async_trait::async_trait;

use crate::domain::delivery::Delivery;
use crate::domain::errors::SettingsError;
use crate::domain::notification::Notification;
use crate::domain::push_token::PushToken;

/// The push service. A failure is `PushUnavailable`: the service could not be reached, or refused
/// the request whole. A message it refused alone is a `Delivery`, not a failure.
#[async_trait]
pub trait PushSender: Send + Sync {
    /// Sends each message, answering one `Delivery` per message, in order.
    async fn send(&self, messages: &[PushMessage]) -> Result<Vec<Delivery>, SettingsError>;
}

/// One notification to one phone. Its `Debug` hides the token, as `PushToken`'s does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushMessage {
    pub token: PushToken,
    pub notification: Notification,
}
