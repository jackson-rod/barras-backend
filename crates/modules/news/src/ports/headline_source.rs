//! `HeadlineSource`: the feed the headlines come from (BAR-32 spec §3.10).

use async_trait::async_trait;

use crate::domain::errors::NewsError;
use crate::domain::headline::FeedItem;

/// The feed of El Espectador. Every failure is `FeedFailed`.
#[async_trait]
pub trait HeadlineSource: Send + Sync {
    /// Every item the feed holds now, as it writes them: `Headline::read` judges each. The text of
    /// an article is never among them (ADR-0021).
    async fn items(&self) -> Result<Vec<FeedItem>, NewsError>;
}
