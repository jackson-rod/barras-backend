//! `RecordHeadlines`: a run of the feed (BAR-32 spec §3.10; BAR-37 plan R4 to R6).

use std::collections::BTreeMap;
use std::sync::Arc;

use barras_kernel::Clock;
use thiserror::Error;

use crate::domain::errors::NewsError;
use crate::domain::headline::{Headline, HeadlineRefused, TaggedHeadline};
use crate::domain::tagging::instruments_in;
use crate::ports::{HeadlineSource, HeadlineStore, InstrumentAliases};

/// The most items a run reads of a feed. El Espectador's has 20; one of thousands is broken or
/// hostile, and would fill the table (BAR-38 plan R14).
const MOST_ITEMS: usize = 200;

/// How many items were left out for each reason; a reason that left none out is absent.
pub type Refusals = BTreeMap<HeadlineRefused, u64>;

/// What a run did, for its caller to log: a refusal by its code, never by a text of the item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordHeadlinesOutput {
    /// The headlines that were new.
    pub stored: u64,
    pub refused: Refusals,
    /// How many items came after the most a run reads, and were not looked at.
    pub unread: usize,
}

/// Why a run fails when its feed answered: a feed whose every item is refused changed its shape, and
/// a success would hide it.
#[derive(Debug, Error)]
#[error("every item of the feed was refused: {}", listed(.0))]
struct EveryItemRefused(Refusals);

fn listed(refusals: &Refusals) -> String {
    let each = |(refused, count): (&HeadlineRefused, &u64)| format!("{} {count}", refused.code());
    refusals.iter().map(each).collect::<Vec<_>>().join(", ")
}

/// Reads the feed once, its first 200 items at most, and keeps each headline whose link is new, tagged with the instruments its
/// title names. Done twice, it changes nothing.
pub struct RecordHeadlines {
    pub source: Arc<dyn HeadlineSource>,
    pub aliases: Arc<dyn InstrumentAliases>,
    pub headlines: Arc<dyn HeadlineStore>,
    pub clock: Arc<dyn Clock>,
}

