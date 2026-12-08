//! The ports the gateway declares (spec §4.3), which `barras-api` bridges to the Valkey adapter,
//! besides the kernel's `AccessTokenVerifier` and `Clock`. Each is async, `Send + Sync`, and
//! used behind `dyn` (ADR-0003).

mod connect_limiter;
mod event_feed;
mod event_history;
mod quotes;

use std::error::Error;

use thiserror::Error;

use crate::pace::Sampler;

pub use connect_limiter::{ConnectDecision, ConnectLimiter};
pub use event_feed::{EventFeed, FeedEvent, Tick, Trend};
pub use event_history::{
    EventHistory, EventId, NotAnEventId, Replay, ReplayStart, StoredEvent, UserEvent,
};
pub use quotes::Quotes;

/// Why a port gave no answer. The sentence is fixed and quotes nothing; what lay behind it is
/// the source, in the words of the adapter the bridge called, which quote no value either.
#[derive(Debug, Error)]
pub enum PortError {
    /// What the port reaches could not be reached, or did not answer in time, as when Valkey is
    /// down or restarting: the client may try again later.
    #[error("what the port reaches is unavailable")]
    Unavailable(#[source] Box<dyn Error + Send + Sync>),
    /// It answered, but not with what the port promises, as when it refuses a command.
    #[error("what the port reaches gave an answer the gateway cannot use")]
    Failed(#[source] Box<dyn Error + Send + Sync>),
}

impl PortError {
    pub fn unavailable(source: impl Into<Box<dyn Error + Send + Sync>>) -> Self {
        Self::Unavailable(source.into())
    }

    pub fn failed(source: impl Into<Box<dyn Error + Send + Sync>>) -> Self {
        Self::Failed(source.into())
    }

    /// Whether what the port reaches was unavailable, rather than wrong.
    pub fn is_unavailable(&self) -> bool {
        matches!(self, Self::Unavailable(_))
    }

    /// Logs the failure with `message` and its causes, when `sampler` lets it out, with how many
    /// it held back: a warning when what the port reaches was unavailable, which passes, and an
    /// error otherwise.
    pub(crate) fn log(&self, message: &'static str, sampler: &Sampler) {
        let Some(held_back) = sampler.admit() else {
            return;
        };
        let cause = self.causes();
        if self.is_unavailable() {
            tracing::warn!(error = %self, cause, held_back, "{message}");
        } else {
            tracing::error!(error = %self, cause, held_back, "{message}");
        }
    }

    /// What lay behind the failure, each source in turn, joined as a chain of errors is written:
    /// the adapter's sentence, then what lay behind it in its words, such as the code Valkey
    /// answered with, which the sentence alone would lose. No source quotes a value.
    fn causes(&self) -> String {
        std::iter::successors(self.source(), |&error| error.source())
            .take(16)
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(": ")
    }
}

#[cfg(test)]
mod tests {
    use std::net::{IpAddr, Ipv4Addr};
    use std::num::NonZeroUsize;
    use std::sync::Arc;
    use std::time::Duration;

    use async_trait::async_trait;
    use barras_kernel::UserId;
    use serde_json::json;
    use time::OffsetDateTime;

    use super::*;

    #[derive(Debug, Error)]
    #[error("no answer within 1 second")]
    struct Behind;

    /// Answers every port with the values the test reads back through `dyn`.
    struct Answering;

    fn instant() -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap()
    }

    fn tick() -> Tick {
        Tick {
            symbol: "BTC-COP".to_owned(),
            at: instant(),
            data: json!({ "price": "412000000.00" }),
        }
    }

    #[async_trait]
    impl EventFeed for Answering {
        async fn next(&mut self) -> Option<FeedEvent> {
            Some(FeedEvent::Subscribed)
        }
    }

    #[async_trait]
    impl EventHistory for Answering {
        async fn last_id(&self, _user: UserId) -> Result<Option<EventId>, PortError> {
            Ok(Some(EventId::new(1, 0)))
        }

        async fn replay(
            &self,
            _user: UserId,
            start: ReplayStart,
            _max: NonZeroUsize,
        ) -> Result<Replay, PortError> {
            match start {
                ReplayStart::First => Ok(Replay::Resync { last: None }),
                ReplayStart::After(_) => Err(PortError::unavailable(Behind)),
            }
        }
    }

    #[async_trait]
    impl Quotes for Answering {
        async fn quotes(&self, symbols: &[&str]) -> Result<Vec<Option<Tick>>, PortError> {
            Ok(symbols
                .iter()
                .map(|symbol| (*symbol == "BTC-COP").then(tick))
                .collect())
        }
    }

    #[async_trait]
    impl ConnectLimiter for Answering {
        async fn check(&self, peer: IpAddr) -> Result<ConnectDecision, PortError> {
            if peer.is_loopback() {
                return Ok(ConnectDecision::Allowed);
            }
            Ok(ConnectDecision::Limited {
                retry_after: Duration::from_millis(1500),
            })
        }
    }

    #[tokio::test]
    async fn every_port_answers_behind_dyn() {
        let mut feed: Box<dyn EventFeed> = Box::new(Answering);
        let history: Arc<dyn EventHistory> = Arc::new(Answering);
        let quotes: Arc<dyn Quotes> = Arc::new(Answering);
        let limiter: Arc<dyn ConnectLimiter> = Arc::new(Answering);
        let user = UserId::generate();
        let one = NonZeroUsize::MIN;

        assert_eq!(feed.next().await, Some(FeedEvent::Subscribed));
        assert_eq!(
            history.last_id(user).await.unwrap(),
            Some(EventId::new(1, 0))
        );
        assert_eq!(
            history.replay(user, ReplayStart::First, one).await.unwrap(),
            Replay::Resync { last: None }
        );
        let after = history.replay(user, ReplayStart::After(EventId::new(1, 0)), one);
        assert!(after.await.unwrap_err().is_unavailable());
        assert_eq!(
            quotes.quotes(&["BTC-COP", "XYZ"]).await.unwrap(),
            [Some(tick()), None]
        );
        let local = IpAddr::V4(Ipv4Addr::LOCALHOST);
        let remote = IpAddr::V4(Ipv4Addr::new(203, 0, 113, 7));
        assert_eq!(
            limiter.check(local).await.unwrap(),
            ConnectDecision::Allowed
        );
        assert_eq!(
            limiter.check(remote).await.unwrap(),
            ConnectDecision::Limited {
                retry_after: Duration::from_millis(1500)
            }
        );
    }

    /// The Valkey adapter's refusal as the bridge hands it over: a fixed sentence, whose own
    /// source says what lay behind it, the code the server answered with included.
    #[derive(Debug, Error)]
    #[error("Valkey refused the command")]
    struct Refused(#[source] AnsweredWith);

    #[derive(Debug, Error)]
    #[error("Valkey answered with the error code NOPERM")]
    struct AnsweredWith;

    #[test]
    fn what_a_port_error_logs_of_its_cause_is_each_source_in_turn_the_valkey_code_included() {
        let refused = PortError::failed(Refused(AnsweredWith));
        let behind = PortError::unavailable(Behind);

        assert_eq!(
            refused.causes(),
            "Valkey refused the command: Valkey answered with the error code NOPERM"
        );
        assert_eq!(behind.causes(), "no answer within 1 second");
    }

    #[test]
    fn a_port_error_says_its_kind_and_keeps_what_lay_behind_it_as_its_source() {
        let unavailable = PortError::unavailable(Behind);
        let failed = PortError::failed("NOPERM");

        assert!(unavailable.is_unavailable());
        assert!(!failed.is_unavailable());
        for error in [&unavailable, &failed] {
            let source = error.source().unwrap().to_string();
            // A chain printed whole would otherwise say the cause twice.
            assert!(!error.to_string().contains(&source), "{error}");
        }
        assert_eq!(
            unavailable.source().unwrap().to_string(),
            "no answer within 1 second"
        );
        assert_eq!(failed.source().unwrap().to_string(), "NOPERM");
    }
}
