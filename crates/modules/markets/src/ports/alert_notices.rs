//! `AlertNotices`: what tells people that their alerts were reached.

use std::collections::BTreeMap;

use async_trait::async_trait;

use crate::domain::reached_alert::ReachedAlert;

#[async_trait]
pub trait AlertNotices: Send + Sync {
    /// Sends the notice of each alert, each once, and says what came of them. One that fails keeps no
    /// other from being sent, so a failure is a count, not an error.
    async fn send(&self, alerts: &[ReachedAlert]) -> NoticesSent;
}

/// What came of the notices, in counts alone.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NoticesSent {
    /// Those that one phone of the person's or more was sent.
    pub sent: usize,
    /// Those of people who turned the kind off or have no phone to tell.
    pub silent: usize,
    /// What failed, by its stable code: a whole notice, or the message to one phone.
    pub failed: BTreeMap<&'static str, usize>,
    /// Those of `failed` that the service refused for our credentials, so that it surely took nothing.
    pub credentials_refused: usize,
}

impl NoticesSent {
    /// Whether none was sent and something failed: what comes next would fail too.
    pub fn none_taken(&self) -> bool {
        self.sent == 0 && !self.failed.is_empty()
    }

    /// Whether our credentials are all that failed, and nobody was told.
    pub fn surely_untold(&self) -> bool {
        self.none_taken() && self.failed.values().sum::<usize>() == self.credentials_refused
    }
}