impl RecordHeadlines {
    pub async fn execute(&self) -> Result<RecordHeadlinesOutput, NewsError> {
        let items = self.source.items().await?;
        // Read after the feed, whose answer may take seconds, so that no headline of those seconds
        // looks dated ahead.
        let now = self.clock.now();
        let mut read = Vec::new();
        let mut refused = Refusals::new();
        let unread = items.len().saturating_sub(MOST_ITEMS);
        for item in items.iter().take(MOST_ITEMS) {
            match Headline::read(item, now) {
                Ok(headline) => read.push(headline),
                Err(reason) => *refused.entry(reason).or_default() += 1,
            }
        }
        if read.is_empty() {
            return if refused.is_empty() {
                Ok(RecordHeadlinesOutput {
                    stored: 0,
                    refused,
                    unread,
                })
            } else {
                Err(NewsError::FeedFailed(Box::new(EveryItemRefused(refused))))
            };
        }
        // Without the aliases nothing is kept: a headline is tagged once, when it is new, so one
        // kept untagged would stay so.
        let aliases = self.aliases.all().await?;
        let tagged: Vec<_> = read
            .into_iter()
            .map(|headline| TaggedHeadline {
                instruments: instruments_in(headline.title(), &aliases),
                headline,
            })
            .collect();
        let stored = self.headlines.record(&tagged, now).await?;
        Ok(RecordHeadlinesOutput {
            stored,
            refused,
            unread,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::error::Error as _;

    use barras_kernel::{FixedClock, InstrumentId};
    use time::OffsetDateTime;
    use time::macros::datetime;

    use super::*;
    use crate::application::tests::assert_code;
    use crate::domain::headline::{FeedItem, ListedHeadline};
    use crate::testing::{FakeAliases, FakeFeed, FakeHeadlines, alias, item};

    const NOW: OffsetDateTime = datetime!(2026-12-23 15:00 UTC);
    const TODAY: &str = "Wed, 23 Dec 2026 14:00:00 +0000";
    const YESTERDAY: &str = "Tue, 22 Dec 2026 14:00:00 +0000";

    struct Run {
        feed: Arc<FakeFeed>,
        aliases: Arc<FakeAliases>,
        headlines: Arc<FakeHeadlines>,
        clock: Arc<FixedClock>,
    }

    impl Run {
        fn over(items: impl IntoIterator<Item = FeedItem>) -> Self {
            Self {
                feed: Arc::new(FakeFeed::with(items)),
                aliases: Arc::default(),
                headlines: Arc::default(),
                clock: Arc::new(FixedClock::new(NOW)),
            }
        }

        async fn execute(&self) -> Result<RecordHeadlinesOutput, NewsError> {
            let use_case = RecordHeadlines {
                source: self.feed.clone(),
                aliases: self.aliases.clone(),
                headlines: self.headlines.clone(),
                clock: self.clock.clone(),
            };
            use_case.execute().await
        }

        async fn kept(&self) -> Vec<ListedHeadline> {
            self.headlines.newest(None, None, 50).await.unwrap()
        }
    }

    #[tokio::test]
    async fn it_keeps_each_headline_tagged_and_counts_the_refused_by_their_reason() {
        let bitcoin = InstrumentId::generate();
        let run = Run {
            aliases: Arc::new(FakeAliases::with([alias(bitcoin, "bitcoin")])),
            ..Run::over([
                item("El dólar baja", "economia/dolar/", YESTERDAY),
                item("¿Bitcóin?", "economia/bitcoin/", TODAY),
                item(" ", "economia/a/", TODAY),
                item("Mañana", "economia/b/", "Thu, 24 Dec 2026 15:00:00 +0000"),
                item("", "economia/c/", TODAY),
            ])
        };

        let output = run.execute().await.unwrap();

        let refused = [
            (HeadlineRefused::Title, 2),
            (HeadlineRefused::DatedAhead, 1),
        ];
        assert_eq!((output.stored, output.refused), (2, refused.into()));
        let kept: Vec<_> = run
            .kept()
            .await
            .into_iter()
            .map(|one| (one.headline.title().to_owned(), one.instruments))
            .collect();
        assert_eq!(
            kept,
            [
                ("¿Bitcóin?".to_owned(), vec![bitcoin]),
                ("El dólar baja".to_owned(), vec![]),
            ]
        );
        assert_eq!(run.headlines.fetched_at(), [NOW, NOW]);
    }

    #[tokio::test]
    async fn a_link_seen_again_changes_nothing_even_twice_in_one_feed() {
        let run = Run::over([
            item("El dólar baja", "economia/dolar/", TODAY),
            item("El dólar sube", "economia/dolar/", TODAY),
        ]);
        assert_eq!(run.execute().await.unwrap().stored, 1);
        let first = run.kept().await;
        assert_eq!(first[0].headline.title(), "El dólar baja");

        assert_eq!(run.execute().await.unwrap().stored, 0);
        assert_eq!(run.kept().await, first);
    }

    #[tokio::test]
    async fn a_feed_without_items_is_a_success_that_stores_nothing() {
        let output = Run::over([]).execute().await.unwrap();
        assert_eq!((output.stored, output.refused), (0, Refusals::new()));
    }

    #[tokio::test]
    async fn a_feed_whose_every_item_is_refused_fails_and_its_cause_counts_them_by_code() {
        let run = Run::over([
            item("", "economia/a/", TODAY),
            item("a", "economia/b/", "today"),
            item("", "economia/c/", TODAY),
        ]);
        let error = run.execute().await.unwrap_err();
        let cause = error.source().map(ToString::to_string);
        assert_eq!(
            cause.as_deref(),
            Some(
                "every item of the feed was refused: \
                 HEADLINE_TITLE_REFUSED 2, HEADLINE_DATE_REFUSED 1"
            )
        );
        assert_code::<()>(Err(error), NewsError::FEED_FAILED);
    }

    #[tokio::test]
    async fn past_200_items_a_feed_is_not_read_and_the_output_counts_the_rest() {
        for (items, stored, unread) in [(200, 200, 0), (201, 200, 1)] {
            let each = |n| item(&format!("Titular {n}"), &format!("economia/{n}/"), TODAY);
            let run = Run::over((0..items).map(each));

            let output = run.execute().await.unwrap();

            assert_eq!((output.stored, output.unread), (stored, unread), "{items}");
        }
    }

    /// A feed that takes ten minutes to answer.
    struct SlowFeed {
        clock: Arc<FixedClock>,
        feed: FakeFeed,
    }

    #[async_trait::async_trait]
    impl HeadlineSource for SlowFeed {
        async fn items(&self) -> Result<Vec<FeedItem>, NewsError> {
            self.clock.advance(time::Duration::minutes(10));
            self.feed.items().await
        }
    }

    // Dated 9 minutes after the run began, and a minute before the feed answered.
    #[tokio::test]
    async fn a_headline_published_while_the_feed_answers_is_not_dated_ahead() {
        let published = item("Uno", "economia/uno/", "Wed, 23 Dec 2026 15:09:00 +0000");
        let run = Run::over([]);
        let use_case = RecordHeadlines {
            source: Arc::new(SlowFeed {
                clock: run.clock.clone(),
                feed: FakeFeed::with([published]),
            }),
            aliases: run.aliases.clone(),
            headlines: run.headlines.clone(),
            clock: run.clock.clone(),
        };

        let output = use_case.execute().await.unwrap();

        assert_eq!((output.stored, output.refused.len()), (1, 0));
    }

    #[tokio::test]
    async fn a_feed_that_does_not_answer_fails_the_run() {
        let run = Run::over([]);
        run.feed.outage.set(true);
        assert_code(run.execute().await, NewsError::FEED_FAILED);
    }

    #[tokio::test]
    async fn without_the_aliases_or_the_store_nothing_is_kept() {
        let run = Run::over([item("El dólar baja", "economia/dolar/", TODAY)]);
        run.aliases.outage.set(true);
        assert_code(run.execute().await, NewsError::UNAVAILABLE);
        assert_eq!(run.kept().await, []);

        run.aliases.outage.set(false);
        run.headlines.outage.set(true);
        assert_code(run.execute().await, NewsError::UNAVAILABLE);
        run.headlines.outage.set(false);
        assert_eq!(run.execute().await.unwrap().stored, 1);
    }
}
