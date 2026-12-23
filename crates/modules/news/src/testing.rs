//! The fakes of the module's ports, in memory, for its own tests and for the tests of the crates
//! that wire it. Each keeps to its port's contract as its adapter does.
#![allow(clippy::expect_used)] // test support: a sample is a value of the test, which must be right, and a lock is poisoned only by a test that failed

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use barras_kernel::InstrumentId;
use thiserror::Error;
use time::OffsetDateTime;

use crate::domain::errors::{Cause, NewsError};
use crate::domain::headline::{
    Attribution, FeedItem, Headline, HeadlineId, ListedHeadline, TaggedHeadline,
};
use crate::domain::tagging::InstrumentAlias;
use crate::ports::{HeadlineSource, HeadlineStore, InstrumentAliases};

/// Whom the samples are owed to.
pub const SAMPLE_ATTRIBUTION: Attribution = Attribution {
    source: "El Espectador",
    text: "Fuente: El Espectador",
    link: "https://www.elespectador.com/",
};

/// What a fake's outage gives as the source of its error.
#[derive(Debug, Error)]
#[error("the fake is down")]
struct Down;

/// A switch that makes a fake fail as what it stands for would while it is down.
#[derive(Debug, Default)]
pub struct Outage(AtomicBool);

impl Outage {
    pub fn set(&self, down: bool) {
        self.0.store(down, Ordering::SeqCst);
    }

    fn check(&self, failure: fn(Cause) -> NewsError) -> Result<(), NewsError> {
        if self.0.load(Ordering::SeqCst) {
            return Err(failure(Box::new(Down)));
        }
        Ok(())
    }
}

/// A feed that always holds the same items.
#[derive(Debug, Default)]
pub struct FakeFeed {
    items: Vec<FeedItem>,
    pub outage: Outage,
}

impl FakeFeed {
    pub fn with(items: impl IntoIterator<Item = FeedItem>) -> Self {
        Self {
            items: items.into_iter().collect(),
            outage: Outage::default(),
        }
    }
}

#[async_trait]
impl HeadlineSource for FakeFeed {
    async fn items(&self) -> Result<Vec<FeedItem>, NewsError> {
        self.outage.check(NewsError::FeedFailed)?;
        Ok(self.items.clone())
    }
}

/// The aliases markets would answer.
#[derive(Debug, Default)]
pub struct FakeAliases {
    aliases: Vec<InstrumentAlias>,
    pub outage: Outage,
}

impl FakeAliases {
    pub fn with(aliases: impl IntoIterator<Item = InstrumentAlias>) -> Self {
        Self {
            aliases: aliases.into_iter().collect(),
            outage: Outage::default(),
        }
    }
}

#[async_trait]
impl InstrumentAliases for FakeAliases {
    async fn all(&self) -> Result<Vec<InstrumentAlias>, NewsError> {
        self.outage.check(NewsError::Unavailable)?;
        Ok(self.aliases.clone())
    }
}

/// The headlines in memory, each with the time it was fetched at.
#[derive(Debug, Default)]
pub struct FakeHeadlines {
    kept: Mutex<Vec<(ListedHeadline, OffsetDateTime)>>,
    pub outage: Outage,
}

impl FakeHeadlines {
    /// When each headline was fetched, in the order they were kept.
    pub fn fetched_at(&self) -> Vec<OffsetDateTime> {
        let kept = self.kept.lock().expect("no test failed while it held it");
        kept.iter().map(|(_, fetched_at)| *fetched_at).collect()
    }
}

/// A headline's place in the list, which goes from the greatest to the least.
fn place(one: &ListedHeadline) -> (OffsetDateTime, HeadlineId) {
    (one.headline.published_at(), one.id)
}

#[async_trait]
impl HeadlineStore for FakeHeadlines {
    async fn record(
        &self,
        headlines: &[TaggedHeadline],
        fetched_at: OffsetDateTime,
    ) -> Result<u64, NewsError> {
        self.outage.check(NewsError::Unavailable)?;
        let mut kept = self.kept.lock().expect("no test failed while it held it");
        let mut new = 0;
        for one in headlines {
            let link = one.headline.link();
            if kept.iter().any(|(kept, _)| kept.headline.link() == link) {
                continue;
            }
            let mut instruments = one.instruments.clone();
            instruments.sort();
            let listed = ListedHeadline {
                id: HeadlineId::generate(),
                headline: one.headline.clone(),
                instruments,
            };
            kept.push((listed, fetched_at));
            new += 1;
        }
        Ok(new)
    }

    async fn newest(
        &self,
        instrument: Option<InstrumentId>,
        after: Option<HeadlineId>,
        limit: u32,
    ) -> Result<Vec<ListedHeadline>, NewsError> {
        self.outage.check(NewsError::Unavailable)?;
        let kept = self.kept.lock().expect("no test failed while it held it");
        let every = || kept.iter().map(|(one, _)| one);
        // Found among every headline, before the filter; an id of none is followed by none.
        let start = after.map(|id| every().find(|one| one.id == id).map(place));
        let mut read: Vec<_> = every()
            .filter(|one| instrument.is_none_or(|id| one.instruments.contains(&id)))
            .filter(|one| start.is_none_or(|start| start.is_some_and(|start| place(one) < start)))
            .cloned()
            .collect();
        read.sort_by_key(|one| std::cmp::Reverse(place(one)));
        read.truncate(limit as usize);
        Ok(read)
    }

    async fn tagged_counts(
        &self,
        published_after: OffsetDateTime,
    ) -> Result<HashMap<InstrumentId, u32>, NewsError> {
        self.outage.check(NewsError::Unavailable)?;
        let kept = self.kept.lock().expect("no test failed while it held it");
        let mut counts = HashMap::new();
        let counted = kept
            .iter()
            .filter(|(one, _)| one.headline.published_at() > published_after);
        for instrument in counted.flat_map(|(one, _)| &one.instruments) {
            *counts.entry(*instrument).or_default() += 1;
        }
        Ok(counts)
    }
}

/// The link of the source's page at the path, as `economia/el-dolar-baja/`.
fn link(path: &str) -> String {
    format!("https://www.elespectador.com/{path}")
}

/// An item of the feed whose link is the source's page at the path.
pub fn item(title: &str, path: &str, published_at: &str) -> FeedItem {
    FeedItem {
        title: title.to_owned(),
        link: link(path),
        published_at: published_at.to_owned(),
    }
}

/// A headline of the source's page at the path.
pub fn headline(title: &str, path: &str, published_at: OffsetDateTime) -> Headline {
    Headline::new(title, &link(path), published_at).expect("a sample's headline is a headline")
}

/// A name of the instrument.
pub fn alias(instrument: InstrumentId, text: &str) -> InstrumentAlias {
    InstrumentAlias {
        instrument,
        alias: text.to_owned(),
    }
}
