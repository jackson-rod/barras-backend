//! `HeadlineStore`: where the headlines are kept (BAR-37 plan R6).

use std::collections::HashMap;

use async_trait::async_trait;
use barras_kernel::InstrumentId;
use time::OffsetDateTime;

use crate::domain::errors::NewsError;
use crate::domain::headline::{HeadlineId, ListedHeadline, TaggedHeadline};

/// The headlines, one per link, each with its tags. None is ever deleted. Every failure is
/// `Unavailable`.
#[async_trait]
pub trait HeadlineStore: Send + Sync {
    /// Keeps each headline whose link is new, with its tags, as fetched at `fetched_at`, and answers
    /// how many were. All in one step, or none. A link kept already, or given twice, changes nothing
    /// the second time, its tags included.
    async fn record(
        &self,
        headlines: &[TaggedHeadline],
        fetched_at: OffsetDateTime,
    ) -> Result<u64, NewsError>;

    /// The newest headlines, by date then by id, both descending: at most `limit`, of every
    /// instrument and of none, or tagged with the one given. With `after`, those that follow that
    /// headline in this order, whether or not it has the tag; an id of no headline is followed by
    /// none.
    async fn newest(
        &self,
        instrument: Option<InstrumentId>,
        after: Option<HeadlineId>,
        limit: u32,
    ) -> Result<Vec<ListedHeadline>, NewsError>;

    /// How many of the headlines published after the time each instrument is tagged with, in one
    /// read; an instrument with none is left out.
    async fn tagged_counts(
        &self,
        published_after: OffsetDateTime,
    ) -> Result<HashMap<InstrumentId, u32>, NewsError>;
}
