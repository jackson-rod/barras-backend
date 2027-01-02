//! Expo's push service, which carries a notification to a phone and later tells what became of it
//! (BAR-97 spec §3.16; BAR-31 plan S6; BAR-57 plan R11; ADR-0044): settings' `PushSender` and
//! `PushReceipts`, as one provider of the template, `expo_push`.
//!
//! The service answers 200 even when a message fails: each message has its own result, in the
//! order sent. The adapter keeps each result's id and its code alone, and a receipt's code, since the
//! service's text quotes the token.

use std::collections::HashMap;
use std::fmt;

use async_trait::async_trait;
use barras_settings::domain::delivery::{Delivery, PushRefusal};
use barras_settings::domain::errors::SettingsError;
use barras_settings::domain::push_ticket::{PushTicketId, Receipt};
use barras_settings::ports::{PushMessage, PushReceipts, PushSender};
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

/// The name of the service's request for the receipts, beside the one that sends.
const RECEIPTS: &str = "getReceipts";

/// The sender of the notifications, through Expo's push service, and the reader of their receipts,
/// as the robot user whose access token it holds.
pub struct ExpoPushSender {
    client: ProviderClient,
    url: Url,
    receipts_url: Url,
    access_token: BearerToken,
}

impl ExpoPushSender {
    /// The sender that posts to `url`, the service's whole URL, and asks for the receipts at the same
    /// place, `getReceipts` in place of its last part, with `access_token`, the robot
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
            receipts_url: receipts_url(url.url()),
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
    /// failing makes the send `PUSH_UNAVAILABLE`, or `PUSH_REFUSED`. A later one failing sends nothing more and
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
                    return Err(failed(error));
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

#[async_trait]
impl PushReceipts for ExpoPushSender {
    /// In one request, which is tried again as a send is.
    async fn read(
        &self,
        tickets: &[PushTicketId],
    ) -> Result<HashMap<PushTicketId, Receipt>, SettingsError> {
        let ids: Vec<&str> = tickets.iter().map(PushTicketId::as_str).collect();
        let answered: Result<Receipts, _> = self
            .client
            .post_json(
                &self.receipts_url,
                &self.access_token,
                &ReceiptsAsked { ids },
            )
            .await;
        let Receipts { mut data } = answered.map_err(failed)?;
        let told = |ticket: &PushTicketId| {
            let result = data.remove(ticket.as_str())?;
            Some((ticket.clone(), receipt(result)))
        };
        Ok(tickets.iter().filter_map(told).collect())
    }
}

/// A request that failed whole. A 401 or a 403 refuses the access token, whatever the request held.
fn failed(error: ProviderError) -> SettingsError {
    match error {
        ProviderError::Rejected { status: 401 | 403 } => SettingsError::PushRefused(error.into()),
        _ => SettingsError::PushUnavailable(error.into()),
    }
}

/// Where the receipts are asked for, beside where the messages are sent.
fn receipts_url(send: &Url) -> Url {
    let mut url = send.clone();
    // Only a URL that cannot be a base has no path to change, and a `SourceUrl` has a host.
    if let Ok(mut path) = url.path_segments_mut() {
        path.pop_if_empty().pop().push(RECEIPTS);
    }
    url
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

/// One message's result. Its `message` is never read, since it quotes the token (ADR-0044).
#[derive(Deserialize)]
struct Ticket {
    status: Status,
    /// What the receipt is asked for by, of a message taken.
    id: Option<String>,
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
        Status::Ok => Delivery::Taken(ticket.id.and_then(|id| PushTicketId::new(&id).ok())),
        Status::Error => match refusal(ticket.details) {
            None => Delivery::Unregistered,
            Some(refusal) => Delivery::Refused(refusal),
        },
    }
}

/// What the service reads to answer for the messages it took.
#[derive(Serialize)]
struct ReceiptsAsked<'a> {
    ids: Vec<&'a str>,
}

/// The receipts ready, each by its ticket's id. One not ready, or no longer kept, is not there.
#[derive(Deserialize)]
struct Receipts {
    data: HashMap<String, ReceiptResult>,
}

/// What became of one message. Its `message` is never read, since it may quote the token.
#[derive(Deserialize)]
struct ReceiptResult {
    /// A string, so that a status Barras does not know fails one receipt, not the thousand read with
    /// it.
    status: String,
    details: Option<Details>,
}

fn receipt(result: ReceiptResult) -> Receipt {
    if result.status == "ok" {
        return Receipt::Delivered;
    }
    match refusal(result.details) {
        None => Receipt::Unregistered,
        Some(refusal) => Receipt::Refused(refusal),
    }
}

/// Why the service refused a message, by the code in `details`; `None` when it no longer knows the
/// token.
fn refusal(details: Option<Details>) -> Option<PushRefusal> {
    let code = details.and_then(|details| details.error);
    Some(match code.as_deref() {
        Some("DeviceNotRegistered") => return None,
        Some("MessageTooBig") => PushRefusal::MessageTooBig,
        Some("MessageRateExceeded") => PushRefusal::MessageRateExceeded,
        Some("MismatchSenderId") => PushRefusal::MismatchSenderId,
        Some("InvalidCredentials") => PushRefusal::InvalidCredentials,
        _ => PushRefusal::Other,
    })
}
