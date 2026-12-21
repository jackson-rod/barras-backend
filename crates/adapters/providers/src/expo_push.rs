//! Expo's push service, which carries a notification to a phone (BAR-97 spec §3.16; BAR-31 plan
//! S6; ADR-0044): settings' `PushSender`, as one provider of the template, `expo_push`.
//!
//! The service answers 200 even when a message fails: each message has its own result, in the
//! order sent. The adapter keeps each result's code alone, since the service's text quotes the
//! token.

use std::fmt;

use async_trait::async_trait;
use barras_settings::domain::delivery::{Delivery, PushRefusal};
use barras_settings::domain::errors::SettingsError;
use barras_settings::ports::{PushMessage, PushSender};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::client::json;
use crate::error::{Cause, Kind};
use crate::{
    Attribution, BearerToken, BuildError, ClientSettings, ProviderClient, ProviderError,
    ProviderMetrics, SourceUrl, UserAgent,
};

/// Expo's push service's provider's name, which labels its metrics.
pub const NAME: &str = "expo_push";

/// The service that carries the notifications, and its documentation.
pub const ATTRIBUTION: Attribution = Attribution {
    source: "Expo",
    text: "Push notifications sent through Expo's push service.",
    link: "https://docs.expo.dev/push-notifications/sending-notifications/",
};

/// The most messages the service takes in one request.
const MESSAGES_PER_REQUEST: usize = 100;

/// The sender of the notifications, through Expo's push service, as the robot user whose access
/// token it holds.
pub struct ExpoPushSender {
    client: ProviderClient,
    url: Url,
    access_token: BearerToken,
}

impl ExpoPushSender {
    /// The sender that posts to `url`, the service's whole URL, with `access_token`, the robot
    /// user's, which the service's enhanced security asks for. A token that is not a bearer token
    /// is refused, quoting nothing.
    pub fn new(
        url: &SourceUrl,
        access_token: String,
        user_agent: &UserAgent,
        settings: ClientSettings,
        metrics: &ProviderMetrics,
    ) -> Result<Self, BuildError> {
        let access_token =
            BearerToken::new(access_token).map_err(|source| BuildError::AccessToken {
                provider: NAME,
                source,
            })?;
        Ok(Self {
            client: ProviderClient::new(NAME, user_agent, settings, metrics)?,
            url: url.url().clone(),
            access_token,
        })
    }

    /// What Barras names beside the notifications.
    pub fn attribution(&self) -> Attribution {
        ATTRIBUTION
    }

    /// Posts one request of `chunk`'s messages and reads a delivery for each, in order.
    async fn post(&self, chunk: &[PushMessage]) -> Result<Vec<Delivery>, ProviderError> {
        let body: Vec<Message<'_>> = chunk.iter().map(Message::from).collect();
        self.client
            .post(&self.url, &self.access_token, &body, |answer| {
                deliveries_of(answer, chunk.len())
            })
            .await
    }
}

#[async_trait]
impl PushSender for ExpoPushSender {
    /// Sends the messages in requests of at most 100, one after the other. The first request
    /// failing makes the send `PUSH_UNAVAILABLE`. A later one failing sends nothing more and
    /// answers `Ok`: the earlier deliveries, then `Unanswered` for each message of the failed
    /// request and of every request after it. The service took the earlier requests, and an error
    /// would invite a retry that sends their messages twice (BAR-31 plan S3).
    async fn send(&self, messages: &[PushMessage]) -> Result<Vec<Delivery>, SettingsError> {
        let mut deliveries = Vec::with_capacity(messages.len());
        for chunk in messages.chunks(MESSAGES_PER_REQUEST) {
            match self.post(chunk).await {
                Ok(answered) => deliveries.extend(answered),
                // No request was taken yet, so a retry sends nothing twice.
                Err(error) if deliveries.is_empty() => {
                    return Err(SettingsError::PushUnavailable(error.into()));
                }
                Err(error) => {
                    tracing::warn!(
                        code = error.code(),
                        "a request of the push notifications failed after an earlier one was taken"
                    );
                    deliveries.resize(messages.len(), Delivery::Refused(PushRefusal::Unanswered));
                    break;
                }
            }
        }
        Ok(deliveries)
    }
}

/// Names the service's host alone: a URL's user, path and query can hold a key, and the access
/// token is a credential.
impl fmt::Debug for ExpoPushSender {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExpoPushSender")
            .field("host", &self.url.host_str().unwrap_or_default())
            .finish_non_exhaustive()
    }
}

/// One message as the service reads it. No `Debug`: it holds the token.
#[derive(Serialize)]
struct Message<'a> {
    to: &'a str,
    title: &'a str,
    body: &'a str,
}

impl<'a> From<&'a PushMessage> for Message<'a> {
    fn from(message: &'a PushMessage) -> Self {
        Self {
            to: message.token.as_str(),
            title: &message.notification.title,
            body: &message.notification.body,
        }
    }
}

/// The service's answer to a request of messages, sent as a list: one ticket per message, in
/// order.
#[derive(Deserialize)]
struct Tickets {
    data: Vec<Ticket>,
}

/// One message's result. Its `message` is never read, since it quotes the token, nor its `id`,
/// which only a receipt would need (ADR-0044).
#[derive(Deserialize)]
struct Ticket {
    status: Status,
    details: Option<Details>,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Status {
    Ok,
    Error,
}

/// What the service says of a message it refused: its code alone, a string, so that a code
/// Barras does not know is a refusal, not a document refused.
#[derive(Deserialize)]
struct Details {
    error: Option<String>,
}

/// The deliveries of the `sent` messages of one request, read from the service's answer.
fn deliveries_of(answer: &[u8], sent: usize) -> Result<Vec<Delivery>, Cause> {
    let Tickets { data } = json(answer)?;
    if data.len() != sent {
        return Err(Cause::new(Kind::ResultsMiscounted));
    }
    Ok(data.into_iter().map(delivery).collect())
}

fn delivery(ticket: Ticket) -> Delivery {
    match ticket.status {
        Status::Ok => Delivery::Taken,
        Status::Error => {
            let code = ticket.details.and_then(|details| details.error);
            match code.as_deref() {
                Some("DeviceNotRegistered") => Delivery::Unregistered,
                Some("MessageTooBig") => Delivery::Refused(PushRefusal::MessageTooBig),
                Some("MessageRateExceeded") => Delivery::Refused(PushRefusal::MessageRateExceeded),
                Some("MismatchSenderId") => Delivery::Refused(PushRefusal::MismatchSenderId),
                Some("InvalidCredentials") => Delivery::Refused(PushRefusal::InvalidCredentials),
                _ => Delivery::Refused(PushRefusal::Other),
            }
        }
    }
}
