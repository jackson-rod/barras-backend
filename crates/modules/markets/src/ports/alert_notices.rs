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
}
